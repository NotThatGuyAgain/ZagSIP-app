#![cfg(feature = "test-fixture")]
use serde_json::{json, Value};
use std::{path::Path, sync::Arc, time::Duration};
use zagsip_core::{
    account::{AccountInput, AccountProfile, Header},
    model::{EngineSettings, Retention, SipCapture, SipLog},
    query::CallQuery,
    registration::{AccountApply, Registration},
    runtime::{
        AccountSaveDisposition, Caller, Command, CommandError, Outcome, Runtime, SwitchDisposition,
        SwitchMode,
    },
};

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{atomic::Ordering, LazyLock, Mutex},
};
use zagsip_core::baresip::{fixture::Fixture, EngineEvent, EngineLog};
#[path = "support/http.rs"]
mod bridge_http;
#[path = "support/redaction.rs"]
mod redaction;

const FIXTURE_REGISTERED: Registration = Registration::Registered {
    effective_expiry_seconds: None,
    sip_outbound: None,
};
static FIXTURES: LazyLock<Mutex<HashMap<PathBuf, Arc<Fixture>>>> = LazyLock::new(Default::default);
fn fixture(folder: &Path) -> Arc<Fixture> {
    FIXTURES
        .lock()
        .unwrap()
        .entry(folder.into())
        .or_default()
        .clone()
}
async fn test_runtime(
    folder: PathBuf,
    _: impl Fn(zagsip_core::model::Snapshot),
) -> Result<Arc<Runtime>, String> {
    std::fs::create_dir_all(&folder).unwrap();
    if !folder.join("accounts.json").exists() {
        zagsip_core::account::save(
            &folder,
            &Default::default(),
            account_input("First;regint=300", "one"),
        )
        .unwrap();
    }
    Runtime::new_with_factory(folder.clone(), |_| {}, fixture(&folder)).await
}

async fn wait_for(runtime: &Runtime, state: &str) {
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if runtime.snapshot().calls.iter().any(|c| c.state == state) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
}

fn configuration(_: &Path) -> EngineSettings {
    EngineSettings::default()
}

async fn captured(runtime: &Arc<Runtime>, id: &str) -> Vec<SipLog> {
    let Outcome::Logs(logs) = runtime
        .execute(
            Command::CallMessages { call_id: id.into() },
            Caller::Desktop,
        )
        .await
        .unwrap()
    else {
        panic!("Expected capture")
    };
    logs
}

fn trace(path: &Path, id: &str, first: &str, sequence: &str, timestamp: i64) {
    fixture(path).emit(EngineEvent::Log(EngineLog::native(
        !first.starts_with("SIP/"), "UDP",
        &format!("{first}\r\ni: {id}\r\nCSeq: {sequence}\r\nAuthorization: Digest username=\"alice\", nonce=\"public\", response=\"private-response\",\r\n cnonce=\"private-cnonce\"\r\nContact: <sip:alice:private-password@example.test>\r\n\r\n"),
        SipCapture {
            source: Some("192.0.2.1:5060".parse().unwrap()),
            destination: Some("[::1]:5080".parse().unwrap()),
            captured_at_us: Some(timestamp),
        },
    )));
}

fn transition(path: &Path, id: &str, kind: &str) {
    fixture(path).emit(EngineEvent::Message(json!({
        "type":kind, "id":id, "peeruri":"sip:204@example.test", "direction":"incoming"
    })));
}

#[tokio::test]
async fn captures_group_by_exact_id_in_delivery_order_and_search_across_calls() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path();
    let runtime = test_runtime(path.into(), |_| {}).await.unwrap();
    runtime
        .execute(Command::Connect(Default::default()), Caller::Desktop)
        .await
        .unwrap();
    let id = "A@example.test";
    let before = chrono::Utc::now() - chrono::Duration::seconds(1);
    trace(
        path,
        "register",
        "REGISTER sip:example.test SIP/2.0",
        "1 REGISTER",
        10,
    );
    trace(
        path,
        "ping",
        "OPTIONS sip:example.test SIP/2.0",
        "1 OPTIONS",
        11,
    );
    trace(
        path,
        id,
        "INVITE sip:204@example.test SIP/2.0",
        "1 INVITE",
        12,
    );
    assert_eq!(captured(&runtime, id).await.len(), 1);
    transition(path, id, "CALL_INCOMING");
    transition(path, "a@example.test", "CALL_INCOMING");
    trace(
        path,
        "a@example.test",
        "SIP/2.0 486 Busy Here",
        "1 INVITE",
        13,
    );
    trace(path, id, "SIP/2.0 200 OK", "1 INVITE", 14);
    trace(
        path,
        id,
        "INVITE sip:204@example.test SIP/2.0",
        "2 INVITE",
        14,
    );
    trace(path, id, "INFO sip:204@example.test SIP/2.0", "3 INFO", 9);
    transition(path, id, "CALL_CLOSED");
    trace(path, id, "SIP/2.0 200 OK", "4 BYE", 15);
    assert!(runtime
        .snapshot()
        .logs
        .iter()
        .any(|log| log.call_id.as_deref() == Some("ping")));
    for outside in ["register", "ping"] {
        assert!(captured(&runtime, outside).await.is_empty());
    }
    for name in ["captures.db", "captures.db-wal"] {
        let bytes = std::fs::read(path.join(name)).unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains("private-"));
    }
    runtime
        .execute(Command::ClearLogs, Caller::Desktop)
        .await
        .unwrap();
    runtime.shutdown().await;
    let runtime = test_runtime(path.into(), |_| {}).await.unwrap();
    let logs = captured(&runtime, id).await;
    assert_eq!(
        logs.iter()
            .map(|l| l.capture.captured_at_us.unwrap())
            .collect::<Vec<_>>(),
        [12, 14, 14, 9, 15]
    );
    assert_eq!(
        logs[0].capture.source.unwrap().to_string(),
        "192.0.2.1:5060"
    );
    assert_eq!(
        logs[0].capture.destination.unwrap().to_string(),
        "[::1]:5080"
    );
    assert!(logs[0].raw.contains("nonce=\"public\""));
    assert!(!serde_json::to_string(&logs).unwrap().contains("private-"));
    assert_eq!(captured(&runtime, "a@example.test").await.len(), 1);
    let query = CallQuery {
        number: "204".into(),
        call_id: "A@EXAMPLE".into(),
        response_code: Some(200),
        from: Some(before),
        until: Some(chrono::Utc::now() + chrono::Duration::seconds(1)),
    };
    for (filter, count) in [
        (query.clone(), 1),
        (
            CallQuery {
                number: "999".into(),
                ..query.clone()
            },
            0,
        ),
        (
            CallQuery {
                call_id: "different".into(),
                ..query.clone()
            },
            0,
        ),
        (
            CallQuery {
                until: Some(before),
                ..query.clone()
            },
            0,
        ),
        (
            CallQuery {
                from: query.until,
                ..query.clone()
            },
            0,
        ),
    ] {
        let Outcome::History(rows) = runtime
            .execute(Command::SearchCalls(filter), Caller::Desktop)
            .await
            .unwrap()
        else {
            panic!("Expected rows")
        };
        assert_eq!(rows.len(), count);
        if count > 0 {
            assert_eq!(rows[0].id, id);
        }
    }
    runtime.shutdown().await;
}

#[tokio::test]
async fn legacy_import_is_atomic_retried_skips_unreadable_rows_and_follows_age_retention() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("call-history.json");
    let row = |id: &str, time: &str| {
        json!({
            "id":id, "peer":"sip:a:private-password@example.test", "direction":"incoming",
            "state":"ended", "startedAt":time, "endedAt":time, "muted":false
        })
    };
    let recent = zagsip_core::model::now();
    let skipped = |runtime: &Arc<Runtime>| {
        runtime
            .snapshot()
            .logs
            .iter()
            .filter(|log| log.raw.contains("Skipped 2 unreadable entries"))
            .count()
    };
    // A file that is not a list imports nothing and is kept for the next launch.
    let failed = format!("[{},", row("rollback", &recent));
    std::fs::write(&path, &failed).unwrap();
    let runtime = test_runtime(folder.path().into(), |_| {}).await.unwrap();
    assert!(runtime.snapshot().captures.error.is_some());
    assert!(runtime.snapshot().calls.is_empty());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), failed);
    runtime.shutdown().await;
    let old = (chrono::Utc::now() - chrono::Duration::days(31)).to_rfc3339();
    // Unreadable entries are skipped and counted; the others are imported.
    std::fs::write(
        &path,
        json!([
            row("broken", "bad-date"),
            row("kept", &recent),
            {"id": 5},
            row("old", &old)
        ])
        .to_string(),
    )
    .unwrap();
    let runtime = test_runtime(folder.path().into(), |_| {}).await.unwrap();
    assert!(!path.exists());
    let saved = runtime.snapshot();
    assert!(saved.captures.error.is_none());
    assert_eq!(skipped(&runtime), 1);
    assert_eq!(saved.calls.len(), 1);
    assert_eq!(saved.calls[0].id, "kept");
    assert!(!saved.calls[0].peer.contains("private-password"));
    runtime.shutdown().await;
    // Simulate a crash after the import committed but before the file was removed.
    std::fs::write(&path, json!([row("second", &recent)]).to_string()).unwrap();
    let runtime = test_runtime(folder.path().into(), |_| {}).await.unwrap();
    assert!(!path.exists());
    assert_eq!(skipped(&runtime), 0);
    assert_eq!(runtime.snapshot().calls.len(), 1);
    assert_eq!(runtime.snapshot().calls[0].id, "kept");
    runtime.shutdown().await;
}

#[tokio::test]
async fn retention_keeps_live_calls_and_prunes_sip_and_rtp_with_history() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path();
    let runtime = test_runtime(path.into(), |_| {}).await.unwrap();
    runtime
        .execute(Command::Connect(Default::default()), Caller::Desktop)
        .await
        .unwrap();
    let initial = runtime.snapshot().captures;
    assert_eq!(
        (
            initial.retention.days,
            initial.retention.max_calls,
            initial.retention.rtp_mb
        ),
        (30, 1000, 1000)
    );
    assert!(initial.bytes > 0);
    for invalid in [
        Retention {
            days: 0,
            ..initial.retention
        },
        Retention {
            max_calls: 10_001,
            ..initial.retention
        },
        Retention {
            rtp_mb: 0,
            ..initial.retention
        },
    ] {
        assert!(matches!(
            runtime
                .execute(Command::SetRetention(invalid), Caller::Desktop)
                .await,
            Err(CommandError::InvalidConfiguration(_))
        ));
    }
    let rtp = path.join("rtp");
    std::fs::create_dir(&rtp).unwrap();
    for id in ["live", "old", "new"] {
        transition(path, id, "CALL_INCOMING");
        trace(
            path,
            id,
            "INVITE sip:204@example.test SIP/2.0",
            "1 INVITE",
            10,
        );
        std::fs::File::create(rtp.join(format!("{id}.pcapng")))
            .unwrap()
            .set_len(400_000)
            .unwrap();
        if id != "live" {
            transition(path, id, "CALL_CLOSED");
        }
    }
    let mut retention = Retention {
        days: 7,
        max_calls: 2,
        rtp_mb: 1,
    };
    runtime
        .execute(Command::SetRetention(retention), Caller::Desktop)
        .await
        .unwrap();
    assert!(!rtp.join("old.pcapng").exists());
    assert!(rtp.join("live.pcapng").exists());
    assert!(rtp.join("new.pcapng").exists());
    assert_eq!(captured(&runtime, "old").await.len(), 1);
    retention.max_calls = 1;
    runtime
        .execute(Command::SetRetention(retention), Caller::Desktop)
        .await
        .unwrap();
    assert!(captured(&runtime, "old").await.is_empty());
    transition(path, "last", "CALL_CLOSED");
    // A late response cannot reopen the capture just evicted by the limit.
    trace(
        path,
        "new",
        "SIP/2.0 487 Request Terminated",
        "1 INVITE",
        11,
    );
    assert!(captured(&runtime, "new").await.is_empty());
    assert!(!rtp.join("new.pcapng").exists());
    assert_eq!(captured(&runtime, "live").await.len(), 1);
    assert!(rtp.join("live.pcapng").exists());
    runtime
        .execute(Command::SetMcp { enabled: true }, Caller::Desktop)
        .await
        .unwrap();
    let Outcome::History(rows) = runtime
        .execute(Command::History, Caller::Mcp)
        .await
        .unwrap()
    else {
        panic!("Expected history")
    };
    assert_eq!(
        rows.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(),
        ["last", "live"]
    );
    assert_eq!(
        runtime
            .execute(Command::SetRetention(Retention::default()), Caller::Mcp)
            .await
            .unwrap_err(),
        CommandError::UnavailableThroughMcp
    );
    runtime.shutdown().await;
    let runtime = test_runtime(path.into(), |_| {}).await.unwrap();
    assert_eq!(runtime.snapshot().captures.retention, retention);
    assert_eq!(runtime.snapshot().calls.len(), 1);
    assert!(!rtp.join("live.pcapng").exists());
    runtime.shutdown().await;
}

#[tokio::test]
async fn sqlite_write_lock_is_reported_and_a_restart_prunes_expired_packets() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path();
    let runtime = test_runtime(path.into(), |_| {}).await.unwrap();
    runtime
        .execute(Command::Connect(Default::default()), Caller::Desktop)
        .await
        .unwrap();
    transition(path, "expired", "CALL_INCOMING");
    trace(
        path,
        "expired",
        "INVITE sip:204@example.test SIP/2.0",
        "1 INVITE",
        10,
    );
    transition(path, "expired", "CALL_CLOSED");
    assert_eq!(captured(&runtime, "expired").await.len(), 1);
    let db = rusqlite::Connection::open(path.join("captures.db")).unwrap();
    db.execute_batch("BEGIN IMMEDIATE").unwrap();
    transition(path, "live", "CALL_INCOMING");
    assert_eq!(runtime.snapshot().calls[0].state, "ringing");
    runtime
        .execute(Command::History, Caller::Desktop)
        .await
        .unwrap();
    assert!(runtime
        .snapshot()
        .captures
        .error
        .unwrap()
        .contains("locked"));
    db.execute_batch("ROLLBACK").unwrap();
    runtime.shutdown().await;
    // Simulate the passage of time without sleeping or changing the system clock.
    db.execute("UPDATE calls SET ended=0 WHERE id='expired'", [])
        .unwrap();
    drop(db);
    let reopened = test_runtime(path.into(), |_| {}).await.unwrap();
    assert!(captured(&reopened, "expired").await.is_empty());
    assert!(!reopened.snapshot().calls.iter().any(|c| c.id == "expired"));
    assert!(reopened.snapshot().captures.error.is_none());
    reopened.shutdown().await;
}

#[tokio::test]
async fn rtp_cleanup_error_survives_queries_and_writes_until_cleanup_succeeds() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path();
    let runtime = test_runtime(path.into(), |_| {}).await.unwrap();
    runtime
        .execute(Command::Connect(Default::default()), Caller::Desktop)
        .await
        .unwrap();
    let rtp = path.join("rtp");
    std::fs::create_dir(&rtp).unwrap();
    let expired = rtp.join("expired.pcapng");
    std::fs::write(&expired, b"placeholder").unwrap();
    transition(path, "expired", "CALL_INCOMING");
    transition(path, "expired", "CALL_CLOSED");
    runtime
        .execute(Command::History, Caller::Desktop)
        .await
        .unwrap();
    let db = rusqlite::Connection::open(path.join("captures.db")).unwrap();
    db.execute("UPDATE calls SET ended=0 WHERE id='expired'", [])
        .unwrap();

    // Deny deletion on Windows. Elsewhere an open file can still be unlinked,
    // so make the directory temporarily unreadable as a directory instead.
    #[cfg(windows)]
    let locked = {
        use std::os::windows::fs::OpenOptionsExt;
        std::fs::File::options()
            .read(true)
            .share_mode(3)
            .open(&expired)
            .unwrap()
    };
    #[cfg(not(windows))]
    {
        std::fs::rename(&rtp, path.join("saved")).unwrap();
        std::fs::write(&rtp, b"blocked").unwrap();
    }
    let prune = || runtime.execute(Command::SetRetention(Retention::default()), Caller::Desktop);
    prune().await.unwrap();
    let error = runtime.snapshot().captures.error.unwrap();
    assert!(error.contains("Cannot prune RTP files"));
    transition(path, "live", "CALL_INCOMING");
    captured(&runtime, "live").await;
    assert_eq!(runtime.snapshot().captures.error.as_ref(), Some(&error));
    #[cfg(windows)]
    drop(locked);
    #[cfg(not(windows))]
    {
        std::fs::remove_file(&rtp).unwrap();
        std::fs::rename(path.join("saved"), &rtp).unwrap();
    }
    prune().await.unwrap();
    assert!(!expired.exists());
    assert!(runtime.snapshot().captures.error.is_none());
    runtime.shutdown().await;
}

#[tokio::test]
async fn a_transient_write_lock_is_retried_and_clears_the_error() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path();
    let runtime = test_runtime(path.into(), |_| {}).await.unwrap();
    runtime
        .execute(Command::Connect(Default::default()), Caller::Desktop)
        .await
        .unwrap();
    let db = rusqlite::Connection::open(path.join("captures.db")).unwrap();
    db.execute_batch("BEGIN IMMEDIATE").unwrap();
    transition(path, "held", "CALL_INCOMING");
    trace(
        path,
        "held",
        "INVITE sip:204@example.test SIP/2.0",
        "1 INVITE",
        10,
    );
    transition(path, "held", "CALL_CLOSED");
    runtime
        .execute(Command::History, Caller::Desktop)
        .await
        .unwrap();
    assert!(runtime
        .snapshot()
        .captures
        .error
        .unwrap()
        .contains("locked"));
    db.execute_batch("ROLLBACK").unwrap();
    // The worker writes the unsaved transitions and packets again without a new event.
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    while runtime.snapshot().captures.error.is_some() {
        assert!(std::time::Instant::now() < deadline, "error not cleared");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(runtime
        .snapshot()
        .logs
        .iter()
        .any(|log| log.raw.contains("saved again")));
    assert_eq!(captured(&runtime, "held").await.len(), 1);
    let Outcome::History(rows) = runtime
        .execute(Command::SearchCalls(CallQuery::default()), Caller::Desktop)
        .await
        .unwrap()
    else {
        panic!("Expected rows")
    };
    assert_eq!(rows.len(), 1);
    assert_eq!((rows[0].id.as_str(), rows[0].state.as_str()), ("held", "ended"));
    runtime.shutdown().await;
}

#[tokio::test]
async fn unclaimed_invites_are_bounded_by_count_and_age() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path();
    let runtime = test_runtime(path.into(), |_| {}).await.unwrap();
    runtime
        .execute(Command::Connect(Default::default()), Caller::Desktop)
        .await
        .unwrap();
    // A scanner's INVITEs that the engine rejects without a lifecycle event.
    for i in 0..300 {
        trace(
            path,
            &format!("scan-{i}"),
            "INVITE sip:100@example.test SIP/2.0",
            "1 INVITE",
            10,
        );
    }
    runtime
        .execute(Command::History, Caller::Desktop)
        .await
        .unwrap();
    let db = rusqlite::Connection::open(path.join("captures.db")).unwrap();
    let unclaimed = || {
        db.query_row(
            "SELECT count(*) FROM calls WHERE record IS NULL",
            [],
            |row| row.get::<_, i64>(0),
        )
        .unwrap()
    };
    assert_eq!(unclaimed(), 256);
    assert!(captured(&runtime, "scan-0").await.is_empty());
    assert_eq!(captured(&runtime, "scan-299").await.len(), 1);
    assert!(runtime.snapshot().calls.is_empty());
    // Simulate the passage of time: the next INVITE removes expired reservations.
    db.execute("UPDATE calls SET started=0 WHERE record IS NULL", [])
        .unwrap();
    trace(
        path,
        "late",
        "INVITE sip:100@example.test SIP/2.0",
        "1 INVITE",
        11,
    );
    runtime
        .execute(Command::History, Caller::Desktop)
        .await
        .unwrap();
    assert_eq!(unclaimed(), 1);
    assert_eq!(captured(&runtime, "late").await.len(), 1);
    drop(db);
    runtime.shutdown().await;
}

#[tokio::test]
async fn repeated_unclaimed_invites_are_bounded_until_the_call_is_claimed() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path();
    let runtime = test_runtime(path.into(), |_| {}).await.unwrap();
    runtime
        .execute(Command::Connect(Default::default()), Caller::Desktop)
        .await
        .unwrap();
    let first = "INVITE sip:100@example.test SIP/2.0";
    let invite = |id, time| trace(path, id, first, "1 INVITE", time);
    for time in 1..=64 {
        invite("repeat", time);
    }
    let logs = captured(&runtime, "repeat").await;
    assert_eq!(logs.len(), 32);
    assert_eq!(logs[0].capture.captured_at_us, Some(1));
    transition(path, "repeat", "CALL_INCOMING");
    invite("repeat", 65);
    assert_eq!(captured(&runtime, "repeat").await.len(), 33);

    invite("expired", 66);
    assert_eq!(captured(&runtime, "expired").await.len(), 1);
    let db = rusqlite::Connection::open(path.join("captures.db")).unwrap();
    db.execute("UPDATE calls SET started=0 WHERE id='expired'", [])
        .unwrap();
    invite("expired", 67);
    let logs = captured(&runtime, "expired").await;
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].capture.captured_at_us, Some(67));
    runtime.shutdown().await;
}

#[tokio::test]
async fn native_invite_is_redacted_exactly_once_before_every_sink() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path();
    let runtime = test_runtime(path.into(), |_| {}).await.unwrap();
    runtime
        .execute(Command::Connect(Default::default()), Caller::Desktop)
        .await
        .unwrap();
    let raw = redaction::invite("INVITE sip:204@example.test SIP/2.0", "192.0.2.1:5060");
    fixture(path).emit(EngineEvent::Log(EngineLog::native(
        true,
        "UDP",
        &raw,
        SipCapture::default(),
    )));
    redaction::check_sinks(&runtime, path).await;
}

#[tokio::test]
async fn captures_redact_digest_credentials_from_any_engine() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path();
    let runtime = test_runtime(path.into(), |_| {}).await.unwrap();
    runtime
        .execute(Command::Connect(Default::default()), Caller::Desktop)
        .await
        .unwrap();
    // A different engine can supply a log without going through native_sip_log.
    let first = "INVITE sip:204:private-password@example.test SIP/2.0";
    let raw = redaction::invite(first, "192.0.2.1:5060");
    fixture(path).emit(EngineEvent::Log(EngineLog::unredacted(SipLog {
        id: "unredacted".into(),
        time: zagsip_core::model::now(),
        direction: "outbound".into(),
        level: "info".into(),
        summary: first.into(),
        raw,
        call_id: Some(redaction::ID.into()),
        method: Some("INVITE".into()),
        transport: Some("UDP".into()),
        capture: SipCapture::default(),
        account: None,
    })));
    redaction::check_sinks(&runtime, path).await;
}

#[tokio::test]
async fn late_unredacted_packet_is_sanitized_before_capture() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path();
    let runtime = test_runtime(path.into(), |_| {}).await.unwrap();
    runtime
        .execute(Command::Connect(Default::default()), Caller::Desktop)
        .await
        .unwrap();
    transition(path, "late", "CALL_INCOMING");
    runtime
        .execute(Command::Disconnect, Caller::Desktop)
        .await
        .unwrap();
    let mut log = zagsip_core::diagnostics::system_log("", "info");
    log.direction = "outbound".into();
    log.call_id = Some("late".into());
    log.summary = "BYE sip:user:private-password@example.test SIP/2.0".into();
    log.raw = format!(
        "{}\r\nCall-ID: late\r\nAuthorization: Digest username=user, response=private-token\r\n\r\n",
        log.summary
    );
    fixture(path).emit(EngineEvent::Log(EngineLog::unredacted(log)));
    let logs = captured(&runtime, "late").await;
    assert_eq!(logs.len(), 1);
    assert!(logs[0]
        .raw
        .contains("Digest username=user, response=[REDACTED]"));
    assert!(!serde_json::to_string(&logs).unwrap().contains("private-"));
    runtime.shutdown().await;
}

#[tokio::test]
async fn locked_database_does_not_prevent_calling_or_recover_another_instances_calls() {
    let folder = tempfile::tempdir().unwrap();
    let first = test_runtime(folder.path().into(), |_| {}).await.unwrap();
    let second = test_runtime(folder.path().into(), |_| {}).await.unwrap();
    assert!(second.snapshot().captures.error.unwrap().contains("locked"));
    second
        .execute(Command::Connect(Default::default()), Caller::Desktop)
        .await
        .unwrap();
    transition(folder.path(), "in-memory", "CALL_INCOMING");
    assert_eq!(second.snapshot().calls[0].state, "ringing");
    second.shutdown().await;
    first.shutdown().await;
}

#[tokio::test]
async fn call_history_survives_closing_and_reopening_the_app() {
    let folder = tempfile::tempdir().unwrap();
    let runtime = test_runtime(folder.path().into(), |_| {}).await.unwrap();
    runtime
        .execute(Command::Connect(EngineSettings::default()), Caller::Desktop)
        .await
        .unwrap();
    for kind in ["CALL_INCOMING", "CALL_ESTABLISHED", "CALL_CLOSED"] {
        fixture(folder.path()).emit(EngineEvent::Message(json!({
            "type": kind, "id": "saved-call", "direction": "incoming",
            "peeruri": "sip:204@example.test", "param": "Normal call clearing"
        })));
    }
    let expected = serde_json::to_value(&runtime.snapshot().calls).unwrap();
    assert_eq!(expected.as_array().unwrap().len(), 1);
    // Save as events arrive, rather than depending on a clean shutdown.
    let Outcome::History(saved) = runtime
        .execute(Command::SearchCalls(CallQuery::default()), Caller::Desktop)
        .await
        .unwrap()
    else {
        panic!("Expected saved history")
    };
    assert_eq!(serde_json::to_value(saved).unwrap(), expected);
    assert!(!folder.path().join("call-history.json").exists());
    runtime.shutdown().await;
    drop(runtime);

    let reopened = test_runtime(folder.path().into(), |_| {}).await.unwrap();
    let Outcome::History(calls) = reopened
        .execute(Command::History, Caller::Desktop)
        .await
        .unwrap()
    else {
        panic!("Expected call history");
    };
    reopened.shutdown().await;
    assert_eq!(serde_json::to_value(calls).unwrap(), expected);
}

#[tokio::test]
async fn call_history_restores_interrupted_calls_as_ended() {
    for graceful in [true, false] {
        let folder = tempfile::tempdir().unwrap();
        let runtime = test_runtime(folder.path().into(), |_| {}).await.unwrap();
        runtime
            .execute(Command::Connect(EngineSettings::default()), Caller::Desktop)
            .await
            .unwrap();
        for kind in ["CALL_OUTGOING", "CALL_ESTABLISHED"] {
            fixture(folder.path()).emit(EngineEvent::Message(json!({
                "type": kind, "id": "interrupted", "direction": "outgoing",
                "peeruri": "sip:204@example.test"
            })));
        }
        let previous = runtime.snapshot().calls[0].clone();
        if graceful {
            runtime.shutdown().await;
        }
        drop(runtime);

        let reopened = test_runtime(folder.path().into(), |_| {}).await.unwrap();
        let snapshot = reopened.snapshot();
        reopened.shutdown().await;
        assert_eq!(snapshot.calls.len(), 1);
        let call = &snapshot.calls[0];
        assert_eq!(call.id, previous.id);
        assert_eq!(call.started_at, previous.started_at);
        assert_eq!(call.answered_at, previous.answered_at);
        assert_eq!(call.state, "ended");
        assert!(call.ended_at.is_some());
        assert!(call.reason.is_some());
        assert!(snapshot.current_call_id.is_none());
        assert!(!snapshot.pending_dial);
    }
}

#[tokio::test]
async fn call_history_retains_more_than_200_calls_across_restarts() {
    let folder = tempfile::tempdir().unwrap();
    let runtime = test_runtime(folder.path().into(), |_| {}).await.unwrap();
    runtime
        .execute(Command::Connect(EngineSettings::default()), Caller::Desktop)
        .await
        .unwrap();
    for index in 0..205 {
        fixture(folder.path()).emit(EngineEvent::Message(json!({
            "type": "CALL_CLOSED", "id": format!("call-{index}"), "direction": "incoming",
            "peeruri": "sip:204@example.test"
        })));
    }
    runtime.shutdown().await;
    drop(runtime);
    let reopened = test_runtime(folder.path().into(), |_| {}).await.unwrap();
    let calls = reopened.snapshot().calls;
    reopened.shutdown().await;
    assert_eq!(calls.len(), 205);
    assert_eq!(calls.first().unwrap().id, "call-204");
    assert_eq!(calls.last().unwrap().id, "call-0");
}

#[tokio::test]
async fn call_history_storage_failures_are_reported_without_interrupting_calls() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("captures.db");
    std::fs::write(&path, "corrupt").unwrap();
    let runtime = test_runtime(folder.path().into(), |_| {}).await.unwrap();
    assert!(runtime
        .snapshot()
        .logs
        .iter()
        .any(|log| { log.level == "error" && log.raw.contains("Cannot restore call history") }));
    runtime
        .execute(Command::Connect(EngineSettings::default()), Caller::Desktop)
        .await
        .unwrap();
    fixture(folder.path()).emit(EngineEvent::Message(json!({
        "type": "CALL_INCOMING", "id": "unsaved", "direction": "incoming"
    })));
    assert_eq!(runtime.snapshot().calls[0].state, "ringing");
    assert!(runtime.snapshot().captures.error.is_some());
    runtime.shutdown().await;
    assert_eq!(std::fs::read_to_string(path).unwrap(), "corrupt");
}

#[tokio::test]
async fn credential_uris_are_redacted_in_status_history_and_exports_but_ids_stay_opaque() {
    let folder = tempfile::tempdir().unwrap();
    let runtime = test_runtime(folder.path().into(), |_| {}).await.unwrap();
    runtime
        .execute(Command::Connect(EngineSettings::default()), Caller::Desktop)
        .await
        .unwrap();
    let id = "sip:opaque:keep-me@example.test";
    for kind in ["CALL_INCOMING", "CALL_CLOSED"] {
        fixture(folder.path()).emit(EngineEvent::Message(json!({
            "type":kind, "id":id, "direction":"incoming",
            "peeruri":"sips:alice:peer-secret@example.test",
            "accountaor":"sip:dut:account-secret@example.test",
            "param":"sip:alice:reason-secret@example.test"
        })));
    }
    let Outcome::Status(snapshot) = runtime
        .execute(Command::Status, Caller::Desktop)
        .await
        .unwrap()
    else {
        panic!("Expected status");
    };
    let history = runtime
        .execute(Command::History, Caller::Desktop)
        .await
        .unwrap();
    runtime.shutdown().await;
    assert_eq!(snapshot.account, "sip:dut:[REDACTED]@example.test");
    assert_eq!(snapshot.calls[0].id, id);
    assert_eq!(snapshot.calls[0].peer, "sips:alice:[REDACTED]@example.test");
    assert_eq!(
        snapshot.calls[0].reason.as_deref(),
        Some("sip:alice:[REDACTED]@example.test")
    );
    let Outcome::History(calls) = history else {
        panic!("Expected exportable history");
    };
    let exported = serde_json::to_string(&calls).unwrap();
    let reopened = test_runtime(folder.path().into(), |_| {}).await.unwrap();
    let saved = serde_json::to_string(&reopened.snapshot().calls).unwrap();
    reopened.shutdown().await;
    for secret in ["peer-secret", "account-secret", "reason-secret"] {
        assert!(!exported.contains(secret));
        assert!(!saved.contains(secret));
        assert!(!serde_json::to_string(&snapshot).unwrap().contains(secret));
    }
    let saved: Value = serde_json::from_str(&saved).unwrap();
    assert_eq!(saved[0]["id"], id);
}

#[tokio::test]
async fn engine_loss_clears_an_unconfirmed_dial_and_ends_an_unrelated_incoming_call() {
    let folder = tempfile::tempdir().unwrap();
    let runtime = test_runtime(folder.path().into(), |_| {}).await.unwrap();
    runtime
        .execute(Command::Connect(EngineSettings::default()), Caller::Desktop)
        .await
        .unwrap();
    runtime
        .execute(
            Command::Dial {
                target: "pending-with-incoming".into(),
                account_id: None,
            },
            Caller::Desktop,
        )
        .await
        .unwrap();
    assert!(runtime.snapshot().pending_dial);
    assert_eq!(runtime.snapshot().calls[0].state, "ringing");
    fixture(folder.path()).emit(EngineEvent::Stopped("Adapter lost".into()));
    let snapshot = runtime.snapshot();
    runtime.shutdown().await;
    assert_eq!(snapshot.engine, "offline");
    assert_eq!(snapshot.registration, Registration::Offline);
    assert!(!snapshot.pending_dial);
    assert!(snapshot.current_call_id.is_none());
    assert_eq!(snapshot.calls[0].state, "ended");
    assert_eq!(snapshot.calls[0].reason.as_deref(), Some("Adapter lost"));
}

#[tokio::test]
async fn desktop_and_ai_share_call_state_acknowledgments_and_redacted_diagnostics() {
    let folder = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    let runtime = test_runtime(folder.path().into(), |_| {}).await.unwrap();
    assert!(
        runtime
            .execute(Command::Status, Caller::Mcp)
            .await
            .unwrap_err()
            == CommandError::AccessDisabled
    );
    runtime
        .execute(
            Command::Connect(configuration(config.path())),
            Caller::Desktop,
        )
        .await
        .unwrap();
    assert_eq!(runtime.snapshot().engine, "connected");
    assert_eq!(runtime.snapshot().registration, FIXTURE_REGISTERED);
    runtime
        .execute(Command::SetMcp { enabled: true }, Caller::Desktop)
        .await
        .unwrap();
    assert!(runtime
        .execute(Command::SetMcp { enabled: false }, Caller::Mcp)
        .await
        .is_err());
    assert!(matches!(
        runtime
            .execute(
                Command::Dial {
                    target: "sip:reject@example.test".into(),
                    account_id: None,
                },
                Caller::Mcp
            )
            .await,
        Err(CommandError::Engine(
            zagsip_core::baresip::EngineError::Rejected(_)
        ))
    ));
    assert!(runtime.snapshot().calls.is_empty());
    runtime
        .execute(
            Command::Dial {
                target: "204".into(),
                account_id: None,
            },
            Caller::Mcp,
        )
        .await
        .unwrap();
    wait_for(&runtime, "active").await;
    assert!(runtime
        .execute(
            Command::Dial {
                target: "205".into(),
                account_id: None,
            },
            Caller::Desktop
        )
        .await
        .is_err());
    runtime
        .execute(
            Command::Mute {
                call_id: None,
                muted: true,
            },
            Caller::Desktop,
        )
        .await
        .unwrap();
    assert!(runtime.snapshot().calls[0].muted);
    runtime
        .execute(
            Command::Hold {
                call_id: None,
                held: true,
            },
            Caller::Mcp,
        )
        .await
        .unwrap();
    assert_eq!(runtime.snapshot().calls[0].state, "held");
    runtime
        .execute(
            Command::Hold {
                call_id: None,
                held: false,
            },
            Caller::Desktop,
        )
        .await
        .unwrap();
    runtime
        .execute(
            Command::Dtmf {
                call_id: None,
                digits: "12#".into(),
            },
            Caller::Mcp,
        )
        .await
        .unwrap();
    assert!(runtime
        .execute(
            Command::Dtmf {
                call_id: None,
                digits: "12\n/quit".into()
            },
            Caller::Mcp
        )
        .await
        .is_err());
    tokio::time::timeout(Duration::from_secs(2), async {
        while !runtime.snapshot().logs.iter().any(|l| l.call_id.is_some()) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    // Digest context stays readable; response and cnonce never reach state, disk, MCP or export.
    let visible = concat!(
        r#"Authorization: Digest username="fixture", realm="example.test", nonce="fixture-nonce", "#,
        r#"uri="sip:204@example.test", response="[REDACTED]", qop=auth, cnonce="[REDACTED]", nc=00000001"#,
    );
    let secrets = ["secret-fixture-value", "secret-fixture-cnonce"];
    let trace = serde_json::to_string(&runtime.snapshot()).unwrap();
    assert!(secrets.iter().all(|secret| !trace.contains(secret)));
    assert!(runtime
        .snapshot()
        .logs
        .iter()
        .any(|l| l.raw.contains(visible)));
    let disk = std::fs::read_to_string(folder.path().join("logs/sip.jsonl")).unwrap();
    assert!(secrets.iter().all(|secret| !disk.contains(secret)));
    assert!(disk.lines().any(|line| {
        let log: serde_json::Value = serde_json::from_str(line).unwrap();
        log["raw"].as_str().is_some_and(|raw| raw.contains(visible))
    }));
    for caller in [Caller::Mcp, Caller::Desktop] {
        let Outcome::Logs(logs) = runtime
            .execute(Command::Logs(Default::default()), caller)
            .await
            .unwrap()
        else {
            panic!("Expected exportable logs");
        };
        let json = serde_json::to_string_pretty(&logs).unwrap();
        assert!(secrets.iter().all(|secret| !json.contains(secret)));
        assert!(logs.iter().any(|l| l.raw.contains(visible)));
    }
    runtime
        .execute(Command::Hangup { call_id: None }, Caller::Desktop)
        .await
        .unwrap();
    wait_for(&runtime, "ended").await;
    runtime
        .execute(Command::SetMcp { enabled: false }, Caller::Desktop)
        .await
        .unwrap();
    assert!(runtime
        .execute(Command::History, Caller::Mcp)
        .await
        .is_err());
    runtime.shutdown().await;
    assert_eq!(runtime.snapshot().engine, "offline");
}

#[tokio::test]
async fn unexpected_engine_exit_ends_current_calls_and_allows_reconnect() {
    let folder = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    let runtime: Arc<Runtime> = test_runtime(folder.path().into(), |_| {}).await.unwrap();
    let settings = configuration(config.path());
    runtime
        .execute(Command::Connect(settings.clone()), Caller::Desktop)
        .await
        .unwrap();
    runtime
        .execute(
            Command::Dial {
                target: "204".into(),
                account_id: None,
            },
            Caller::Desktop,
        )
        .await
        .unwrap();
    wait_for(&runtime, "active").await;
    let _ = runtime
        .execute(
            Command::Dtmf {
                call_id: None,
                digits: "999".into(),
            },
            Caller::Desktop,
        )
        .await;
    tokio::time::timeout(Duration::from_secs(3), async {
        while runtime.snapshot().engine != "offline" {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(runtime.snapshot().calls[0].state, "ended");
    runtime
        .execute(Command::Connect(settings), Caller::Desktop)
        .await
        .unwrap();
    assert_eq!(runtime.snapshot().engine, "connected");
    runtime.shutdown().await;
}

#[tokio::test]
async fn an_acknowledged_dial_reserves_the_line_until_its_call_event_arrives() {
    let folder = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    let runtime = test_runtime(folder.path().into(), |_| {}).await.unwrap();
    runtime
        .execute(
            Command::Connect(configuration(config.path())),
            Caller::Desktop,
        )
        .await
        .unwrap();
    runtime
        .execute(
            Command::Dial {
                target: "slow".into(),
                account_id: None,
            },
            Caller::Desktop,
        )
        .await
        .unwrap();
    assert!(runtime.snapshot().pending_dial);
    assert!(
        runtime
            .execute(
                Command::Dial {
                    target: "205".into(),
                    account_id: None,
                },
                Caller::Desktop
            )
            .await
            .unwrap_err()
            == CommandError::DialPending
    );
    wait_for(&runtime, "active").await;
    assert!(!runtime.snapshot().pending_dial);
    runtime.shutdown().await;
}

#[tokio::test]
async fn acknowledgment_timeout_is_typed_and_keeps_the_ambiguous_dial_reserved() {
    let folder = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    let runtime = test_runtime(folder.path().into(), |_| {}).await.unwrap();
    runtime
        .execute(
            Command::Connect(configuration(config.path())),
            Caller::Desktop,
        )
        .await
        .unwrap();
    let error = runtime
        .execute(
            Command::Dial {
                target: "ack-timeout".into(),
                account_id: None,
            },
            Caller::Desktop,
        )
        .await
        .unwrap_err();
    assert!(matches!(
        error,
        CommandError::Engine(zagsip_core::baresip::EngineError::AcknowledgmentTimeout)
    ));
    assert!(runtime.snapshot().pending_dial);
    assert!(matches!(
        runtime
            .execute(
                Command::Dial {
                    target: "204".into(),
                    account_id: None,
                },
                Caller::Desktop
            )
            .await,
        Err(CommandError::DialPending)
    ));
    runtime.shutdown().await;
}

#[tokio::test]
async fn definitive_rejection_with_timeout_in_its_message_releases_the_dial_reservation() {
    let folder = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    let runtime = test_runtime(folder.path().into(), |_| {}).await.unwrap();
    runtime
        .execute(
            Command::Connect(configuration(config.path())),
            Caller::Desktop,
        )
        .await
        .unwrap();
    assert!(matches!(
        runtime
            .execute(
                Command::Dial {
                    target: "sip:timed-out-rejection@example.test".into(),
                    account_id: None,
                },
                Caller::Desktop
            )
            .await,
        Err(CommandError::Engine(
            zagsip_core::baresip::EngineError::Rejected(_)
        ))
    ));
    assert!(!runtime.snapshot().pending_dial);
    runtime
        .execute(
            Command::Dial {
                target: "204".into(),
                account_id: None,
            },
            Caller::Desktop,
        )
        .await
        .unwrap();
    wait_for(&runtime, "active").await;
    runtime.shutdown().await;
}

#[tokio::test]
async fn incoming_call_can_be_answered_and_ended_through_the_shared_interface() {
    let folder = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    let settings = configuration(config.path());
    fixture(folder.path())
        .incoming
        .store(true, Ordering::Release);
    let runtime = test_runtime(folder.path().into(), |_| {}).await.unwrap();
    runtime
        .execute(Command::Connect(settings), Caller::Desktop)
        .await
        .unwrap();
    wait_for(&runtime, "ringing").await;
    assert_eq!(runtime.snapshot().calls[0].direction, "incoming");
    runtime
        .execute(Command::Answer { call_id: None }, Caller::Desktop)
        .await
        .unwrap();
    wait_for(&runtime, "active").await;
    assert!(runtime.snapshot().calls[0].answered_at.is_some());
    assert!(runtime
        .execute(Command::Answer { call_id: None }, Caller::Desktop)
        .await
        .is_err());
    runtime
        .execute(Command::Hangup { call_id: None }, Caller::Desktop)
        .await
        .unwrap();
    wait_for(&runtime, "ended").await;
    runtime.shutdown().await;
}

#[tokio::test]
async fn revoking_ai_access_rejects_queued_actions_without_waiting_for_the_engine() {
    let folder = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    let runtime = test_runtime(folder.path().into(), |_| {}).await.unwrap();
    runtime
        .execute(
            Command::Connect(configuration(config.path())),
            Caller::Desktop,
        )
        .await
        .unwrap();
    runtime
        .execute(
            Command::Dial {
                target: "204".into(),
                account_id: None,
            },
            Caller::Desktop,
        )
        .await
        .unwrap();
    wait_for(&runtime, "active").await;
    runtime
        .execute(Command::SetMcp { enabled: true }, Caller::Desktop)
        .await
        .unwrap();
    let calling = runtime.clone();
    let action = tokio::spawn(async move {
        calling
            .execute(
                Command::Dtmf {
                    call_id: None,
                    digits: "888".into(),
                },
                Caller::Mcp,
            )
            .await
    });
    tokio::time::timeout(Duration::from_secs(2), async {
        while !runtime
            .snapshot()
            .logs
            .iter()
            .any(|l| l.summary.starts_with("MCP requested dtmf"))
        {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .unwrap();
    let querying = runtime.clone();
    let queued = tokio::spawn(async move { querying.execute(Command::History, Caller::Mcp).await });
    runtime
        .execute(Command::SetMcp { enabled: false }, Caller::Desktop)
        .await
        .unwrap();
    assert!(!runtime.snapshot().mcp_enabled);
    assert!(
        !action.is_finished(),
        "Revocation must complete before the outstanding engine acknowledgment"
    );
    action.await.unwrap().unwrap();
    assert!(queued.await.unwrap().unwrap_err() == CommandError::AccessDisabled);
    runtime.shutdown().await;
}

async fn managed_runtime(folder: &Path) -> Arc<Runtime> {
    let runtime = test_runtime(folder.into(), |_| {}).await.unwrap();
    // Engine settings are persisted by connect; bootstrap a managed account first.
    let settings = EngineSettings::default();
    let input = account_input("First;regint=300", "one");
    let settings = zagsip_core::account::save(folder, &settings, input).unwrap();
    runtime
        .execute(Command::Connect(settings), Caller::Desktop)
        .await
        .unwrap();
    runtime
}
fn account_input(display: &str, value: &str) -> AccountInput {
    AccountInput {
        profile: AccountProfile {
            server: "example.test".into(),
            username: "test".into(),
            transport: "udp".into(),
            display_name: display.into(),
            headers: vec![Header {
                name: "X-Test".into(),
                value: value.into(),
            }],
            ..Default::default()
        },
        password: "fixture-private-password".into(),
        ..Default::default()
    }
}
fn saved(outcome: Outcome) -> (EngineSettings, AccountSaveDisposition) {
    let Outcome::AccountSaved { settings, applied } = outcome else {
        panic!("Expected saved account")
    };
    (settings, applied)
}
fn profile(outcome: Outcome) -> AccountProfile {
    let Outcome::AccountSettings(profile) = outcome else {
        panic!("Expected account profile")
    };
    profile
}
fn auto_connect(outcome: Outcome) -> bool {
    let Outcome::Preferences { auto_connect } = outcome else {
        panic!("Expected preferences")
    };
    auto_connect
}
fn observations(folder: &Path, intent: &str) -> Vec<Value> {
    fixture(folder)
        .observations()
        .into_iter()
        .filter(|v| v["intent"] == intent)
        .collect()
}

#[tokio::test]
async fn status_exposes_typed_registration_to_mcp_callers() {
    let folder = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    let runtime = test_runtime(folder.path().into(), |_| {}).await.unwrap();
    runtime
        .execute(
            Command::Connect(configuration(config.path())),
            Caller::Desktop,
        )
        .await
        .unwrap();
    runtime
        .execute(Command::SetMcp { enabled: true }, Caller::Desktop)
        .await
        .unwrap();
    let Outcome::Status(status) = runtime.execute(Command::Status, Caller::Mcp).await.unwrap()
    else {
        panic!("Expected status")
    };
    assert_eq!(status.registration, FIXTURE_REGISTERED);
    assert_eq!(status.registration.label(), "Registered");
    assert_eq!(status.registration.reason(), "");
    assert_eq!(status.account_apply.is_pending(), false);
    runtime.shutdown().await;
}

#[tokio::test]
async fn startup_account_application_failure_is_reported_separately_from_disconnection() {
    let folder = tempfile::tempdir().unwrap();
    saved_profile(folder.path(), "example.test").await;
    let runtime = test_runtime(folder.path().into(), |_| {}).await.unwrap();
    let mut changed = account_input("Startup failure", "value");
    changed.profile.headers[0].name = "X-Fail".into();
    runtime
        .execute(
            Command::SaveAccount {
                input: changed,
                engine_settings: None,
                connect: false,
            },
            Caller::Desktop,
        )
        .await
        .unwrap();
    runtime.startup().await.unwrap().unwrap_err();
    let Outcome::Status(status) = runtime
        .execute(Command::Status, Caller::Desktop)
        .await
        .unwrap()
    else {
        panic!("Expected status")
    };
    assert_eq!(status.registration, Registration::Offline);
    assert_eq!(
        status.account_apply,
        AccountApply::Failed {
            error: "Fixture rejected header".into()
        }
    );
    runtime.shutdown().await;
}

#[tokio::test]
async fn rejected_register_command_reports_a_line_failure_instead_of_registering_forever() {
    let folder = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    let settings = configuration(config.path());

    let runtime = test_runtime(folder.path().into(), |_| {}).await.unwrap();
    runtime
        .execute(Command::Connect(settings), Caller::Desktop)
        .await
        .unwrap();
    fixture(folder.path())
        .reject_register
        .store(true, Ordering::Release);
    runtime
        .execute(Command::Register, Caller::Desktop)
        .await
        .unwrap_err();
    let Outcome::Status(status) = runtime
        .execute(Command::Status, Caller::Desktop)
        .await
        .unwrap()
    else {
        panic!("Expected status")
    };
    assert_eq!(
        status.registration,
        Registration::Failed {
            reason: "Fixture cannot register now".into()
        }
    );
    assert!(matches!(status.account_apply, AccountApply::Failed { .. }));
    runtime.shutdown().await;
}

#[tokio::test]
async fn status_tracks_registration_events_and_clears_sanitized_failure_reasons() {
    let folder = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    let settings = configuration(config.path());

    let runtime = test_runtime(folder.path().into(), |_| {}).await.unwrap();
    runtime
        .execute(Command::Connect(settings), Caller::Desktop)
        .await
        .unwrap();
    runtime
        .execute(
            Command::Dial {
                target: "204".into(),
                account_id: None,
            },
            Caller::Desktop,
        )
        .await
        .unwrap();
    wait_for(&runtime, "active").await;
    for (digits, state, reason) in [
        ("1", Registration::Registering, ""),
        (
            "2",
            Registration::Failed {
                reason: "403 Forbidden auth_pass=[REDACTED]".into(),
            },
            "403 Forbidden auth_pass=[REDACTED]",
        ),
        ("3", Registration::Unregistered, ""),
        ("4", FIXTURE_REGISTERED, ""),
    ] {
        let event = match digits {
            "1" => "REGISTERING",
            "2" => "REGISTER_FAIL",
            "3" => "UNREGISTERING",
            _ => "REGISTER_OK",
        };
        fixture(folder.path()).emit(EngineEvent::Message(json!({"type":event,"param":if digits == "2" {"403 Forbidden auth_pass=fixture-private-password"} else {""}})));
        runtime
            .execute(
                Command::Dtmf {
                    call_id: None,
                    digits: digits.into(),
                },
                Caller::Desktop,
            )
            .await
            .unwrap();
        let status = tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                let Outcome::Status(status) = runtime
                    .execute(Command::Status, Caller::Desktop)
                    .await
                    .unwrap()
                else {
                    panic!("Expected status")
                };
                if status.registration == state {
                    break status;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(status.registration.reason(), reason);
        assert_eq!(status.account_apply, AccountApply::Applied);
    }
    runtime
        .execute(Command::Disconnect, Caller::Desktop)
        .await
        .unwrap();
    let Outcome::Status(status) = runtime
        .execute(Command::Status, Caller::Desktop)
        .await
        .unwrap()
    else {
        panic!("Expected status")
    };
    assert_eq!(status.registration, Registration::Offline);
    assert_eq!(status.registration.reason(), "");
    runtime.shutdown().await;
}

#[tokio::test]
async fn saving_an_account_applies_the_new_identity_without_restarting_the_engine() {
    let folder = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    let runtime = test_runtime(folder.path().into(), |_| {}).await.unwrap();
    runtime
        .execute(
            Command::Connect(configuration(config.path())),
            Caller::Desktop,
        )
        .await
        .unwrap();
    let mut input = account_input("Managed User", "new");
    input.profile.username = "new-user".into();
    let result = runtime
        .execute(
            Command::SaveAccount {
                input: input,
                engine_settings: None,
                connect: false,
            },
            Caller::Desktop,
        )
        .await
        .unwrap();
    assert_eq!(saved(result).1, AccountSaveDisposition::Now);
    let applied = observations(folder.path(), "applyAccount");
    assert_eq!(applied.last().unwrap()["profile"]["username"], "new-user");
    assert_eq!(
        applied.last().unwrap()["profile"]["displayName"],
        "Managed User"
    );
    assert_eq!(observations(folder.path(), "start").len(), 1);
    runtime.shutdown().await;
}

#[tokio::test]
async fn account_edits_reprovision_without_restarting_the_engine() {
    let folder = tempfile::tempdir().unwrap();
    let runtime = managed_runtime(folder.path()).await;
    let result = runtime
        .execute(
            Command::SaveAccount {
                input: account_input("New Name", "100% with spaces"),
                engine_settings: None,
                connect: false,
            },
            Caller::Desktop,
        )
        .await
        .unwrap();
    assert_eq!(saved(result).1, AccountSaveDisposition::Now);
    assert_eq!(runtime.snapshot().engine, "connected");
    assert_eq!(runtime.snapshot().account_apply, AccountApply::Applied);
    assert_eq!(observations(folder.path(), "start").len(), 1);
    let applied = observations(folder.path(), "applyAccount");
    assert_eq!(applied.len(), 2);
    assert_eq!(applied[0]["profile"]["displayName"], "First;regint=300");
    assert_eq!(applied[1]["profile"]["displayName"], "New Name");
    assert_eq!(
        applied[1]["profile"]["headers"][0]["value"],
        "100% with spaces"
    );
    assert!(!serde_json::to_string(&runtime.snapshot())
        .unwrap()
        .contains("fixture-private-password"));
    runtime.shutdown().await;
}

#[tokio::test]
async fn account_edits_wait_until_the_last_call_ends_and_use_the_latest_saved_profile() {
    let folder = tempfile::tempdir().unwrap();
    let runtime = managed_runtime(folder.path()).await;
    runtime
        .execute(
            Command::Dial {
                target: "slow".into(),
                account_id: None,
            },
            Caller::Desktop,
        )
        .await
        .unwrap();
    assert!(runtime.snapshot().pending_dial);
    for name in ["Deferred", "Latest"] {
        let result = runtime
            .execute(
                Command::SaveAccount {
                    input: account_input(name, name),
                    engine_settings: None,
                    connect: false,
                },
                Caller::Desktop,
            )
            .await
            .unwrap();
        assert_eq!(saved(result).1, AccountSaveDisposition::AfterCall);
    }
    assert_eq!(runtime.snapshot().account_apply, AccountApply::Pending);
    assert_eq!(observations(folder.path(), "applyAccount").len(), 1);
    wait_for(&runtime, "active").await;
    runtime
        .execute(Command::Hangup { call_id: None }, Caller::Desktop)
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        while runtime.snapshot().account_apply.is_pending() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(runtime.snapshot().account_apply, AccountApply::Applied);
    let applied = observations(folder.path(), "applyAccount");
    assert_eq!(applied.len(), 2);
    assert_eq!(applied[1]["profile"]["displayName"], "Latest");
    assert_eq!(runtime.snapshot().engine, "connected");
    runtime.shutdown().await;
}

#[tokio::test]
async fn rejected_account_application_reports_failure_and_can_be_retried_without_reconnect() {
    let folder = tempfile::tempdir().unwrap();
    let runtime = managed_runtime(folder.path()).await;
    let mut changed = account_input("Saved despite failure", "value");
    changed.profile.headers[0].name = "X-Fail".into();
    let error = runtime
        .execute(
            Command::SaveAccount {
                input: changed,
                engine_settings: None,
                connect: false,
            },
            Caller::Desktop,
        )
        .await
        .unwrap_err();
    assert!(matches!(error, CommandError::AccountApplyFailed(_)));
    assert!(!error.to_string().contains("fixture-private-password"));
    assert_eq!(runtime.snapshot().engine, "connected");
    assert!(!runtime.snapshot().account_apply.is_pending());
    // A late native event must not erase the account-application failure.
    fixture(folder.path()).emit(EngineEvent::Message(json!({"type":"REGISTER_OK"})));
    tokio::time::timeout(Duration::from_secs(3), async {
        while runtime.snapshot().registration != FIXTURE_REGISTERED {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(
        runtime.snapshot().account_apply,
        AccountApply::Failed {
            error: "Fixture rejected header".into()
        }
    );
    let Outcome::Status(status) = runtime
        .execute(Command::Status, Caller::Desktop)
        .await
        .unwrap()
    else {
        panic!("Expected status")
    };
    assert_eq!(status.registration.label(), "Registered");
    assert_eq!(status.registration, FIXTURE_REGISTERED);
    assert!(matches!(status.account_apply, AccountApply::Failed { .. }));
    assert_eq!(
        profile(
            runtime
                .execute(Command::AccountSettings, Caller::Desktop)
                .await
                .unwrap()
        )
        .display_name,
        "Saved despite failure"
    );

    let mut changed = account_input("Retry", "unused");
    changed.password.clear();
    changed.profile.headers.clear();
    assert_eq!(
        saved(
            runtime
                .execute(
                    Command::SaveAccount {
                        input: changed,
                        engine_settings: None,
                        connect: false
                    },
                    Caller::Desktop
                )
                .await
                .unwrap()
        )
        .1,
        AccountSaveDisposition::Now
    );
    let applied = observations(folder.path(), "applyAccount");
    assert_eq!(applied.last().unwrap()["profile"]["displayName"], "Retry");
    assert_eq!(applied.last().unwrap()["profile"]["headers"], json!([]));
    assert_eq!(runtime.snapshot().account_apply, AccountApply::Applied);
    let logs = std::fs::read_to_string(folder.path().join("logs/sip.jsonl")).unwrap();
    assert!(!logs.contains("fixture-private-password"));
    runtime.shutdown().await;
}

#[tokio::test]
async fn offline_account_save_preserves_password_and_defers_registration_until_connect() {
    let folder = tempfile::tempdir().unwrap();
    let runtime = test_runtime(folder.path().into(), |_| {}).await.unwrap();
    let result = runtime
        .execute(
            Command::SaveAccount {
                input: account_input("Offline", "value"),
                engine_settings: None,
                connect: false,
            },
            Caller::Desktop,
        )
        .await
        .unwrap();
    assert!(matches!(
        result,
        Outcome::AccountSaved {
            applied: zagsip_core::runtime::AccountSaveDisposition::Saved,
            ..
        }
    ));
    assert_eq!(runtime.snapshot().engine, "offline");
    assert!(!runtime.snapshot().account_apply.is_pending());
    assert_eq!(runtime.snapshot().account_apply, AccountApply::Saved);
    assert!(fixture(folder.path()).observations().is_empty());
    assert!(!folder.path().join("account/accounts").exists());
    assert!(zagsip_core::account::load(folder.path()).has_password);
    runtime.shutdown().await;
}

#[tokio::test]
async fn hangup_can_cancel_a_pending_dial_before_the_call_id_is_reported() {
    let folder = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    let runtime = test_runtime(folder.path().into(), |_| {}).await.unwrap();
    runtime
        .execute(
            Command::Connect(configuration(config.path())),
            Caller::Desktop,
        )
        .await
        .unwrap();
    runtime
        .execute(
            Command::Dial {
                target: "pending".into(),
                account_id: None,
            },
            Caller::Desktop,
        )
        .await
        .unwrap();
    assert!(runtime.snapshot().pending_dial);
    assert!(runtime.snapshot().calls.is_empty());
    runtime
        .execute(Command::Hangup { call_id: None }, Caller::Desktop)
        .await
        .unwrap();
    wait_for(&runtime, "ended").await;
    assert!(!runtime.snapshot().pending_dial);
    assert_eq!(runtime.snapshot().engine, "connected");
    runtime.shutdown().await;
}

/// Saves an account offline, as the desktop does with "Save & connect", and shuts down.
async fn saved_profile(folder: &Path, server: &str) -> EngineSettings {
    let runtime = test_runtime(folder.into(), |_| {}).await.unwrap();
    let mut input = account_input("Restart", "value");
    input.profile.server = server.into();
    let engine_settings = Some(EngineSettings::default());
    let result = runtime
        .execute(
            Command::SaveAccount {
                input,
                engine_settings,
                connect: false,
            },
            Caller::Desktop,
        )
        .await
        .unwrap();
    runtime.shutdown().await;
    saved(result).0
}

#[tokio::test]
async fn reopening_restores_the_saved_account_and_connects_once_by_default() {
    let folder = tempfile::tempdir().unwrap();
    saved_profile(folder.path(), "example.test").await;
    let runtime = test_runtime(folder.path().into(), |_| {}).await.unwrap();
    // Identified before registration, without re-entering credentials.
    assert_eq!(runtime.snapshot().engine, "offline");
    assert_eq!(runtime.snapshot().account, "sip:test@example.test");
    let profile = profile(
        runtime
            .execute(Command::AccountSettings, Caller::Desktop)
            .await
            .unwrap(),
    );
    assert_eq!(profile.server, "example.test");
    assert_eq!(profile.has_password, true);
    assert_eq!(
        auto_connect(
            runtime
                .execute(Command::Preferences, Caller::Desktop)
                .await
                .unwrap()
        ),
        true
    );
    runtime.startup().await.unwrap().unwrap();
    assert_eq!(runtime.snapshot().engine, "connected");
    assert_eq!(runtime.snapshot().registration, FIXTURE_REGISTERED);
    assert_eq!(observations(folder.path(), "start").len(), 1);
    assert_eq!(observations(folder.path(), "applyAccount").len(), 1);
    // Disconnect keeps the session offline; nothing reconnects behind the user.
    runtime
        .execute(Command::Disconnect, Caller::Desktop)
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(runtime.snapshot().engine, "offline");
    assert_eq!(runtime.snapshot().account, "sip:test@example.test");
    runtime.shutdown().await;
    // The preference still applies on the next launch.
    let runtime = test_runtime(folder.path().into(), |_| {}).await.unwrap();
    runtime.startup().await.unwrap().unwrap();
    assert_eq!(runtime.snapshot().engine, "connected");
    runtime.shutdown().await;
}

#[tokio::test]
async fn disabled_automatic_connection_persists_and_waits_for_the_user() {
    let folder = tempfile::tempdir().unwrap();
    let saved = saved_profile(folder.path(), "example.test").await;
    let runtime = test_runtime(folder.path().into(), |_| {}).await.unwrap();
    runtime
        .execute(Command::SetAutoConnect { enabled: false }, Caller::Desktop)
        .await
        .unwrap();
    runtime.shutdown().await;
    let runtime = test_runtime(folder.path().into(), |_| {}).await.unwrap();
    assert_eq!(
        auto_connect(
            runtime
                .execute(Command::Preferences, Caller::Desktop)
                .await
                .unwrap()
        ),
        false
    );
    assert!(runtime.startup().await.is_none());
    assert_eq!(runtime.snapshot().engine, "offline");
    assert_eq!(runtime.snapshot().account, "sip:test@example.test");
    assert_eq!(runtime.snapshot().account_apply, AccountApply::Saved);
    assert!(observations(folder.path(), "start").is_empty());
    runtime
        .execute(Command::Connect(saved), Caller::Desktop)
        .await
        .unwrap();
    assert_eq!(runtime.snapshot().registration, FIXTURE_REGISTERED);
    runtime.shutdown().await;
}

#[tokio::test]
async fn startup_without_a_saved_account_stays_offline() {
    let folder = tempfile::tempdir().unwrap();
    let runtime = Runtime::new_with_factory(folder.path().into(), |_| {}, fixture(folder.path()))
        .await
        .unwrap();
    assert!(runtime.startup().await.is_none());
    assert_eq!(runtime.snapshot().engine, "offline");
    assert_eq!(runtime.snapshot().account, "");
    runtime.shutdown().await;
}

#[tokio::test]
async fn a_damaged_saved_account_is_reported_instead_of_appearing_unconfigured() {
    let folder = tempfile::tempdir().unwrap();
    saved_profile(folder.path(), "example.test").await;
    zagsip_core::account::forget_password(folder.path());
    let runtime = test_runtime(folder.path().into(), |_| {}).await.unwrap();
    let error = runtime.startup().await.unwrap().unwrap_err();
    assert!(matches!(error, CommandError::InvalidConfiguration(_)));
    assert_eq!(runtime.snapshot().engine, "offline");
    runtime.shutdown().await;
    std::fs::write(folder.path().join("accounts.json"), "{ not json").unwrap();
    let runtime = test_runtime(folder.path().into(), |_| {}).await.unwrap();
    assert!(matches!(
        runtime.startup().await.unwrap().unwrap_err(),
        CommandError::Account(_)
    ));
    runtime.shutdown().await;
}

#[tokio::test]
async fn failed_startup_registration_reports_the_reason_and_retry_is_user_controlled() {
    let folder = tempfile::tempdir().unwrap();
    saved_profile(folder.path(), "register-fail.test").await;
    let runtime = test_runtime(folder.path().into(), |_| {}).await.unwrap();
    runtime.startup().await.unwrap().unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        while !matches!(runtime.snapshot().registration, Registration::Failed { .. }) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(runtime.snapshot().engine, "connected");
    assert_eq!(
        runtime.snapshot().registration.reason(),
        "408 Request Timeout"
    );
    assert_eq!(runtime.snapshot().account_apply, AccountApply::Applied);
    assert_eq!(
        runtime.snapshot().registration,
        Registration::Failed {
            reason: "408 Request Timeout".into()
        }
    );
    // One attempt: no further REGISTER without a user action.
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(observations(folder.path(), "register").len(), 1);
    runtime
        .execute(Command::Register, Caller::Desktop)
        .await
        .unwrap();
    assert_eq!(observations(folder.path(), "register").len(), 2);
    assert_eq!(observations(folder.path(), "start").len(), 1);
    runtime.shutdown().await;
}

#[tokio::test]
async fn runtime_selection_is_shared_with_mcp_and_falls_back_when_the_selected_call_ends() {
    let folder = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    let settings = configuration(config.path());
    fixture(folder.path())
        .multiple_calls
        .store(true, Ordering::Release);
    let runtime = test_runtime(folder.path().into(), |_| {}).await.unwrap();
    runtime
        .execute(Command::Connect(settings), Caller::Desktop)
        .await
        .unwrap();
    wait_for(&runtime, "ringing").await;
    wait_for(&runtime, "active").await;
    assert_eq!(
        runtime.snapshot().current_call_id.as_deref(),
        Some("fixture-call-2")
    );
    runtime
        .execute(
            Command::SelectCall {
                call_id: Some("fixture-call-1".into()),
            },
            Caller::Desktop,
        )
        .await
        .unwrap();
    runtime
        .execute(Command::SetMcp { enabled: true }, Caller::Desktop)
        .await
        .unwrap();
    let Outcome::Status(status) = runtime.execute(Command::Status, Caller::Mcp).await.unwrap()
    else {
        panic!("status")
    };
    assert_eq!(status.current_call_id.as_deref(), Some("fixture-call-1"));
    runtime
        .execute(Command::Hangup { call_id: None }, Caller::Mcp)
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        while runtime.snapshot().current_call_id.as_deref() != Some("fixture-call-2") {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    runtime
        .execute(Command::Answer { call_id: None }, Caller::Mcp)
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        while !runtime
            .snapshot()
            .calls
            .iter()
            .any(|c| c.id == "fixture-call-2" && c.state == "active")
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(
        observations(folder.path(), "hangup")[0]["id"],
        "fixture-call-1"
    );
    assert_eq!(
        observations(folder.path(), "answer")[0]["id"],
        "fixture-call-2"
    );
    assert!(matches!(
        runtime
            .execute(
                Command::SelectCall {
                    call_id: Some("fixture-call-1".into())
                },
                Caller::Desktop
            )
            .await,
        Err(CommandError::CallNotFound)
    ));
    runtime.shutdown().await;
}

#[tokio::test]
async fn queued_desktop_toggles_use_current_runtime_state_and_mcp_setters_remain_explicit() {
    let folder = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    let runtime = test_runtime(folder.path().into(), |_| {}).await.unwrap();
    runtime
        .execute(
            Command::Connect(configuration(config.path())),
            Caller::Desktop,
        )
        .await
        .unwrap();
    runtime
        .execute(
            Command::Dial {
                target: "204".into(),
                account_id: None,
            },
            Caller::Desktop,
        )
        .await
        .unwrap();
    wait_for(&runtime, "active").await;
    runtime
        .execute(Command::SetMcp { enabled: true }, Caller::Desktop)
        .await
        .unwrap();
    runtime
        .execute(
            Command::Mute {
                call_id: None,
                muted: true,
            },
            Caller::Mcp,
        )
        .await
        .unwrap();
    let (first, second) = tokio::join!(
        runtime.execute(Command::ToggleMute { call_id: None }, Caller::Desktop),
        runtime.execute(Command::ToggleMute { call_id: None }, Caller::Desktop)
    );
    first.unwrap();
    second.unwrap();
    assert!(runtime.snapshot().calls[0].muted);
    runtime
        .execute(
            Command::Mute {
                call_id: None,
                muted: false,
            },
            Caller::Mcp,
        )
        .await
        .unwrap();
    runtime
        .execute(
            Command::Mute {
                call_id: None,
                muted: false,
            },
            Caller::Mcp,
        )
        .await
        .unwrap();
    assert!(!runtime.snapshot().calls[0].muted);
    let (first, second) = tokio::join!(
        runtime.execute(Command::ToggleHold { call_id: None }, Caller::Desktop),
        runtime.execute(Command::ToggleHold { call_id: None }, Caller::Desktop)
    );
    first.unwrap();
    second.unwrap();
    assert_eq!(runtime.snapshot().calls[0].state, "active");
    let mutes = observations(folder.path(), "mute");
    assert_eq!(
        mutes
            .iter()
            .map(|v| v["on"].as_bool().unwrap())
            .collect::<Vec<_>>(),
        [true, false, true, false, false]
    );
    assert_eq!(
        observations(folder.path(), "hold")
            .iter()
            .map(|v| v["on"].as_bool().unwrap())
            .collect::<Vec<_>>(),
        [true, false]
    );
    runtime.shutdown().await;
}

#[tokio::test]
async fn cancel_dial_intent_clears_the_pending_reservation_on_the_closing_event() {
    let folder = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    let runtime = test_runtime(folder.path().into(), |_| {}).await.unwrap();
    runtime
        .execute(
            Command::Connect(configuration(config.path())),
            Caller::Desktop,
        )
        .await
        .unwrap();
    runtime
        .execute(
            Command::Dial {
                target: "pending".into(),
                account_id: None,
            },
            Caller::Desktop,
        )
        .await
        .unwrap();
    assert!(runtime.snapshot().pending_dial);
    runtime
        .execute(Command::CancelDial, Caller::Desktop)
        .await
        .unwrap();
    wait_for(&runtime, "ended").await;
    assert!(!runtime.snapshot().pending_dial);
    assert_eq!(runtime.snapshot().current_call_id, None);
    runtime.shutdown().await;
}

#[tokio::test]
async fn save_and_connect_completes_before_a_queued_dial_can_observe_the_account() {
    let folder = tempfile::tempdir().unwrap();
    let runtime = test_runtime(folder.path().into(), |_| {}).await.unwrap();
    let config = tempfile::tempdir().unwrap();
    let settings = configuration(config.path());
    let (save, dial) = tokio::join!(
        runtime.execute(
            Command::SaveAccount {
                input: account_input("Atomic account", "one"),
                engine_settings: Some(settings),
                connect: true
            },
            Caller::Desktop
        ),
        runtime.execute(
            Command::Dial {
                target: "204".into(),
                account_id: None,
            },
            Caller::Desktop
        )
    );
    assert_eq!(saved(save.unwrap()).1, AccountSaveDisposition::Now);
    dial.unwrap();
    wait_for(&runtime, "active").await;
    assert_eq!(runtime.snapshot().account_apply, AccountApply::Applied);
    let intents = fixture(folder.path()).observations();
    assert!(
        intents
            .iter()
            .position(|v| v["intent"] == "register")
            .unwrap()
            < intents.iter().position(|v| v["intent"] == "dial").unwrap()
    );
    runtime.shutdown().await;
}

#[tokio::test]
async fn retry_reconnects_saved_settings_offline_and_reregisters_without_restarting_when_connected()
{
    let folder = tempfile::tempdir().unwrap();
    saved_profile(folder.path(), "example.test").await;
    let runtime = test_runtime(folder.path().into(), |_| {}).await.unwrap();
    assert!(matches!(
        runtime
            .execute(Command::Retry, Caller::Desktop)
            .await
            .unwrap(),
        Outcome::Connected(_)
    ));
    assert!(matches!(
        runtime
            .execute(Command::Retry, Caller::Desktop)
            .await
            .unwrap(),
        Outcome::Registering
    ));
    assert_eq!(observations(folder.path(), "start").len(), 1);
    assert_eq!(observations(folder.path(), "register").len(), 2);
    runtime.shutdown().await;
}

#[tokio::test]
async fn runtime_log_query_matches_call_id_and_uses_the_same_bounded_query_as_exports() {
    use zagsip_core::runtime::LogQuery;
    let folder = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    let runtime = test_runtime(folder.path().into(), |_| {}).await.unwrap();
    runtime
        .execute(
            Command::Connect(configuration(config.path())),
            Caller::Desktop,
        )
        .await
        .unwrap();
    runtime
        .execute(
            Command::Dial {
                target: "204".into(),
                account_id: None,
            },
            Caller::Desktop,
        )
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        while !runtime.snapshot().logs.iter().any(|l| l.call_id.is_some()) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    runtime
        .execute(Command::SetMcp { enabled: true }, Caller::Desktop)
        .await
        .unwrap();
    let query = LogQuery {
        query: "invite".into(),
        direction: "outbound".into(),
        call_id: "FIXTURE-CALL-1".into(),
        limit: 1000,
    };
    let Outcome::Logs(logs) = runtime
        .execute(Command::Logs(query.clone()), Caller::Mcp)
        .await
        .unwrap()
    else {
        panic!("logs")
    };
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].call_id.as_deref(), Some("fixture-call-1"));
    assert_eq!(
        zagsip_core::query::logs(&runtime.snapshot(), &query)
            .iter()
            .map(|l| &l.id)
            .collect::<Vec<_>>(),
        logs.iter().map(|l| &l.id).collect::<Vec<_>>()
    );
    let Outcome::Logs(empty) = runtime
        .execute(
            Command::Logs(LogQuery {
                call_id: "missing".into(),
                ..query
            }),
            Caller::Desktop,
        )
        .await
        .unwrap()
    else {
        panic!("logs")
    };
    assert!(empty.is_empty());
    runtime.shutdown().await;
}

#[tokio::test]
async fn cancel_pending_dial_does_not_target_an_unrelated_incoming_call() {
    let folder = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    let runtime = test_runtime(folder.path().into(), |_| {}).await.unwrap();
    runtime
        .execute(
            Command::Connect(configuration(config.path())),
            Caller::Desktop,
        )
        .await
        .unwrap();
    runtime
        .execute(
            Command::Dial {
                target: "pending-with-incoming".into(),
                account_id: None,
            },
            Caller::Desktop,
        )
        .await
        .unwrap();
    wait_for(&runtime, "ringing").await;
    assert_eq!(
        runtime.snapshot().current_call_id.as_deref(),
        Some("fixture-call-2")
    );
    runtime
        .execute(Command::CancelDial, Caller::Desktop)
        .await
        .unwrap();
    wait_for(&runtime, "ended").await;
    assert!(observations(folder.path(), "hangup")[0]["id"].is_null());
    runtime.shutdown().await;
}

#[tokio::test]
async fn callbacks_from_a_disconnected_session_cannot_restore_registration_or_calls() {
    let folder = tempfile::tempdir().unwrap();
    let runtime = managed_runtime(folder.path()).await;
    runtime
        .execute(Command::Disconnect, Caller::Desktop)
        .await
        .unwrap();
    fixture(folder.path()).emit(EngineEvent::Message(json!({"type":"REGISTER_OK"})));
    fixture(folder.path()).emit(EngineEvent::Message(json!({"type":"CALL_INCOMING","id":"retired-call","direction":"incoming","peeruri":"sip:old@example.test"})));
    let snapshot = runtime.snapshot();
    assert_eq!(snapshot.registration, Registration::Offline);
    assert!(snapshot.calls.iter().all(|call| call.state == "ended"));
    runtime.shutdown().await;
}

async fn accounts(runtime: &Arc<Runtime>) -> zagsip_core::account::Accounts {
    let Outcome::Accounts(accounts) = runtime
        .execute(Command::Accounts, Caller::Desktop)
        .await
        .unwrap()
    else {
        panic!("Expected accounts")
    };
    accounts
}

async fn second_account(runtime: &Arc<Runtime>) -> String {
    let mut input = account_input("Second", "two");
    input.profile.name = "Second".into();
    input.profile.username = "second-user".into();
    let Outcome::AccountStored { id } = runtime
        .execute(Command::CreateAccount { input }, Caller::Desktop)
        .await
        .unwrap()
    else {
        panic!("Expected stored account")
    };
    id
}

#[tokio::test]
async fn creating_and_editing_an_inactive_account_never_applies_it() {
    let folder = tempfile::tempdir().unwrap();
    let runtime = managed_runtime(folder.path()).await;
    let address = runtime.snapshot().account;
    let second = second_account(&runtime).await;
    let mut input = account_input("Edited", "edited");
    input.id = Some(second.clone());
    input.profile.username = "second-user".into();
    let result = runtime
        .execute(
            Command::SaveAccount {
                input,
                engine_settings: None,
                connect: true,
            },
            Caller::Desktop,
        )
        .await
        .unwrap();
    assert_eq!(saved(result).1, AccountSaveDisposition::Saved);
    assert_eq!(observations(folder.path(), "applyAccount").len(), 1);
    assert_eq!(runtime.snapshot().account, address);
    assert_eq!(runtime.snapshot().account_apply, AccountApply::Applied);
    let listed = accounts(&runtime).await;
    assert_ne!(listed.selected.as_deref(), Some(second.as_str()));
    let Outcome::AccountStored { id: copy } = runtime
        .execute(
            Command::DuplicateAccount {
                id: second.clone(),
                copy_password: false,
            },
            Caller::Desktop,
        )
        .await
        .unwrap()
    else {
        panic!("Expected stored account")
    };
    assert_eq!(accounts(&runtime).await.accounts.len(), 3);
    assert!(!serde_json::to_string(&accounts(&runtime).await)
        .unwrap()
        .contains("fixture-private-password"));
    // Inactive accounts can be deleted during a call.
    runtime
        .execute(
            Command::Dial {
                target: "slow".into(),
                account_id: None,
            },
            Caller::Desktop,
        )
        .await
        .unwrap();
    runtime
        .execute(Command::DeleteAccount { id: copy }, Caller::Desktop)
        .await
        .unwrap();
    assert_eq!(runtime.snapshot().engine, "connected");
    runtime.shutdown().await;
}

#[tokio::test]
async fn deleting_the_active_account_waits_for_calls_and_never_activates_another() {
    let folder = tempfile::tempdir().unwrap();
    let runtime = managed_runtime(folder.path()).await;
    let second = second_account(&runtime).await;
    let active = accounts(&runtime).await.selected.unwrap();
    runtime
        .execute(
            Command::Dial {
                target: "slow".into(),
                account_id: None,
            },
            Caller::Desktop,
        )
        .await
        .unwrap();
    let busy = runtime
        .execute(
            Command::DeleteAccount { id: active.clone() },
            Caller::Desktop,
        )
        .await;
    assert_eq!(busy.unwrap_err(), CommandError::AccountInUse);
    wait_for(&runtime, "active").await;
    runtime
        .execute(Command::Hangup { call_id: None }, Caller::Desktop)
        .await
        .unwrap();
    wait_for(&runtime, "ended").await;
    let calls = runtime.snapshot().calls.len();

    let deleted = runtime
        .execute(
            Command::DeleteAccount { id: active.clone() },
            Caller::Desktop,
        )
        .await
        .unwrap();
    assert!(matches!(
        deleted,
        Outcome::AccountDeleted { disconnected: true }
    ));
    let snapshot = runtime.snapshot();
    assert_eq!(snapshot.engine, "offline");
    assert_eq!(snapshot.account, "");
    assert_eq!(snapshot.calls.len(), calls, "history is kept");
    let listed = accounts(&runtime).await;
    assert_eq!(listed.selected, None);
    assert_eq!(listed.accounts.len(), 1);
    assert_eq!(listed.accounts[0].id, second);
    runtime.shutdown().await;

    // The next launch stays offline instead of connecting the remaining account.
    let restarted = test_runtime(folder.path().into(), |_| {}).await.unwrap();
    assert!(restarted.startup().await.is_none());
    assert_eq!(restarted.snapshot().account, "");
    assert_eq!(restarted.snapshot().calls.len(), calls);
    restarted.shutdown().await;
}

#[tokio::test]
async fn saving_an_inactive_account_offline_keeps_the_engine_settings_edit() {
    let folder = tempfile::tempdir().unwrap();
    let runtime = test_runtime(folder.path().into(), |_| {}).await.unwrap();
    let second = second_account(&runtime).await;
    let mut input = account_input("Second", "two");
    input.id = Some(second);
    input.profile.username = "second-user".into();
    let engine_settings = Some(EngineSettings {
        user_agent: "Lab/2".into(),
    });
    let (settings, applied) = saved(
        runtime
            .execute(
                Command::SaveAccount {
                    input,
                    engine_settings,
                    connect: true,
                },
                Caller::Desktop,
            )
            .await
            .unwrap(),
    );
    assert_eq!(applied, AccountSaveDisposition::Saved);
    assert_eq!(settings.user_agent, "Lab/2");
    assert_eq!(runtime.snapshot().engine, "offline");
    let Outcome::Settings(stored) = runtime
        .execute(Command::Settings, Caller::Desktop)
        .await
        .unwrap()
    else {
        panic!("Expected settings")
    };
    assert_eq!(stored.user_agent, "Lab/2");
    runtime.shutdown().await;
}

async fn switch(
    runtime: &Arc<Runtime>,
    id: &str,
    after_calls: bool,
    connect: bool,
) -> Result<SwitchDisposition, CommandError> {
    runtime
        .execute(
            Command::SwitchAccount {
                account_id: id.into(),
                mode: if after_calls {
                    SwitchMode::AfterCallsEnd
                } else {
                    SwitchMode::IfIdle
                },
                connect,
            },
            Caller::Desktop,
        )
        .await
        .map(|outcome| match outcome {
            Outcome::AccountSwitch(disposition) => disposition,
            _ => panic!("Expected account switch"),
        })
}

#[tokio::test]
async fn switching_while_idle_applies_the_account_without_restarting_the_engine() {
    let folder = tempfile::tempdir().unwrap();
    let runtime = managed_runtime(folder.path()).await;
    let second = second_account(&runtime).await;
    assert_eq!(
        switch(&runtime, &second, false, false).await.unwrap(),
        SwitchDisposition::Applied
    );
    let snapshot = runtime.snapshot();
    assert_eq!(snapshot.selected_account.as_ref().unwrap().id, second);
    assert_eq!(snapshot.applied_account.as_ref().unwrap().label, "Second");
    assert_eq!(snapshot.account, "sip:second-user@example.test");
    assert_eq!(snapshot.registration, FIXTURE_REGISTERED);
    assert_eq!(observations(folder.path(), "start").len(), 1);
    let applied = observations(folder.path(), "applyAccount");
    assert_eq!(
        applied.last().unwrap()["profile"]["username"],
        "second-user"
    );
    assert_eq!(observations(folder.path(), "register").len(), 2);
    // Asking again for the applied account changes nothing.
    assert_eq!(
        switch(&runtime, &second, false, false).await.unwrap(),
        SwitchDisposition::Unchanged
    );
    assert_eq!(
        observations(folder.path(), "applyAccount").len(),
        applied.len()
    );
    runtime.shutdown().await;
}

#[tokio::test]
async fn switching_offline_selects_without_connecting_and_the_choice_survives_restart() {
    let folder = tempfile::tempdir().unwrap();
    let runtime = test_runtime(folder.path().into(), |_| {}).await.unwrap();
    let second = second_account(&runtime).await;
    assert_eq!(
        switch(&runtime, &second, false, false).await.unwrap(),
        SwitchDisposition::Selected
    );
    let snapshot = runtime.snapshot();
    assert_eq!(snapshot.engine, "offline");
    assert_eq!(snapshot.selected_account.as_ref().unwrap().label, "Second");
    assert_eq!(snapshot.account, "sip:second-user@example.test");
    assert!(observations(folder.path(), "start").is_empty());
    runtime.shutdown().await;

    // The next launch connects the selected account, as automatic connection did before.
    let restarted = test_runtime(folder.path().into(), |_| {}).await.unwrap();
    assert_eq!(restarted.snapshot().selected_account.unwrap().id, second);
    restarted.startup().await.unwrap().unwrap();
    assert_eq!(
        observations(folder.path(), "applyAccount").last().unwrap()["profile"]["username"],
        "second-user"
    );
    assert_eq!(restarted.snapshot().applied_account.unwrap().id, second);
    restarted.shutdown().await;
}

#[tokio::test]
async fn switch_and_connect_starts_the_engine_with_the_chosen_account() {
    let folder = tempfile::tempdir().unwrap();
    let runtime = test_runtime(folder.path().into(), |_| {}).await.unwrap();
    let second = second_account(&runtime).await;
    assert_eq!(
        switch(&runtime, &second, false, true).await.unwrap(),
        SwitchDisposition::Connected
    );
    assert_eq!(runtime.snapshot().engine, "connected");
    assert_eq!(runtime.snapshot().applied_account.unwrap().id, second);
    let applied = observations(folder.path(), "applyAccount");
    assert_eq!(applied.len(), 1);
    assert_eq!(applied[0]["profile"]["username"], "second-user");
    runtime.shutdown().await;
}

async fn third_account(runtime: &Arc<Runtime>) -> String {
    let mut input = account_input("Third", "three");
    input.profile.name = "Third".into();
    input.profile.username = "third-user".into();
    let Outcome::AccountStored { id } = runtime
        .execute(Command::CreateAccount { input }, Caller::Desktop)
        .await
        .unwrap()
    else {
        panic!("Expected stored account")
    };
    id
}

async fn wait_until(runtime: &Runtime, done: impl Fn(&zagsip_core::model::Snapshot) -> bool) {
    tokio::time::timeout(Duration::from_secs(3), async {
        while !done(&runtime.snapshot()) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_switch_during_a_call_is_refused_or_queued_and_runs_after_the_last_call() {
    let folder = tempfile::tempdir().unwrap();
    let runtime = managed_runtime(folder.path()).await;
    let first = accounts(&runtime).await.selected.unwrap();
    let second = second_account(&runtime).await;
    let third = third_account(&runtime).await;
    runtime
        .execute(
            Command::Dial {
                target: "slow".into(),
                account_id: None,
            },
            Caller::Desktop,
        )
        .await
        .unwrap();
    assert_eq!(
        switch(&runtime, &second, false, false).await.unwrap_err(),
        CommandError::SwitchDuringCall
    );
    assert_eq!(
        switch(&runtime, &second, true, false).await.unwrap(),
        SwitchDisposition::Queued
    );
    // The same request again is idempotent; a newer target replaces the queued one.
    assert_eq!(
        switch(&runtime, &second, true, false).await.unwrap(),
        SwitchDisposition::Queued
    );
    assert_eq!(
        switch(&runtime, &third, true, false).await.unwrap(),
        SwitchDisposition::Queued
    );
    let snapshot = runtime.snapshot();
    assert_eq!(snapshot.queued_account.as_ref().unwrap().label, "Third");
    assert_eq!(snapshot.selected_account.as_ref().unwrap().id, first);
    assert_eq!(snapshot.applied_account.as_ref().unwrap().id, first);
    assert_eq!(observations(folder.path(), "applyAccount").len(), 1);

    wait_for(&runtime, "active").await;
    runtime
        .execute(Command::Hangup { call_id: None }, Caller::Desktop)
        .await
        .unwrap();
    wait_until(&runtime, |s| {
        s.applied_account.as_ref().is_some_and(|a| a.id == third)
    })
    .await;
    let snapshot = runtime.snapshot();
    assert_eq!(snapshot.queued_account, None);
    assert_eq!(snapshot.selected_account.unwrap().id, third);
    let applied = observations(folder.path(), "applyAccount");
    assert_eq!(applied.len(), 2, "the replaced target is never applied");
    assert_eq!(applied[1]["profile"]["username"], "third-user");
    assert_eq!(observations(folder.path(), "start").len(), 1);
    runtime.shutdown().await;
}

#[tokio::test]
async fn a_queued_switch_can_be_canceled_and_disconnect_withdraws_it() {
    let folder = tempfile::tempdir().unwrap();
    let runtime = managed_runtime(folder.path()).await;
    let first = accounts(&runtime).await.selected.unwrap();
    let second = second_account(&runtime).await;
    runtime
        .execute(
            Command::Dial {
                target: "slow".into(),
                account_id: None,
            },
            Caller::Desktop,
        )
        .await
        .unwrap();
    assert_eq!(
        switch(&runtime, &second, true, false).await.unwrap(),
        SwitchDisposition::Queued
    );
    let canceled = runtime
        .execute(Command::CancelAccountSwitch, Caller::Desktop)
        .await
        .unwrap();
    assert!(matches!(
        canceled,
        Outcome::AccountSwitch(SwitchDisposition::Canceled)
    ));
    wait_for(&runtime, "active").await;
    runtime
        .execute(Command::Hangup { call_id: None }, Caller::Desktop)
        .await
        .unwrap();
    wait_for(&runtime, "ended").await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(runtime.snapshot().applied_account.unwrap().id, first);
    assert_eq!(observations(folder.path(), "applyAccount").len(), 1);

    runtime
        .execute(
            Command::Dial {
                target: "slow".into(),
                account_id: None,
            },
            Caller::Desktop,
        )
        .await
        .unwrap();
    assert_eq!(
        switch(&runtime, &second, true, false).await.unwrap(),
        SwitchDisposition::Queued
    );
    runtime
        .execute(Command::Disconnect, Caller::Desktop)
        .await
        .unwrap();
    let snapshot = runtime.snapshot();
    assert_eq!(snapshot.engine, "offline");
    assert_eq!(snapshot.queued_account, None);
    assert_eq!(snapshot.selected_account.unwrap().id, first);
    assert_eq!(observations(folder.path(), "applyAccount").len(), 1);
    runtime.shutdown().await;
}

#[tokio::test]
async fn a_dial_racing_a_queued_switch_never_uses_the_old_account() {
    let folder = tempfile::tempdir().unwrap();
    let runtime = managed_runtime(folder.path()).await;
    let second = second_account(&runtime).await;
    runtime
        .execute(
            Command::Dial {
                target: "slow".into(),
                account_id: None,
            },
            Caller::Desktop,
        )
        .await
        .unwrap();
    assert_eq!(
        switch(&runtime, &second, true, false).await.unwrap(),
        SwitchDisposition::Queued
    );
    wait_for(&runtime, "active").await;
    runtime
        .execute(Command::Hangup { call_id: None }, Caller::Desktop)
        .await
        .unwrap();
    // The last call ended; the queued switch and this dial compete for the operation lock.
    let dial = runtime
        .execute(
            Command::Dial {
                target: "pending".into(),
                account_id: None,
            },
            Caller::Desktop,
        )
        .await;
    match dial {
        Err(CommandError::SwitchQueued(label)) => assert_eq!(label, "Second"),
        Ok(_) => assert_eq!(runtime.snapshot().applied_account.unwrap().id, second),
        other => panic!("Unexpected dial result: {other:?}"),
    }
    runtime.shutdown().await;
}

#[tokio::test]
async fn a_failed_switch_never_shows_the_target_registered_or_leaves_an_identity_to_dial() {
    let folder = tempfile::tempdir().unwrap();
    let runtime = managed_runtime(folder.path()).await;
    let mut input = account_input("Broken", "x");
    input.profile.name = "Broken".into();
    input.profile.headers.push(Header {
        name: "X-Fail".into(),
        value: "1".into(),
    });
    let Outcome::AccountStored { id: broken } = runtime
        .execute(Command::CreateAccount { input }, Caller::Desktop)
        .await
        .unwrap()
    else {
        panic!("Expected stored account")
    };
    let error = switch(&runtime, &broken, false, false).await.unwrap_err();
    assert!(matches!(error, CommandError::SwitchFailed(_)), "{error:?}");
    // The fixture reports a late REGISTER_OK after rejecting the account.
    tokio::time::sleep(Duration::from_millis(80)).await;
    let snapshot = runtime.snapshot();
    assert_ne!(snapshot.registration, FIXTURE_REGISTERED);
    assert_eq!(snapshot.applied_account, None);
    assert_eq!(snapshot.selected_account.unwrap().id, broken);
    assert!(matches!(
        snapshot.account_apply,
        AccountApply::Failed { .. }
    ));
    let dial = runtime
        .execute(
            Command::Dial {
                target: "sip:204@example.test".into(),
                account_id: None,
            },
            Caller::Desktop,
        )
        .await;
    assert_eq!(dial.unwrap_err(), CommandError::AccountNotApplied);
    runtime.shutdown().await;
}

#[tokio::test]
async fn events_from_the_retired_account_do_not_change_the_new_account_state() {
    let folder = tempfile::tempdir().unwrap();
    let runtime = managed_runtime(folder.path()).await;
    let second = second_account(&runtime).await;
    fixture(folder.path())
        .retired_event
        .store(true, Ordering::Release);
    switch(&runtime, &second, false, false).await.unwrap();
    assert_eq!(runtime.snapshot().registration, FIXTURE_REGISTERED);
    let ignored = runtime
        .snapshot()
        .logs
        .into_iter()
        .find(|log| log.summary.contains("Retired account"))
        .unwrap();
    assert!(ignored.summary.starts_with("Ignored after account switch"));
    assert_ne!(ignored.account.unwrap().id, second);
    runtime.shutdown().await;
}

#[tokio::test]
async fn calls_keep_the_account_and_label_they_were_made_with() {
    let folder = tempfile::tempdir().unwrap();
    let runtime = managed_runtime(folder.path()).await;
    let first = accounts(&runtime).await.selected.unwrap();
    let first_label = runtime.snapshot().selected_account.unwrap().label;
    let second = second_account(&runtime).await;
    runtime
        .execute(
            Command::Dial {
                target: "slow".into(),
                account_id: None,
            },
            Caller::Desktop,
        )
        .await
        .unwrap();
    wait_for(&runtime, "active").await;
    runtime
        .execute(Command::Hangup { call_id: None }, Caller::Desktop)
        .await
        .unwrap();
    wait_for(&runtime, "ended").await;
    switch(&runtime, &second, false, false).await.unwrap();
    // Renaming and deleting the first account leaves the record as it was.
    let mut rename = account_input("Renamed", "one");
    rename.id = Some(first.clone());
    rename.profile.name = "Renamed".into();
    runtime
        .execute(
            Command::SaveAccount {
                input: rename,
                engine_settings: None,
                connect: false,
            },
            Caller::Desktop,
        )
        .await
        .unwrap();
    runtime
        .execute(
            Command::DeleteAccount { id: first.clone() },
            Caller::Desktop,
        )
        .await
        .unwrap();
    let call = runtime.snapshot().calls[0].clone();
    let account = call.account.unwrap();
    assert_eq!(
        (account.id.as_str(), account.label.as_str()),
        (first.as_str(), first_label.as_str())
    );
    let wire = runtime
        .snapshot()
        .logs
        .into_iter()
        .find(|log| log.direction == "outbound")
        .unwrap();
    assert_eq!(wire.account.unwrap().id, first);
    runtime.shutdown().await;

    let restarted = test_runtime(folder.path().into(), |_| {}).await.unwrap();
    assert_eq!(
        restarted.snapshot().calls[0]
            .account
            .as_ref()
            .unwrap()
            .label,
        first_label
    );
    restarted.shutdown().await;
}

#[tokio::test]
async fn concurrent_switch_and_dial_are_serialized() {
    for _ in 0..10 {
        let folder = tempfile::tempdir().unwrap();
        let runtime = managed_runtime(folder.path()).await;
        let first = accounts(&runtime).await.selected.unwrap();
        let second = second_account(&runtime).await;
        let (switched, dialed) = tokio::join!(
            switch(&runtime, &second, false, false),
            runtime.execute(
                Command::Dial {
                    target: "pending".into(),
                    account_id: None,
                },
                Caller::Desktop
            ),
        );
        dialed.unwrap();
        // Whichever ran first, the other saw a consistent state.
        match switched {
            Ok(SwitchDisposition::Applied) => {
                assert_eq!(runtime.snapshot().applied_account.unwrap().id, second);
                let intents: Vec<_> = fixture(folder.path())
                    .observations()
                    .into_iter()
                    .map(|o| o["intent"].as_str().unwrap().to_owned())
                    .collect();
                let applied = intents.iter().rposition(|i| i == "applyAccount").unwrap();
                assert!(intents.iter().rposition(|i| i == "dial").unwrap() > applied);
            }
            Err(CommandError::SwitchDuringCall) => {
                assert_eq!(runtime.snapshot().applied_account.unwrap().id, first);
            }
            other => panic!("Unexpected switch result: {other:?}"),
        }
        runtime.shutdown().await;
    }
}

#[tokio::test]
async fn a_switch_rejected_before_reaching_the_engine_keeps_the_current_account_working() {
    let folder = tempfile::tempdir().unwrap();
    let runtime = managed_runtime(folder.path()).await;
    let first = accounts(&runtime).await.selected.unwrap();
    let second = second_account(&runtime).await;
    let Outcome::AccountStored { id: copy } = runtime
        .execute(
            Command::DuplicateAccount {
                id: second,
                copy_password: false,
            },
            Caller::Desktop,
        )
        .await
        .unwrap()
    else {
        panic!("Expected stored account")
    };
    let error = switch(&runtime, &copy, false, false).await.unwrap_err();
    assert!(error.to_string().contains("password"), "{error}");
    let snapshot = runtime.snapshot();
    assert_eq!(snapshot.applied_account.as_ref().unwrap().id, first);
    assert_eq!(snapshot.selected_account.as_ref().unwrap().id, first);
    assert_eq!(snapshot.registration, FIXTURE_REGISTERED);
    assert_eq!(
        accounts(&runtime).await.selected.as_deref(),
        Some(first.as_str())
    );
    assert_eq!(observations(folder.path(), "applyAccount").len(), 1);
    // The current account still takes calls.
    runtime
        .execute(
            Command::Dial {
                target: "slow".into(),
                account_id: None,
            },
            Caller::Desktop,
        )
        .await
        .unwrap();
    wait_for(&runtime, "active").await;
    runtime.shutdown().await;
}

#[tokio::test]
async fn reapplying_the_same_account_is_not_shown_as_a_switch() {
    let folder = tempfile::tempdir().unwrap();
    let runtime = managed_runtime(folder.path()).await;
    let first = accounts(&runtime).await.selected.unwrap();
    let mut edit = account_input("Edited", "x");
    edit.profile.headers.push(Header {
        name: "X-Fail".into(),
        value: "1".into(),
    });
    let failed = runtime
        .execute(
            Command::SaveAccount {
                input: edit,
                engine_settings: None,
                connect: false,
            },
            Caller::Desktop,
        )
        .await;
    assert!(matches!(failed, Err(CommandError::AccountApplyFailed(_))));
    assert_eq!(runtime.snapshot().applied_account.unwrap().id, first);
    runtime.shutdown().await;
}

async fn enable_mcp(runtime: &Arc<Runtime>) {
    runtime
        .execute(Command::SetMcp { enabled: true }, Caller::Desktop)
        .await
        .unwrap();
}

async fn list_for_mcp(
    runtime: &Arc<Runtime>,
) -> Result<Vec<zagsip_core::runtime::AccountSummary>, CommandError> {
    runtime
        .execute(Command::ListAccounts, Caller::Mcp)
        .await
        .map(|outcome| match outcome {
            Outcome::AccountSummaries(accounts) => accounts,
            _ => panic!("Expected account summaries"),
        })
}

#[tokio::test]
async fn assistants_discover_saved_accounts_by_id_only_while_ai_access_is_enabled() {
    let folder = tempfile::tempdir().unwrap();
    let runtime = managed_runtime(folder.path()).await;
    let first = accounts(&runtime).await.selected.unwrap();
    let second = second_account(&runtime).await;
    assert_eq!(
        list_for_mcp(&runtime).await.unwrap_err(),
        CommandError::AccessDisabled
    );
    enable_mcp(&runtime).await;
    let listed = list_for_mcp(&runtime).await.unwrap();
    assert_eq!(listed.len(), 2);
    let active = listed.iter().find(|a| a.id == first).unwrap();
    assert!(active.selected && active.active && !active.pending);
    assert!(active.has_credential);
    assert_eq!(active.identity, "sip:test@example.test");
    let other = listed.iter().find(|a| a.id == second).unwrap();
    assert_eq!(other.label, "Second");
    assert_eq!(other.identity, "sip:second-user@example.test");
    assert!(!other.selected && !other.active && !other.pending);
    // Neither passwords nor custom header values (which may carry tokens) leave the desktop.
    let wire = format!("{listed:?}");
    assert!(!wire.contains("fixture-private-password"), "{wire}");
    assert!(!wire.contains("two") && !wire.contains("X-Test"), "{wire}");
    runtime.shutdown().await;
}

async fn switch_for_mcp(
    runtime: &Arc<Runtime>,
    id: &str,
    mode: SwitchMode,
) -> Result<SwitchDisposition, CommandError> {
    runtime
        .execute(
            Command::SwitchAccount {
                account_id: id.into(),
                mode,
                connect: false,
            },
            Caller::Mcp,
        )
        .await
        .map(|outcome| match outcome {
            Outcome::AccountSwitch(disposition) => disposition,
            _ => panic!("Expected account switch"),
        })
}

#[tokio::test]
async fn assistants_switch_by_id_immediately_or_after_calls_and_requests_are_audited() {
    let folder = tempfile::tempdir().unwrap();
    let runtime = managed_runtime(folder.path()).await;
    let second = second_account(&runtime).await;
    assert_eq!(
        switch_for_mcp(&runtime, &second, SwitchMode::IfIdle)
            .await
            .unwrap_err(),
        CommandError::AccessDisabled
    );
    enable_mcp(&runtime).await;
    let unknown = switch_for_mcp(&runtime, "deleted-or-mistyped", SwitchMode::IfIdle)
        .await
        .unwrap_err();
    assert_eq!(unknown, CommandError::UnknownAccount);
    assert!(
        unknown.to_string().contains("list the saved accounts"),
        "{unknown}"
    );
    assert!(runtime
        .snapshot()
        .logs
        .iter()
        .any(|l| l.summary == "MCP requested switch to unknown account"));

    runtime
        .execute(
            Command::Dial {
                target: "slow".into(),
                account_id: None,
            },
            Caller::Desktop,
        )
        .await
        .unwrap();
    assert_eq!(
        switch_for_mcp(&runtime, &second, SwitchMode::IfIdle)
            .await
            .unwrap_err(),
        CommandError::SwitchDuringCall
    );
    assert_eq!(
        switch_for_mcp(&runtime, &second, SwitchMode::AfterCallsEnd)
            .await
            .unwrap(),
        SwitchDisposition::Queued
    );
    // Repeating the request for the queued target is idempotent in either mode.
    assert_eq!(
        switch_for_mcp(&runtime, &second, SwitchMode::IfIdle)
            .await
            .unwrap(),
        SwitchDisposition::Queued
    );
    let listed = list_for_mcp(&runtime).await.unwrap();
    assert!(listed.iter().find(|a| a.id == second).unwrap().pending);
    assert!(runtime
        .snapshot()
        .logs
        .iter()
        .any(|l| l.summary == "MCP requested switch to \u{201c}Second\u{201d}"));

    wait_for(&runtime, "active").await;
    runtime
        .execute(Command::Hangup { call_id: None }, Caller::Desktop)
        .await
        .unwrap();
    wait_until(&runtime, |s| {
        s.applied_account.as_ref().is_some_and(|a| a.id == second)
    })
    .await;
    assert_eq!(
        switch_for_mcp(&runtime, &second, SwitchMode::IfIdle)
            .await
            .unwrap(),
        SwitchDisposition::Unchanged
    );
    runtime.shutdown().await;
}

#[tokio::test]
async fn dialing_with_an_account_id_never_uses_another_line() {
    let folder = tempfile::tempdir().unwrap();
    let runtime = managed_runtime(folder.path()).await;
    let first = accounts(&runtime).await.selected.unwrap();
    let second = second_account(&runtime).await;
    enable_mcp(&runtime).await;
    for requested in [second.as_str(), "deleted-or-mistyped"] {
        let error = runtime
            .execute(
                Command::Dial {
                    target: "204".into(),
                    account_id: Some(requested.into()),
                },
                Caller::Mcp,
            )
            .await
            .unwrap_err();
        assert!(
            matches!(error, CommandError::ActiveAccountMismatch(_)),
            "{error:?}"
        );
        assert!(error.to_string().contains("switch"), "{error}");
    }
    assert!(observations(folder.path(), "dial").is_empty());
    assert!(!runtime.snapshot().pending_dial);
    runtime
        .execute(
            Command::Dial {
                target: "204".into(),
                account_id: Some(first.clone()),
            },
            Caller::Mcp,
        )
        .await
        .unwrap();
    wait_for(&runtime, "active").await;
    assert_eq!(
        runtime.snapshot().calls[0].account.as_ref().unwrap().id,
        first
    );
    runtime.shutdown().await;
}

#[tokio::test]
async fn concurrent_desktop_and_assistant_switches_settle_on_one_registered_account() {
    for _ in 0..10 {
        let folder = tempfile::tempdir().unwrap();
        let runtime = managed_runtime(folder.path()).await;
        let second = second_account(&runtime).await;
        let third = third_account(&runtime).await;
        enable_mcp(&runtime).await;
        let (desktop, assistant) = tokio::join!(
            switch(&runtime, &second, false, false),
            switch_for_mcp(&runtime, &third, SwitchMode::IfIdle),
        );
        assert_eq!(desktop.unwrap(), SwitchDisposition::Applied);
        assert_eq!(assistant.unwrap(), SwitchDisposition::Applied);
        let snapshot = runtime.snapshot();
        let applied = snapshot.applied_account.unwrap().id;
        assert!(applied == second || applied == third);
        assert_eq!(snapshot.selected_account.unwrap().id, applied);
        assert_eq!(snapshot.registration, FIXTURE_REGISTERED);
        let last = observations(folder.path(), "applyAccount");
        let expected = if applied == second {
            "second-user"
        } else {
            "third-user"
        };
        assert_eq!(last.last().unwrap()["profile"]["username"], expected);
        runtime.shutdown().await;
    }
}

#[tokio::test]
async fn assistants_see_unavailable_credentials_and_cannot_switch_to_them() {
    let folder = tempfile::tempdir().unwrap();
    let runtime = managed_runtime(folder.path()).await;
    let first = accounts(&runtime).await.selected.unwrap();
    let second = second_account(&runtime).await;
    let Outcome::AccountStored { id: copy } = runtime
        .execute(
            Command::DuplicateAccount {
                id: second,
                copy_password: false,
            },
            Caller::Desktop,
        )
        .await
        .unwrap()
    else {
        panic!("Expected stored account")
    };
    enable_mcp(&runtime).await;
    let listed = list_for_mcp(&runtime).await.unwrap();
    assert!(!listed.iter().find(|a| a.id == copy).unwrap().has_credential);
    let error = switch_for_mcp(&runtime, &copy, SwitchMode::IfIdle)
        .await
        .unwrap_err();
    assert!(matches!(error, CommandError::SwitchFailed(_)), "{error:?}");
    assert!(error.to_string().contains("password"), "{error}");
    assert_eq!(runtime.snapshot().applied_account.unwrap().id, first);
    runtime.shutdown().await;
}

#[tokio::test]
async fn choosing_the_selected_account_offline_changes_nothing_unless_connecting() {
    let folder = tempfile::tempdir().unwrap();
    let runtime = test_runtime(folder.path().into(), |_| {}).await.unwrap();
    let first = accounts(&runtime).await.selected.unwrap();
    assert_eq!(
        switch(&runtime, &first, false, false).await.unwrap(),
        SwitchDisposition::Unchanged
    );
    assert_eq!(runtime.snapshot().engine, "offline");
    assert_eq!(
        switch(&runtime, &first, false, true).await.unwrap(),
        SwitchDisposition::Connected
    );
    assert_eq!(runtime.snapshot().applied_account.unwrap().id, first);
    runtime.shutdown().await;
}

#[tokio::test]
async fn passwordless_account_respects_registration_policy_on_startup_retry_and_switch() {
    let folder = tempfile::tempdir().unwrap();
    let mut input = account_input("Direct", "one");
    input.profile.register_account = false;
    input.password.clear();
    let direct = zagsip_core::account::create(folder.path(), input).unwrap();
    let runtime = test_runtime(folder.path().into(), |_| {}).await.unwrap();
    runtime.startup().await.unwrap().unwrap();
    for cmd in [Command::Register, Command::Retry] {
        assert!(matches!(
            runtime.execute(cmd, Caller::Desktop).await.unwrap(),
            Outcome::RegistrationDisabled
        ));
    }
    let mut enabled = account_input("Desk", "two");
    enabled.profile.registration_expiry_seconds = 1234;
    let desk = zagsip_core::account::create(folder.path(), enabled).unwrap();
    for id in [desk, direct] {
        runtime
            .execute(
                Command::SwitchAccount {
                    account_id: id,
                    mode: SwitchMode::IfIdle,
                    connect: false,
                },
                Caller::Desktop,
            )
            .await
            .unwrap();
        runtime
            .execute(Command::Register, Caller::Desktop)
            .await
            .unwrap();
    }
    let registers: Vec<_> = fixture(folder.path())
        .observations()
        .into_iter()
        .filter(|o| o["intent"] == "register")
        .collect();
    assert_eq!(registers.len(), 2);
    assert!(registers.iter().all(|o| o["expirySeconds"] == 1234));
    let state = runtime.snapshot();
    assert_eq!(state.registration, Registration::Disabled);
    assert_eq!(state.registration.label(), "Registration disabled");
    assert_eq!(
        serde_json::to_value(state).unwrap()["registrationState"]["state"],
        "disabled"
    );
    runtime
        .execute(Command::Disconnect, Caller::Desktop)
        .await
        .unwrap();
    assert_eq!(runtime.snapshot().registration, Registration::Offline);
    runtime.shutdown().await;
}

#[tokio::test]
async fn registered_event_updates_effective_expiry_in_runtime_and_mcp_status() {
    let folder = tempfile::tempdir().unwrap();
    let runtime = managed_runtime(folder.path()).await;
    enable_mcp(&runtime).await;
    let mut bridge =
        zagsip_core::bridge::Bridge::start(Arc::downgrade(&runtime), folder.path().into())
            .await
            .unwrap();
    let discovery: Value =
        serde_json::from_slice(&std::fs::read(bridge.discovery_path()).unwrap()).unwrap();
    let bearer = format!("Bearer {}", discovery["token"].as_str().unwrap());
    for (event, expiry, state) in [
        (
            json!({"type":"REGISTER_OK","effectiveExpirySeconds":480}),
            Some(480),
            json!({"state":"registered","effectiveExpirySeconds":480}),
        ),
        (
            json!({"type":"REGISTER_OK"}),
            None,
            json!({"state":"registered"}),
        ),
    ] {
        fixture(folder.path()).emit(EngineEvent::Message(event));
        wait_until(&runtime, |s| {
            s.registration
                == Registration::Registered {
                    effective_expiry_seconds: expiry,
                    sip_outbound: None,
                }
        })
        .await;
        let response =
            bridge_http::http(&discovery, Some(&bearer), false, r#"{"method":"status"}"#).await;
        let status: Value =
            serde_json::from_str(response.split_once("\r\n\r\n").unwrap().1).unwrap();
        assert_eq!(status["result"]["registrationState"], state);
        assert_eq!(status["result"]["registration"], "Registered");
    }
    bridge.shutdown().await;
    runtime.shutdown().await;
}

#[tokio::test]
async fn sip_outbound_reaches_the_engine_per_account_and_its_flow_is_reported() {
    let folder = tempfile::tempdir().unwrap();
    let runtime = managed_runtime(folder.path()).await;
    enable_mcp(&runtime).await;
    let first = accounts(&runtime).await.selected.unwrap();
    wait_until(&runtime, |s| s.registration == FIXTURE_REGISTERED).await;
    let applied = observations(folder.path(), "applyAccount");
    assert_eq!(applied.last().unwrap()["sipInstance"], "");

    let mut input = account_input("Outbound", "two");
    input.profile.sip_outbound = true;
    let outbound = zagsip_core::account::create(folder.path(), input).unwrap();
    switch_on_desktop(&runtime, &outbound).await.unwrap();
    let flow = json!({"negotiated":true,"transport":"udp","keepAlive":"stun","intervalSeconds":29,"flowTimer":false});
    wait_until(&runtime, |s| {
        s.is_applied(&outbound)
            && matches!(&s.registration, Registration::Registered { sip_outbound: Some(f), .. }
                if serde_json::to_value(f).unwrap() == flow)
    })
    .await;
    let applied = observations(folder.path(), "applyAccount");
    let instance = applied.last().unwrap()["sipInstance"].as_str().unwrap().to_owned();
    assert_eq!(
        instance,
        zagsip_core::account::sip_instance(folder.path(), &outbound).unwrap()
    );
    let status = runtime
        .execute(Command::Status, Caller::Mcp)
        .await
        .unwrap();
    let Outcome::Status(status) = status else {
        panic!("{status:?}")
    };
    assert_eq!(
        serde_json::to_value(&status).unwrap()["registrationState"]["sipOutbound"],
        flow
    );

    // Switching back retires the flow; the other account sends no instance.
    switch_on_desktop(&runtime, &first).await.unwrap();
    wait_until(&runtime, |s| {
        s.is_applied(&first) && s.registration == FIXTURE_REGISTERED
    })
    .await;
    assert_eq!(
        observations(folder.path(), "applyAccount").last().unwrap()["sipInstance"],
        ""
    );
    runtime.shutdown().await;
}

#[tokio::test]
async fn queued_switch_to_direct_account_skips_registration_after_hangup() {
    let folder = tempfile::tempdir().unwrap();
    let runtime = managed_runtime(folder.path()).await;
    let mut input = account_input("Direct", "two");
    input.profile.register_account = false;
    input.password.clear();
    let direct = zagsip_core::account::create(folder.path(), input).unwrap();
    let before = observations(folder.path(), "register").len();
    runtime
        .execute(
            Command::Dial {
                target: "slow".into(),
                account_id: None,
            },
            Caller::Desktop,
        )
        .await
        .unwrap();
    wait_for(&runtime, "active").await;
    assert_eq!(
        switch(&runtime, &direct, true, false).await.unwrap(),
        SwitchDisposition::Queued
    );
    runtime
        .execute(Command::Hangup { call_id: None }, Caller::Desktop)
        .await
        .unwrap();
    wait_until(&runtime, |s| {
        s.is_applied(&direct) && s.registration == Registration::Disabled
    })
    .await;
    assert_eq!(observations(folder.path(), "register").len(), before);
    runtime.shutdown().await;
}

async fn switch_on_desktop(runtime: &Arc<Runtime>, id: &str) -> Result<Outcome, CommandError> {
    runtime
        .execute(
            Command::SwitchAccount {
                account_id: id.into(),
                mode: SwitchMode::IfIdle,
                connect: false,
            },
            Caller::Desktop,
        )
        .await
}

fn last_media_nat(folder: &Path) -> Value {
    fixture(folder)
        .observations()
        .into_iter()
        .rev()
        .find(|o| o["intent"] == "applyAccount")
        .unwrap()["mediaNat"]
        .clone()
}

#[tokio::test]
async fn switching_applies_only_the_selected_accounts_media_traversal_and_credential() {
    let folder = tempfile::tempdir().unwrap();
    let runtime = managed_runtime(folder.path()).await;
    let first = accounts(&runtime).await.selected.unwrap();
    assert_eq!(last_media_nat(folder.path())["module"], "");
    assert_eq!(fixture(folder.path()).traversal_password(), "");

    let mut relay = account_input("Relay", "relay");
    relay.profile.name = "Relay".into();
    relay.profile.media_traversal = "turn".into();
    relay.profile.traversal_server = "turn.example.test:3478".into();
    relay.profile.traversal_transport = "tcp".into();
    relay.profile.traversal_username = "relay-user".into();
    relay.traversal_password = "turn-private-secret".into();
    let Outcome::AccountStored { id: relay } = runtime
        .execute(Command::CreateAccount { input: relay }, Caller::Desktop)
        .await
        .unwrap()
    else {
        panic!("Expected stored account")
    };
    let mut ice = account_input("Ice", "ice");
    ice.profile.name = "Ice".into();
    ice.profile.media_traversal = "ice".into();
    ice.profile.traversal_server = "stun.example.test".into();
    let Outcome::AccountStored { id: ice } = runtime
        .execute(Command::CreateAccount { input: ice }, Caller::Desktop)
        .await
        .unwrap()
    else {
        panic!("Expected stored account")
    };

    switch_on_desktop(&runtime, &relay).await.unwrap();
    assert_eq!(
        last_media_nat(folder.path()),
        json!({"module":"turn","server":"turn:turn.example.test:3478?transport=tcp",
            "username":"relay-user","credentials":true,"hasPassword":true})
    );
    assert_eq!(
        fixture(folder.path()).traversal_password(),
        "turn-private-secret"
    );

    runtime
        .execute(
            Command::Dial {
                target: "slow".into(),
                account_id: Some(relay.clone()),
            },
            Caller::Desktop,
        )
        .await
        .unwrap();
    assert_eq!(
        switch(&runtime, &ice, true, false).await.unwrap(),
        SwitchDisposition::Queued
    );
    wait_for(&runtime, "active").await;
    assert!(runtime.snapshot().is_applied(&relay));
    assert_eq!(
        fixture(folder.path()).traversal_password(),
        "turn-private-secret"
    );
    runtime
        .execute(Command::Hangup { call_id: None }, Caller::Desktop)
        .await
        .unwrap();
    wait_until(&runtime, |s| s.is_applied(&ice)).await;
    assert_eq!(
        last_media_nat(folder.path()),
        json!({"module":"ice","server":"stun:stun.example.test","username":"",
            "credentials":false,"hasPassword":false})
    );
    assert_eq!(fixture(folder.path()).traversal_password(), "");

    switch_on_desktop(&runtime, &first).await.unwrap();
    assert_eq!(last_media_nat(folder.path())["module"], "");

    // A TURN account whose password cannot be read is refused; the current account stays.
    zagsip_core::account::testing::fail_traversal_credential(folder.path(), &relay, true, true);
    let error = switch_on_desktop(&runtime, &relay).await.unwrap_err();
    assert!(error.to_string().contains("TURN password"), "{error}");
    assert!(runtime.snapshot().is_applied(&first));
    zagsip_core::account::testing::fail_traversal_credential(folder.path(), &relay, true, false);

    // Rotating the selected account's TURN password re-applies it right away when idle.
    switch_on_desktop(&runtime, &relay).await.unwrap();
    let mut rotate = account_input("Relay", "relay");
    rotate.id = Some(relay.clone());
    rotate.profile.name = "Relay".into();
    rotate.profile.media_traversal = "turn".into();
    rotate.profile.traversal_server = "turn.example.test:3478".into();
    rotate.profile.traversal_username = "relay-user".into();
    rotate.password.clear();
    rotate.traversal_password = "turn-rotated-secret".into();
    let (_, applied) = saved(
        runtime
            .execute(
                Command::SaveAccount {
                    input: rotate,
                    engine_settings: None,
                    connect: false,
                },
                Caller::Desktop,
            )
            .await
            .unwrap(),
    );
    assert_eq!(applied, AccountSaveDisposition::Now);
    assert_eq!(
        fixture(folder.path()).traversal_password(),
        "turn-rotated-secret"
    );

    // No TURN password reaches logs, status, MCP summaries or fixture observations.
    enable_mcp(&runtime).await;
    let summaries = format!("{:?}", list_for_mcp(&runtime).await.unwrap());
    let snapshot = serde_json::to_string(&runtime.snapshot()).unwrap();
    let observed = serde_json::to_string(&fixture(folder.path()).observations()).unwrap();
    for text in [summaries, snapshot, observed] {
        assert!(!text.contains("turn-private-secret"), "{text}");
        assert!(!text.contains("turn-rotated-secret"), "{text}");
    }
    runtime.shutdown().await;
}
