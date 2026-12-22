//! Serialize call transitions, packet writes and queries in delivery order.
//! Never hold the runtime data lock while doing database or filesystem work.
use super::{CommandError, Data, Outcome};
use crate::{
    backlog::{self, Backlog},
    call_history::{Database, Result},
    diagnostics::system_log,
    model::{Call, Retention, SipLog},
    query::CallQuery,
};
use std::{
    collections::HashSet,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};
use tokio::sync::oneshot;

/// How long to wait before writing unsaved history again after a failure.
const RETRY: Duration = Duration::from_secs(1);
// Limit new work per transaction even if producers continuously refill the queue.
const BATCH_BYTES: usize = 4 << 20;
const BATCH_JOBS: usize = 512;
/// Unsaved SIP messages kept for the next attempt while the database fails.
const UNSAVED_BYTES: usize = 16 << 20;
/// Retry slots for calls other than those already live in the database.
const UNSAVED_CALLS: usize = 10_000;

pub(super) enum Request {
    Flush,
    Search(CallQuery),
    Messages(String),
    Configure(Retention),
}

enum Job {
    Calls(Vec<Call>),
    Message {
        log: SipLog,
        cost: usize,
        live: bool,
    },
    Request(
        Request,
        oneshot::Sender<std::result::Result<Outcome, CommandError>>,
    ),
    Stop,
}

pub(super) struct Captures {
    tx: mpsc::Sender<Job>,
    // Calls and requests are few; SIP messages are bounded by memory, so a
    // flood cannot grow the queue to the worker without limit.
    backlog: Arc<Backlog>,
    worker: Mutex<Option<thread::JoinHandle<()>>>,
}

impl Captures {
    pub async fn start(directory: PathBuf, data: Arc<Mutex<Data>>, dirty: Arc<AtomicBool>) -> Self {
        let (tx, rx) = mpsc::channel();
        let (ready, wait) = oneshot::channel();
        let backlog = Arc::new(Backlog::default());
        let mut state = State {
            data,
            dirty,
            backlog: backlog.clone(),
            ..Default::default()
        };
        let mut report = state.clone();
        let worker = thread::Builder::new()
            .name("zagsip-captures".into())
            .spawn(move || {
                let mut db = match state.restore(directory) {
                    Ok(db) => db,
                    Err(error) => {
                        state.error(format!("Cannot restore call history: {error}"));
                        return;
                    }
                };
                let _ = ready.send(());
                state.run(&mut db, rx);
            });
        if let Err(error) = &worker {
            report.error(format!("Cannot start capture worker: {error}"));
        }
        let _ = wait.await;
        Self {
            tx,
            backlog,
            worker: Mutex::new(worker.ok()),
        }
    }

    pub fn calls(&self, calls: Vec<Call>) {
        if !calls.is_empty() {
            let _ = self.tx.send(Job::Calls(calls));
        }
    }

    /// Queue a SIP message of a call. `live` gives it priority under a flood.
    pub fn message(&self, log: &SipLog, live: bool) {
        if log.call_id.is_none() || log.method.as_deref() == Some("REGISTER") {
            return;
        }
        let cost = backlog::cost(log);
        if !self.backlog.admit(backlog::priority(log, |_| live), cost) {
            return;
        }
        let job = Job::Message {
            log: log.clone(),
            cost,
            live,
        };
        if self.tx.send(job).is_err() {
            self.backlog.release(cost);
        }
    }

    pub async fn request(&self, request: Request) -> std::result::Result<Outcome, CommandError> {
        let (tx, rx) = oneshot::channel();
        let _ = self.tx.send(Job::Request(request, tx));
        rx.await
            .map_err(|_| CommandError::Storage("Capture database unavailable".into()))?
    }

    pub fn stop(&self) {
        let _ = self.tx.send(Job::Stop);
        if let Some(worker) = self.worker.lock().unwrap().take() {
            let _ = worker.join();
        }
    }
}

impl Drop for Captures {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Writes not yet committed, kept in a bounded buffer while the database fails.
#[derive(Default)]
struct Unsaved {
    calls: Vec<Call>,
    messages: Vec<(SipLog, bool)>,
    bytes: usize,
    prune: bool,
}

impl Unsaved {
    fn is_empty(&self) -> bool {
        self.calls.is_empty() && self.messages.is_empty() && !self.prune
    }

    fn call(&mut self, call: Call) {
        self.prune |= call.state == "ended";
        self.calls.push(call);
    }

    // Only failed transactions compete for retry space. Discard the oldest
    // lower-priority packets first without reordering those that survive.
    fn limit_retry(&mut self, backlog: &Backlog, persisted_live: &HashSet<String>) {
        // Keep the latest transition for each call. A committed live row is
        // exempt from retention until its closing transition reaches SQLite.
        let mut seen = HashSet::new();
        let mut slots = UNSAVED_CALLS;
        self.calls.reverse();
        self.calls.retain(|call| {
            if !seen.insert(call.id.clone()) {
                return false;
            }
            if persisted_live.contains(&call.id) {
                return true;
            }
            if slots == 0 {
                return false;
            }
            slots -= 1;
            true
        });
        self.calls.reverse();

        for priority in [false, true] {
            if self.bytes <= UNSAVED_BYTES {
                break;
            }
            self.messages.retain(|(log, live)| {
                if *live != priority || self.bytes <= UNSAVED_BYTES {
                    return true;
                }
                self.bytes -= backlog::cost(log);
                backlog.dropped();
                false
            });
        }
    }
}

#[derive(Clone, Default)]
struct State {
    data: Arc<Mutex<Data>>,
    dirty: Arc<AtomicBool>,
    backlog: Arc<Backlog>,
    // Startup ends interrupted calls, so only this worker can add live rows.
    persisted_live: HashSet<String>,
    // A write or query failed since the last success.
    failed: bool,
    // A successful database operation says nothing about pending file deletion.
    cleanup_error: Option<String>,
    reported: Option<Instant>,
}

impl State {
    fn run(&mut self, db: &mut Database, rx: mpsc::Receiver<Job>) {
        let mut unsaved = Unsaved::default();
        loop {
            let first = if unsaved.is_empty() {
                match rx.recv() {
                    Ok(job) => Some(job),
                    Err(_) => break,
                }
            } else {
                match rx.recv_timeout(RETRY) {
                    Ok(job) => Some(job),
                    Err(mpsc::RecvTimeoutError::Timeout) => None,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            };
            // Count new work independently of any failed batch being retried.
            let mut jobs = 0;
            let mut bytes = 0;
            let mut request = None;
            let mut stop = false;
            let mut next = first;
            while let Some(job) = next.take() {
                match job {
                    Job::Calls(calls) => calls.into_iter().for_each(|call| unsaved.call(call)),
                    Job::Message { log, cost, live } => {
                        self.backlog.release(cost);
                        bytes += cost;
                        unsaved.bytes += cost;
                        unsaved.messages.push((log, live));
                    }
                    Job::Request(job, reply) => {
                        request = Some((job, reply));
                        break;
                    }
                    Job::Stop => {
                        stop = true;
                        break;
                    }
                }
                jobs += 1;
                if jobs >= BATCH_JOBS || bytes >= BATCH_BYTES {
                    break;
                }
                next = rx.try_recv().ok();
            }
            if !unsaved.is_empty() {
                let _ = self.write(db, &mut unsaved, None);
            }
            if let Some((job, reply)) = request {
                let configure = matches!(job, Request::Configure(_));
                let result = match job {
                    Request::Flush => Ok(Outcome::Accepted),
                    Request::Search(query) => db.search(&query).map(Outcome::History),
                    Request::Messages(id) => db.messages(&id).map(Outcome::Logs),
                    // A failed write reports itself.
                    Request::Configure(retention) => self
                        .write(db, &mut unsaved, Some(retention))
                        .map(|_| Outcome::Accepted),
                };
                match &result {
                    Err(error) if !configure => self.error(format!("Capture database: {error}")),
                    Err(_) => {}
                    Ok(_) if unsaved.is_empty() => self.recovered(),
                    Ok(_) => {}
                }
                let _ = reply.send(result.map_err(|e| CommandError::Storage(e.to_string())));
            }
            self.usage(db);
            self.report_dropped();
            if stop {
                break;
            }
        }
    }

    fn restore(&mut self, directory: PathBuf) -> Result<Database> {
        let mut db = Database::open(directory)?;
        match db.import() {
            Ok(0) => {}
            Ok(skipped) => self.log(
                format!("Skipped {skipped} unreadable entries while importing call history"),
                "warn",
            ),
            Err(error) => self.error(format!("Cannot import call history: {error}")),
        }
        // Import errors stay visible until the next restart.
        self.failed = false;
        let retention = db.retention;
        self.write(&mut db, &mut Unsaved::default(), Some(retention))?;
        let calls = db.search(&CallQuery::default())?;
        self.data.lock().unwrap().snapshot.calls = calls;
        Ok(db)
    }

    /// Commit unsaved writes. On failure keep them for the next attempt.
    fn write(
        &mut self,
        db: &mut Database,
        unsaved: &mut Unsaved,
        retention: Option<Retention>,
    ) -> Result<()> {
        let prune = retention.or(unsaved.prune.then_some(db.retention));
        let messages = unsaved.messages.iter().map(|(log, _)| log);
        let result = db.write(&unsaved.calls, messages, prune);
        let removed = match result {
            Ok(removed) => removed,
            Err(error) => {
                unsaved.limit_retry(&self.backlog, &self.persisted_live);
                self.error(format!("Cannot save call history or SIP captures: {error}"));
                return Err(error);
            }
        };
        for call in &unsaved.calls {
            if call.state == "ended" {
                self.persisted_live.remove(&call.id);
            } else {
                self.persisted_live.insert(call.id.clone());
            }
        }
        *unsaved = Unsaved::default();
        if prune.is_some() {
            self.cleanup_error = db
                .prune_rtp()
                .err()
                .map(|error| format!("Cannot prune RTP files: {error}"));
        }
        self.recovered();
        let bytes = db.bytes();
        let mut data = self.data.lock().unwrap();
        let snapshot = &mut data.snapshot;
        snapshot
            .calls
            .retain(|call| call.state != "ended" || !removed.contains(&call.id));
        snapshot.captures.retention = db.retention;
        snapshot.captures.bytes = bytes;
        snapshot.revision += 1;
        self.dirty.store(true, Ordering::Release);
        Ok(())
    }

    fn usage(&self, db: &Database) {
        let bytes = db.bytes();
        let mut data = self.data.lock().unwrap();
        if data.snapshot.captures.bytes != bytes {
            data.snapshot.captures.bytes = bytes;
            data.snapshot.revision += 1;
            self.dirty.store(true, Ordering::Release);
        }
    }

    // Report drops at most once a second, so a flood cannot flood the log.
    fn report_dropped(&mut self) {
        if self
            .reported
            .is_some_and(|at| at.elapsed() < Duration::from_secs(1))
        {
            return;
        }
        let dropped = self.backlog.take_dropped();
        if dropped > 0 {
            self.reported = Some(Instant::now());
            self.log(
                format!("Did not save {dropped} SIP messages: the capture queue was full"),
                "warn",
            );
        }
    }

    // A successful write ends a failure: clear the banner, and with it the
    // in-memory bound on unsaved history.
    fn recovered(&mut self) {
        if let Some(error) = &self.cleanup_error {
            self.error(error.clone());
            return;
        }
        if !std::mem::take(&mut self.failed) {
            return;
        }
        let mut data = self.data.lock().unwrap();
        let snapshot = &mut data.snapshot;
        if snapshot.captures.error.take().is_some() {
            snapshot.logs.push(system_log(
                "Call history and SIP captures are saved again",
                "info",
            ));
            snapshot.revision += 1;
            self.dirty.store(true, Ordering::Release);
        }
    }

    fn log(&self, message: String, level: &str) {
        let mut data = self.data.lock().unwrap();
        data.snapshot.logs.push(system_log(&message, level));
        data.snapshot.revision += 1;
        self.dirty.store(true, Ordering::Release);
    }

    fn error(&mut self, message: String) {
        self.failed = true;
        let mut data = self.data.lock().unwrap();
        let snapshot = &mut data.snapshot;
        if snapshot.captures.error.as_ref() != Some(&message) {
            snapshot.logs.push(system_log(&message, "error"));
            snapshot.captures.error = Some(message);
            snapshot.revision += 1;
            self.dirty.store(true, Ordering::Release);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Snapshot;

    fn incoming() -> Call {
        let mut snapshot = Snapshot::default();
        snapshot.apply_event(&serde_json::json!({"type": "CALL_INCOMING", "id": "live"}));
        snapshot.calls.pop().unwrap()
    }

    #[test]
    fn healthy_store_commits_an_admitted_live_burst_in_order() {
        let folder = tempfile::tempdir().unwrap();
        let mut state = State::default();
        let mut db = state.restore(folder.path().into()).unwrap();
        let (tx, rx) = mpsc::channel();
        let captures = Captures {
            tx,
            backlog: state.backlog.clone(),
            worker: Mutex::new(None),
        };
        // Fill the queue before the worker runs, independent of disk speed.
        captures.calls(vec![incoming()]);
        let mut log = system_log("", "info");
        log.call_id = Some("live".into());
        log.raw = "x".repeat(96 * 1024);
        for i in 0..256 {
            log.capture.captured_at_us = Some(i);
            captures.message(&log, true);
        }
        captures.stop();
        state.run(&mut db, rx);
        let logs = db.messages("live").unwrap();
        assert_eq!(logs.len(), 256);
        for (i, log) in logs.iter().enumerate() {
            assert_eq!(log.capture.captured_at_us, Some(i as i64));
        }
    }

    #[tokio::test]
    async fn retry_overflow_discards_unknown_traffic_before_live_packets() {
        let folder = tempfile::tempdir().unwrap();
        let captures =
            Captures::start(folder.path().into(), Default::default(), Default::default()).await;
        captures.calls(vec![incoming()]);
        captures.request(Request::Flush).await.unwrap();
        let db = rusqlite::Connection::open(folder.path().join("captures.db")).unwrap();
        db.execute_batch(
            "CREATE TRIGGER offline BEFORE INSERT ON messages BEGIN SELECT RAISE(FAIL, 'offline'); END;",
        )
        .unwrap();
        let mut log = system_log("", "info");
        log.call_id = Some("live".into());
        log.raw = "x".repeat(96 * 1024);
        for _ in 0..128 {
            captures.message(&log, true);
        }
        captures.request(Request::Flush).await.unwrap();
        log.raw.replace_range(..7, "INVITE ");
        for i in 0..96 {
            log.call_id = Some(format!("scan-{i}"));
            captures.message(&log, false);
        }
        captures.request(Request::Flush).await.unwrap();
        db.execute_batch("DROP TRIGGER offline").unwrap();
        let Outcome::Logs(logs) = captures
            .request(Request::Messages("live".into()))
            .await
            .unwrap()
        else {
            panic!("Expected saved messages");
        };
        assert_eq!(logs.len(), 128);
        for (id, count) in [("scan-0", 0), ("scan-95", 1)] {
            let Outcome::Logs(logs) = captures
                .request(Request::Messages(id.into()))
                .await
                .unwrap()
            else {
                panic!("Expected saved messages");
            };
            assert_eq!(logs.len(), count);
        }
    }

    #[tokio::test]
    async fn retry_overflow_cannot_leave_a_persisted_call_live() {
        let folder = tempfile::tempdir().unwrap();
        let data = Arc::new(Mutex::new(Data::default()));
        let captures =
            Captures::start(folder.path().into(), data.clone(), Default::default()).await;
        let mut call = incoming();
        captures.calls(vec![call.clone()]);
        let Outcome::History(rows) = captures
            .request(Request::Search(CallQuery::default()))
            .await
            .unwrap()
        else {
            panic!("Expected saved history");
        };
        assert_eq!(rows[0].state, "ringing");
        let db = rusqlite::Connection::open(folder.path().join("captures.db")).unwrap();
        db.execute_batch(
            "CREATE TRIGGER offline BEFORE INSERT ON calls BEGIN SELECT RAISE(FAIL, 'offline'); END;",
        )
        .unwrap();
        call.state = "ended".into();
        call.ended_at = Some(crate::model::now());
        captures.calls(vec![call.clone()]);
        captures.request(Request::Flush).await.unwrap();
        assert!(data.lock().unwrap().snapshot.captures.error.is_some());
        let mut newer = Vec::new();
        for i in 0..10_000 {
            call.id = format!("newer-{i}");
            newer.push(call.clone());
        }
        captures.calls(newer);
        captures.request(Request::Flush).await.unwrap();
        db.execute_batch("DROP TRIGGER offline").unwrap();
        let Outcome::History(rows) = captures
            .request(Request::Search(CallQuery::default()))
            .await
            .unwrap()
        else {
            panic!("Expected saved history");
        };
        assert!(data.lock().unwrap().snapshot.captures.error.is_none());
        assert_eq!(rows.len(), 1000);
        assert!(rows.iter().all(|row| row.state == "ended"));
    }
}
