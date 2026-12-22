//! Profile-local call history and redacted SIP captures. Only the capture worker
//! owns this connection. The Call-ID is a database key, never a path component.
use crate::{
    diagnostics::redact,
    model::{now, Call, Retention, SipLog},
    query::CallQuery,
};
use chrono::{DateTime, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    path::PathBuf,
    time::Duration,
};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

pub struct Database {
    db: Connection,
    // A second app must not recover or prune the first one's live calls.
    _owner: File,
    directory: PathBuf,
    pub retention: Retention,
    rtp_bytes: u64,
}

fn micros(time: &str) -> Result<i64> {
    Ok(DateTime::parse_from_rfc3339(time)?.timestamp_micros())
}

impl Database {
    pub fn open(directory: PathBuf) -> Result<Self> {
        let owner = File::options()
            .create(true)
            .write(true)
            .truncate(false)
            .open(directory.join("captures.lock"))?;
        owner
            .try_lock()
            .map_err(|e| format!("Capture database locked ({e})"))?;
        let db = Connection::open(directory.join("captures.db"))?;
        // Only the capture worker waits here, never the UI or the engine thread.
        db.busy_timeout(Duration::from_secs(2))?;
        db.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA foreign_keys = ON;
             CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS calls (
                id TEXT PRIMARY KEY, started INTEGER NOT NULL, ended INTEGER,
                peer TEXT, record TEXT
             );
             CREATE INDEX IF NOT EXISTS by_start ON calls(started);
             CREATE INDEX IF NOT EXISTS unclaimed ON calls(started) WHERE record IS NULL;
             CREATE TABLE IF NOT EXISTS messages (
                seq INTEGER PRIMARY KEY,
                call_id TEXT NOT NULL REFERENCES calls(id) ON DELETE CASCADE,
                code INTEGER, record TEXT NOT NULL
             );
             CREATE INDEX IF NOT EXISTS by_call ON messages(call_id, seq);
             CREATE INDEX IF NOT EXISTS by_code ON messages(code, call_id);
             CREATE TABLE IF NOT EXISTS expired_rtp (id TEXT PRIMARY KEY);",
        )?;
        let saved: Option<String> = db
            .query_row(
                "SELECT value FROM settings WHERE key='retention'",
                [],
                |row| row.get(0),
            )
            .optional()?;
        let retention: Retention = saved
            .as_deref()
            .map(serde_json::from_str)
            .transpose()?
            .unwrap_or_default();
        retention.validate()?;
        let mut store = Self {
            db,
            _owner: owner,
            directory,
            retention,
            rtp_bytes: 0,
        };
        let tx = store.db.transaction()?;
        // Never restore control of a call from a previous engine instance.
        let interrupted = tx
            .prepare("SELECT record FROM calls WHERE record IS NOT NULL AND ended IS NULL")?
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for record in interrupted {
            let mut call: Call = serde_json::from_str(&record)?;
            interrupt(&mut call);
            save(&tx, &call)?;
        }
        tx.commit()?;
        Ok(store)
    }

    /// Import `call-history.json` once and return how many unreadable entries
    /// were skipped. The file is removed after the import has committed.
    pub fn import(&mut self) -> Result<usize> {
        let path = self.directory.join("call-history.json");
        if !path.try_exists()? {
            return Ok(0);
        }
        let tx = self.db.transaction()?;
        let mut skipped = 0;
        // The marker and rows commit together. Even a crash before unlinking the
        // JSON cannot re-import calls subsequently removed by retention.
        if tx.execute(
            "INSERT OR IGNORE INTO settings VALUES ('imported','yes')",
            [],
        )? != 0
        {
            let rows: Vec<serde_json::Value> = serde_json::from_slice(&fs::read(&path)?)?;
            for row in rows.into_iter().rev() {
                // One damaged entry must not block the others on every launch.
                let Some(mut call) = serde_json::from_value::<Call>(row)
                    .ok()
                    .filter(|call| {
                        micros(&call.started_at).is_ok()
                            && call.ended_at.as_deref().is_none_or(|t| micros(t).is_ok())
                    })
                else {
                    skipped += 1;
                    continue;
                };
                if tx
                    .prepare("SELECT 1 FROM calls WHERE id=?1")?
                    .exists([&call.id])?
                {
                    continue;
                }
                call.peer = redact(&call.peer);
                call.reason = call.reason.as_deref().map(redact);
                if call.state != "ended" {
                    interrupt(&mut call);
                }
                save(&tx, &call)?;
            }
            tx.commit()?;
        } else {
            drop(tx);
        }
        // Also retry a removal that failed after an earlier import committed.
        fs::remove_file(path)?;
        Ok(skipped)
    }

    /// Save call transitions, then SIP messages in delivery order, in one
    /// transaction. With `prune`, also apply that retention and return the
    /// ended calls it removed.
    pub fn write<'a>(
        &mut self,
        calls: &[Call],
        messages: impl IntoIterator<Item = &'a SipLog>,
        prune: Option<Retention>,
    ) -> Result<HashSet<String>> {
        let tx = self.db.transaction()?;
        for call in calls {
            save(&tx, call)?;
        }
        let mut reserved = false;
        for log in messages {
            reserved |= message(&tx, log)?;
        }
        if reserved {
            prune_unclaimed(&tx)?;
        }
        let removed = match prune {
            Some(retention) => retain(&tx, retention, self.retention)?,
            None => HashSet::new(),
        };
        tx.commit()?;
        if let Some(retention) = prune {
            self.retention = retention;
        }
        Ok(removed)
    }

    pub fn search(&self, query: &CallQuery) -> Result<Vec<Call>> {
        let mut stmt = self.db.prepare(
            "SELECT record FROM calls
             WHERE record IS NOT NULL AND instr(lower(peer), lower(?1)) > 0
               AND instr(lower(id), lower(?2)) > 0
               AND (?3 IS NULL OR started >= ?3) AND (?4 IS NULL OR started < ?4)
               AND (?5 IS NULL OR id IN (SELECT call_id FROM messages WHERE code=?5))
             ORDER BY started DESC, rowid DESC",
        )?;
        let rows = stmt.query_map(
            params![
                query.number,
                query.call_id,
                query.from.map(|d| d.timestamp_micros()),
                query.until.map(|d| d.timestamp_micros()),
                query.response_code
            ],
            |row| row.get::<_, String>(0),
        )?;
        rows.map(|row| Ok(serde_json::from_str(&row?)?)).collect()
    }

    pub fn messages(&self, id: &str) -> Result<Vec<SipLog>> {
        let mut stmt = self
            .db
            .prepare("SELECT record FROM messages WHERE call_id=?1 ORDER BY seq")?;
        let rows = stmt.query_map([id], |row| row.get::<_, String>(0))?;
        rows.map(|row| Ok(serde_json::from_str(&row?)?)).collect()
    }

    pub fn bytes(&self) -> u64 {
        ["captures.db", "captures.db-wal", "captures.db-shm"]
            .iter()
            .filter_map(|name| fs::metadata(self.directory.join(name)).ok())
            .map(|m| m.len())
            .sum::<u64>()
            + self.rtp_bytes
    }

    // Only delete regular files found in the RTP directory that match known
    // calls. A malicious Call-ID must never direct deletion outside the profile.
    pub fn prune_rtp(&mut self) -> Result<()> {
        let directory = self.directory.join("rtp");
        let mut files = HashMap::new();
        self.rtp_bytes = 0;
        if directory.try_exists()? {
            if directory.is_symlink() {
                return Err("RTP directory is a symbolic link".into());
            }
            for entry in fs::read_dir(directory)? {
                let entry = entry?;
                let name = entry.file_name();
                let Some(id) = name.to_str().and_then(|s| s.strip_suffix(".pcapng")) else {
                    continue;
                };
                if entry.file_type()?.is_file() {
                    let bytes = entry.metadata()?.len();
                    self.rtp_bytes += bytes;
                    files.insert(id.to_owned(), (entry.path(), bytes));
                }
            }
        }
        if !files.is_empty() {
            let mut stmt = self.db.prepare(
                "SELECT id, 1 AS expired, 0 AS started, 0 AS position FROM expired_rtp
                    WHERE id NOT IN (SELECT id FROM calls)
                 UNION ALL SELECT id, 0, started, rowid FROM calls WHERE ended IS NOT NULL
                 ORDER BY expired DESC, started, position",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, bool>(1)?))
            })?;
            for row in rows {
                let (id, expired) = row?;
                if !expired && self.rtp_bytes <= u64::from(self.retention.rtp_mb) * 1_000_000 {
                    break;
                }
                if let Some((path, bytes)) = files.remove(&id) {
                    fs::remove_file(path)?;
                    self.rtp_bytes -= bytes;
                }
            }
        }
        self.db.execute("DELETE FROM expired_rtp", [])?;
        Ok(())
    }
}

// The trace callback can precede CALL_INCOMING / CALL_OUTGOING, so an INVITE
// reserves its Call-ID at once. Returns whether it reserved a new one.
fn message(tx: &Connection, log: &SipLog) -> Result<bool> {
    let Some(id) = log.call_id.as_deref().filter(|id| !id.is_empty()) else {
        return Ok(false);
    };
    let existing = tx
        .query_row(
            "SELECT record IS NULL, started FROM calls WHERE id=?1",
            [id],
            |row| Ok((row.get::<_, bool>(0)?, row.get::<_, i64>(1)?)),
        )
        .optional()?;
    let reserved = match existing {
        Some((false, _)) => false,
        Some((true, started)) if started >= unclaimed_cutoff() => {
            // Preserve the initial INVITE. Retransmissions and responses must
            // neither extend the reservation nor grow it without limit.
            if tx
                .prepare("SELECT 1 FROM messages WHERE call_id=?1 LIMIT 1 OFFSET ?2")?
                .exists(params![id, UNCLAIMED_MESSAGES - 1])?
            {
                return Ok(false);
            }
            false
        }
        _ => {
            if existing.is_some() {
                tx.execute("DELETE FROM calls WHERE id=?1 AND record IS NULL", [id])?;
            }
            if !log.raw.starts_with("INVITE ") {
                return Ok(false);
            }
            tx.execute(
                "INSERT INTO calls(id,started) VALUES (?1,?2)",
                params![id, Utc::now().timestamp_micros()],
            )?;
            true
        }
    };
    let code = log
        .raw
        .strip_prefix("SIP/2.0 ")
        .and_then(|line| line.split_whitespace().next()?.parse::<u16>().ok());
    tx.execute(
        "INSERT INTO messages(call_id,code,record) VALUES (?1,?2,?3)",
        params![id, code, serde_json::to_string(log)?],
    )?;
    Ok(reserved)
}

/// Reserved Call-IDs that no lifecycle event claimed are kept at most this
/// long, and only the newest this many.
const UNCLAIMED_MINUTES: i64 = 10;
const UNCLAIMED_LIMIT: u32 = 256;
const UNCLAIMED_MESSAGES: u32 = 32;

fn unclaimed_cutoff() -> i64 {
    (Utc::now() - chrono::Duration::minutes(UNCLAIMED_MINUTES)).timestamp_micros()
}

// An INVITE the engine rejects without a lifecycle event (for example to an
// unknown user) is never claimed. Bound those keys apart from call retention,
// so a scanner cannot fill the disk of an idle client. They never own an RTP
// file or a slot in the user's call history.
fn prune_unclaimed(tx: &Connection) -> Result<()> {
    tx.execute(
        "DELETE FROM calls WHERE record IS NULL AND (started < ?1 OR id IN (
            SELECT id FROM calls WHERE record IS NULL
            ORDER BY started DESC, rowid DESC LIMIT -1 OFFSET ?2
         ))",
        params![unclaimed_cutoff(), UNCLAIMED_LIMIT],
    )?;
    Ok(())
}

fn retain(tx: &Connection, retention: Retention, saved: Retention) -> Result<HashSet<String>> {
    if retention != saved {
        tx.execute(
            "INSERT OR REPLACE INTO settings VALUES ('retention',?1)",
            [serde_json::to_string(&retention)?],
        )?;
    }
    // Live calls never consume a slot. Keep the same newest-first order
    // as history, using rowid to break ties within one millisecond.
    let cutoff = (Utc::now() - chrono::Duration::days(retention.days.into())).timestamp_micros();
    let removed = tx
        .prepare(
            "DELETE FROM calls WHERE ended < ?1 OR id IN (
            SELECT id FROM calls WHERE ended IS NOT NULL AND ended >= ?1
            ORDER BY started DESC, rowid DESC LIMIT -1 OFFSET ?2
         )
         RETURNING id",
        )?
        .query_map(params![cutoff, retention.max_calls], |row| row.get(0))?
        .collect::<rusqlite::Result<HashSet<String>>>()?;
    for id in &removed {
        tx.execute("INSERT OR IGNORE INTO expired_rtp VALUES (?1)", [id])?;
    }
    prune_unclaimed(tx)?;
    Ok(removed)
}

fn save(db: &Connection, call: &Call) -> Result<()> {
    let ended = if call.state == "ended" {
        Some(micros(
            call.ended_at.as_deref().unwrap_or(&call.started_at),
        )?)
    } else {
        None
    };
    db.execute(
        "INSERT INTO calls(id,started,ended,peer,record) VALUES (?1,?2,?3,?4,?5)
         ON CONFLICT(id) DO UPDATE SET started=excluded.started, ended=excluded.ended,
            peer=excluded.peer, record=excluded.record",
        params![
            call.id,
            micros(&call.started_at)?,
            ended,
            call.peer,
            serde_json::to_string(call)?
        ],
    )?;
    Ok(())
}

fn interrupt(call: &mut Call) {
    call.state = "ended".into();
    call.ended_at = Some(now());
    call.reason = Some("Application interrupted".into());
}
