use std::{fs, path::Path, sync::Arc};
use zagsip_core::{
    model::SipLog,
    runtime::{Caller, Command, Outcome, Runtime},
};

pub const ID: &str = "sip:opaque:keep-me@loopback";

// The unquoted extension becomes a bare [REDACTED]. A second pass would
// reject that as a token and hide the entire Digest header.
const PUBLIC: &str = r#"Authorization: Digest username="alice", realm="example.test", nonce="public", uri="sip:204@example.test", algorithm=MD5, qop=auth, nc=00000001"#;

pub fn invite(first: &str, from: &str) -> String {
    let body = format!(
        "Authorization: Digest realm=\"password=\\\"first SECRET\\\"\", response=x\r\n\
         password=\"first\r\nAuthorization: Digest response=x\r\nSECRET\"\r\n\
         password=\"first\r\nAuthorization: Digest password=x\r\nSECRET\"\r\n\
         password=\"first\r\nWWW-Authenticate: Digest turn_pass=x\r\nSECRET\"\r\n\
         turn_pass=x,password=\"abc SECRET\"\r\n\
         password=\"first\r\nCall-ID: {ID}\r\nSECRET\"\r\n"
    );
    format!(
        "{first}\r\nVia: SIP/2.0/UDP {from};branch=z9hG4bK-digest;rport\r\n\
         From: <sip:alice@{from}>;tag=digest\r\nTo: <sip:dut@127.0.0.1>\r\n\
         Call-ID: {ID}\r\nCSeq: 1 INVITE\r\nContact: <sip:alice@{from}>\r\nMax-Forwards: 70\r\n\
         {PUBLIC}, response=\"private-response\", cnonce=\"private-cnonce\", x-ext=private-token\r\n\
         WWW-Authenticate: Digest realm=\"r\",auth_pass=x,stun_pass=SECRET,turn_pass=SECRET\r\n\
         Content-Type: text/plain\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
}

fn assert_safe(text: &str) {
    assert!(!text.contains("private-"));
    assert!(!text.contains("SECRET"));
}

pub async fn check_sinks(runtime: &Arc<Runtime>, path: &Path) {
    runtime
        .execute(Command::SetMcp { enabled: true }, Caller::Desktop)
        .await
        .unwrap();
    let Outcome::Logs(mcp) = runtime
        .execute(Command::Logs(Default::default()), Caller::Mcp)
        .await
        .unwrap()
    else {
        panic!("Expected MCP logs");
    };
    // The ordered query also waits for the capture worker's commit.
    let Outcome::Logs(saved) = runtime
        .execute(
            Command::CallMessages { call_id: ID.into() },
            Caller::Desktop,
        )
        .await
        .unwrap()
    else {
        panic!("Expected saved capture");
    };
    let rolling = fs::read_to_string(path.join("logs/sip.jsonl")).unwrap();
    assert_safe(&rolling);
    let disk: Vec<SipLog> = rolling
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    let snapshot = runtime.snapshot();
    assert_safe(&serde_json::to_string(&snapshot).unwrap());
    let expected =
        format!(r#"{PUBLIC}, response="[REDACTED]", cnonce="[REDACTED]", x-ext=[REDACTED]"#);
    for entries in [&saved, &snapshot.logs] {
        let mut bytes = Vec::new();
        zagsip_core::pcapng::write(&mut bytes, entries, []).unwrap();
        assert_safe(&String::from_utf8_lossy(&bytes));
        assert!(bytes
            .windows(saved[0].raw.len())
            .any(|w| w == saved[0].raw.as_bytes()));
        assert!(!String::from_utf8_lossy(&bytes).contains(ID));
    }
    for entries in [&saved, &snapshot.logs, &mcp, &disk] {
        assert_safe(&serde_json::to_string(entries).unwrap());
        let invite = entries
            .iter()
            .find(|log| log.call_id.as_deref() == Some(ID) && log.raw.starts_with("INVITE "))
            .expect("Missing INVITE");
        assert!(invite.raw.lines().any(|line| line == expected));
        assert_eq!(invite.raw, saved[0].raw);
    }
    let db = path.join("captures.db");
    assert_safe(&String::from_utf8_lossy(&fs::read(&db).unwrap()));
    let wal = fs::read(path.join("captures.db-wal")).unwrap();
    let wal = String::from_utf8_lossy(&wal);
    assert_safe(&wal);
    let encoded = expected.replace('"', "\\\"");
    assert!(wal.contains(&encoded));
    runtime.shutdown().await;
    // Closing SQLite checkpoints the WAL into the main database.
    let bytes = fs::read(db).unwrap();
    let text = String::from_utf8_lossy(&bytes);
    assert_safe(&text);
    assert!(text.contains(&encoded));
}
