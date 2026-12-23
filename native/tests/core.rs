use serde_json::json;
use std::{collections::HashSet, net::IpAddr};
use tokio::io::BufReader;
use zagsip_core::{
    control,
    diagnostics::{redact, system_log, LogStore, TraceParser},
    model::Snapshot,
};

#[test]
fn native_capture_round_trips_and_older_logs_omit_missing_metadata() {
    use zagsip_core::{
        diagnostics::native_sip_log,
        model::{SipCapture, SipLog},
    };

    let capture = SipCapture {
        source: Some("[2001:db8::1]:5061".parse().unwrap()),
        destination: Some("[2001:db8::2]:5080".parse().unwrap()),
        captured_at_us: Some(1_700_000_000_123_456),
    };
    let log = native_sip_log(true, "TLS", "SIP/2.0 200 OK", capture);
    let value = serde_json::to_value(log).unwrap();
    assert_eq!(value["source"], "[2001:db8::1]:5061");
    assert_eq!(value["destination"], "[2001:db8::2]:5080");
    assert_eq!(value["capturedAtUs"], 1_700_000_000_123_456i64);
    assert_eq!(value["time"], "2023-11-14T22:13:20.123Z");
    let decoded: SipLog = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(serde_json::to_value(decoded).unwrap(), value);

    let legacy = json!({"id":"old","time":"2023-11-14T22:13:20Z","direction":"inbound",
        "level":"info","summary":"200 OK","raw":"SIP/2.0 200 OK","transport":"UDP"});
    let decoded: SipLog = serde_json::from_value(legacy.clone()).unwrap();
    assert!(decoded.capture.source.is_none() && decoded.capture.destination.is_none());
    assert!(decoded.capture.captured_at_us.is_none());
    assert_eq!(serde_json::to_value(decoded).unwrap(), legacy);

    let system = serde_json::to_value(system_log("Engine started", "info")).unwrap();
    assert!(["source", "destination", "capturedAtUs"]
        .iter()
        .all(|field| system.get(*field).is_none()));
}

#[test]
fn traversal_credentials_are_redacted_before_logging() {
    let raw = "turn:user:private@host stunpass=private;turn_pass=\"private value\"\r\n\
               {\"traversalPassword\":\"private\"}\r\na=ice-pwd:private\r\na=ice-ufrag:visible";
    let log = system_log(raw, "warn");
    assert!(!log.raw.contains("private") && !log.summary.contains("private"));
    assert_eq!(log.raw.matches("[REDACTED]").count(), 5);
    assert!(log.raw.contains("a=ice-ufrag:visible"));
}

#[test]
fn authentication_is_removed_including_folded_headers_and_uri_passwords() {
    let raw = "INVITE sip:alice:secret@example.test SIP/2.0\r\nAuthorization: Digest username=alice,\r\n response=private\r\nProxy-Authorization: hidden\r\nCall-ID: keep-this\r\n\r\nauth_pass=\"more secret\"";
    let clean = redact(raw);
    for secret in ["secret@", "response=private", "hidden", "more secret"] {
        assert!(!clean.contains(secret));
    }
    assert!(clean.contains("Call-ID: keep-this"));
    assert!(clean.contains("sip:alice:[REDACTED]@example.test"));
}

#[test]
fn challenge_headers_are_shown_in_full() {
    let params =
        r#"realm="office, east",nonce="public",algorithm=MD5,qop="auth,auth-int",opaque=tag"#;
    for name in ["WWW-Authenticate", "pRoXy-AuThEnTiCaTe"] {
        let header = format!("{name}: Digest {params}");
        assert_eq!(redact(&header), header);
    }
    let msg = concat!(
        "SIP/2.0 401 Unauthorized\r\n",
        "WWW-Authenticate: Digest realm=\"sip.example\", domain=\"sip:sip.example\",\r\n",
        "  nonce=\"MTcwMDAwMDAwMA==\", stale=TRUE, algorithm=SHA-256, qop=\"auth\", userhash=true\r\n",
        "WWW-Authenticate: Digest realm=\"sip.example\", nonce=\"second\", algorithm=MD5\r\n",
        "Proxy-Authenticate: Bearer realm=\"idp\", scope=\"sip\"\r\n",
        "Content-Length: 0\r\n\r\n",
    );
    assert_eq!(
        redact(msg),
        concat!(
            "SIP/2.0 401 Unauthorized\r\n",
            "WWW-Authenticate: Digest realm=\"sip.example\", domain=\"sip:sip.example\", ",
            "nonce=\"MTcwMDAwMDAwMA==\", stale=TRUE, algorithm=SHA-256, qop=\"auth\", userhash=true\r\n",
            "WWW-Authenticate: Digest realm=\"sip.example\", nonce=\"second\", algorithm=MD5\r\n",
            "Proxy-Authenticate: Bearer realm=\"idp\", scope=\"sip\"\r\n",
            "Content-Length: 0\r\n\r\n",
        )
    );
    // A credential value has no place in a challenge; it is never echoed.
    assert_eq!(
        redact("WWW-Authenticate: Digest realm=a, response=\"leak\", nonce=b"),
        "WWW-Authenticate: Digest realm=a, response=\"[REDACTED]\", nonce=b"
    );
}

#[test]
fn digest_credentials_keep_context_and_hide_response_and_cnonce() {
    // The shape libre sends.
    let msg = concat!(
        "REGISTER sip:sip.example SIP/2.0\r\n",
        "Authorization: Digest username=\"alice\", realm=\"sip.example\", nonce=\"public\", ",
        "uri=\"sip:sip.example\", response=\"6629fae49393a05397450978507c4ef1\", algorithm=MD5, ",
        "opaque=\"tag\", qop=auth, cnonce=\"0a4f113b\", nc=00000001\r\n",
        "Call-ID: keep\r\n\r\n",
    );
    assert_eq!(
        redact(msg),
        concat!(
            "REGISTER sip:sip.example SIP/2.0\r\n",
            "Authorization: Digest username=\"alice\", realm=\"sip.example\", nonce=\"public\", ",
            "uri=\"sip:sip.example\", response=\"[REDACTED]\", algorithm=MD5, ",
            "opaque=\"tag\", qop=auth, cnonce=\"[REDACTED]\", nc=00000001\r\n",
            "Call-ID: keep\r\n\r\n",
        )
    );
    let params =
        r#"realm="office, east",nonce="public",algorithm=MD5,qop="auth,auth-int",opaque=tag"#;
    for name in [
        "Authorization",
        "Proxy-Authorization",
        "PROXY-authorization",
    ] {
        let public = format!(r#"username="alice",uri="sip:bob@example.test",nc=00000001,{params}"#);
        let header =
            format!("{name}:Digest {public},ReSpOnSe=private,\r\n\tcNoNcE = \"one,\\\"two\"");
        assert_eq!(
            redact(&header),
            format!("{name}: Digest {public},ReSpOnSe=[REDACTED], cNoNcE = \"[REDACTED]\"")
        );
    }
    // Lower-case scheme, AKA resynchronization and unknown extension parameters.
    assert_eq!(
        redact(r#"Authorization: digest username=u, auts="sync", x-ext=1, userhash=false"#),
        r#"Authorization: digest username=u, auts="[REDACTED]", x-ext=[REDACTED], userhash=false"#
    );
}

#[test]
fn authentication_info_hides_rspauth_and_cnonce() {
    for name in [
        "Authentication-Info",
        "Proxy-Authentication-Info",
        "authentication-INFO",
    ] {
        assert_eq!(
            redact(&format!(
                "{name} : nextnonce=visible, RSPAUTH = \"a,b\",cnonce=secret, qop=auth, nc=00000001"
            )),
            format!(
                "{name}: nextnonce=visible, RSPAUTH = \"[REDACTED]\",cnonce=[REDACTED], qop=auth, nc=00000001"
            )
        );
    }
}

#[test]
fn non_digest_credentials_are_hidden_entirely() {
    for (value, expected) in [
        (
            "Bearer eyJhbGciOi.eyJzdWIi.c2lnbmF0dXJl",
            "Bearer [REDACTED]",
        ),
        ("Basic YWxpY2U6c2VjcmV0", "Basic [REDACTED]"),
        (
            "Negotiate YIIBhwYGKwYBBQUCoIIBezCCAXeg==",
            "Negotiate [REDACTED]",
        ),
        ("Bearer\r\n  folded-token", "Bearer [REDACTED]"),
        ("Bearer", "[REDACTED]"),
        ("Bearer token=abc, realm=x", "Bearer [REDACTED]"),
    ] {
        for name in ["Authorization", "Proxy-Authorization"] {
            assert_eq!(
                redact(&format!("{name}: {value}\r\nCSeq: 1 REGISTER\r\n")),
                format!("{name}: {expected}\r\nCSeq: 1 REGISTER\r\n")
            );
        }
    }
}

#[test]
fn authentication_parse_errors_discard_the_entire_logical_value() {
    for value in [
        "",
        "Digest",
        "Digest ",
        r#"Digest realm=ok,response="unterminated"#,
        r#"Digest response="escaped ending\""#,
        r#"Digest response="abc"junk"#,
        r#"Digest nonce="x" response="y""#,
        "Digest realm=ok,cnonce=",
        "Digest rspauth=one;realm=two",
        "Digest response=one two",
        "Digest response=one,RESPONSE=two",
        "Digest realm=a,realm=b",
        "Digest cnonce=one,,nonce=two",
        "Digest ,response=one",
        "Digest rspauth=one,",
        "Digest response",
        "Digest response=one\r\tprivate",
        "Digest response=one\r\n private",
        "Digest realm=ok, Basic abc=",
        "Digest realm=ok,\r\n\tresponse=broken/secret",
        "Digest uri=sip:bob@host, response=x",
        "Digest username=a\\, response=x",
        "Digest response=\"\u{1}x\"",
        "Digest response=\"a\rb\"",
        "Digest response=\"a\\\u{0}\"",
        "Digest, response=x",
        "Digest realm=a, nonce=b, Digest realm=c, nonce=d",
    ] {
        for name in ["Authorization", "WWW-Authenticate", "Proxy-Authenticate"] {
            let msg = format!("{name}: {value}\r\ni: keep\r\n\r\n");
            assert_eq!(
                redact(&msg),
                format!("{name}: [REDACTED]\r\ni: keep\r\n\r\n"),
                "{msg:?}"
            );
        }
    }
    for value in [
        "",
        "rspauth",
        "nextnonce=a;rspauth=b",
        "rspauth=\"x",
        "qop=auth, , nc=1",
    ] {
        let msg = format!("Authentication-Info: {value}\r\n");
        assert_eq!(
            redact(&msg),
            "Authentication-Info: [REDACTED]\r\n",
            "{msg:?}"
        );
    }
}

#[test]
fn credential_values_never_survive_adversarial_framing() {
    // Every case hides the value marked SECRET, whatever the framing.
    let cases = [
        "Authorization: Digest response=SECRET",
        "authorization: Digest RESPONSE = \"SECRET\"",
        "AUTHORIZATION \t:\tDigest\t\tresponse\t=\tSECRET",
        "Proxy-Authorization: Digest username=\"a\\\", response=\\\"x\", response=\"SECRET\"",
        "Proxy-Authorization: Digest username=\"a\\\\\", response=\"SECRET\"",
        "Authorization: Digest response=\"x\", Response=\"SECRET\"",
        "Authorization: Digest Response=\"SECRET\", response=\"x\"",
        "Authorization: Digest response=\r\n \"SECRET\"",
        "Authorization: Digest response\r\n\t=SECRET",
        "Authorization: Digest realm=x,\r\n response=SECRET,\r\n cnonce=SECRET",
        "Authorization: Digest response=\"SECRET\r\n  continued\"",
        "Authorization: Digest response=\"SECRET\\\"",
        "Authorization: Digest realm=\"x\"junk, response=SECRET",
        "Authorization: Digest username=a\\\"b, response=SECRET",
        "Authorization: Digest cnonce=SECRET\r\n",
        "Authorization: Digest cnonce='SECRET'",
        "Authorization: Digest auts=\"SECRET\"",
        "Authorization: Basic\r\n SECRET",
        "Authorization: Bearer SECRET",
        "Authorization:SECRET",
        "Authorization: response=SECRET",
        "Authentication-Info: rspauth=SECRET",
        "Proxy-Authentication-Info: cnonce=\"SECRET\", rspauth=\"SECRET\"",
        "Authentication-Info: nextnonce=a, rspauth=\"x\\\"SECRET\"",
        "WWW-Authenticate: Digest realm=x, response=SECRET",
        "Proxy-Authenticate: Digest realm=x, cnonce=\"SECRET\"",
        // A second header of the same kind is parsed on its own.
        "Authorization: Digest username=a, response=ok\r\nAuthorization: Digest response=SECRET",
        "Authorization: Digest response=x\r\nProxy-Authorization: Digest cnonce=SECRET",
        // An auth header folded into another header is still redacted.
        "Subject: hi\r\n Authorization: Digest response=SECRET",
        // Bare CR or LF line framing.
        "Via: x\rAuthorization: Digest response=SECRET\rCSeq: 1",
        "Via: x\nAuthorization: Digest response=SECRET\nCSeq: 1",
        "Via: x\n\rAuthorization: Digest response=SECRET",
        // Terminal colours around the header name are removed first.
        "Auth\x1b[0morization: Digest response=SECRET",
        "\x1b[32mAuthorization: Digest response=SECRET\x1b[0m",
    ];
    for case in cases {
        for ending in ["", "\r\n", "\n", "\r\n\r\nbody"] {
            let msg = format!("REGISTER sip:x SIP/2.0\r\n{case}{ending}");
            let clean = redact(&msg);
            assert!(!clean.contains("SECRET"), "{msg:?} -> {clean:?}");
        }
    } // Indentation is kept, and CR-only framing hides the rest of the line run in full.
    assert_eq!(
        redact("Subject: hi\r\n Authorization: Digest response=x\r\n"),
        "Subject: hi\r\n Authorization: Digest response=[REDACTED]\r\n"
    );
    assert_eq!(
        redact("Via: x\rAuthorization: Digest response=x\rCSeq: 1"),
        "Via: x\rAuthorization: [REDACTED]"
    );
}

#[test]
fn passwords_stay_redacted_inside_and_outside_auth_headers() {
    assert_eq!(
        redact(r#"Authorization: Digest uri="sip:a:private@host",password="part\"tail""#),
        "Authorization: Digest uri=\"[REDACTED]\",password=[REDACTED]"
    );
    for (input, expected) in [
        (r#"password="part\"tail" next"#, "password=[REDACTED] next"),
        (r#"auth_pass = "a b c";x"#, "auth_pass = [REDACTED];x"),
        (
            "password=\"unterminated tail\r\nnext",
            "password=[REDACTED]\r\nnext",
        ),
        ("password=\"two\r\nlines\" next", "password=[REDACTED] next"),
        ("PASSWORD: plain;x", "PASSWORD: [REDACTED];x"),
        ("<sips:bob:hunter2@host>", "<sips:bob:[REDACTED]@host>"),
    ] {
        assert_eq!(redact(input), expected);
    }
}

#[test]
fn quoted_pairs_cannot_disguise_passwords_in_visible_digest_fields() {
    for (name, value) in [
        ("realm", r"password\=SECRET"),
        ("realm", r"pass\word=SECRET"),
        ("realm", r"password=\;SECRET"),
        ("uri", r"sip\:u:SECRET@h"),
    ] {
        assert_eq!(
            redact(&format!(
                r#"Authorization: Digest {name}="{value}", response=x"#
            )),
            format!(r#"Authorization: Digest {name}="[REDACTED]", response=[REDACTED]"#)
        );
    }
    let public = r#"WWW-Authenticate: Digest realm="office \"east\"""#;
    assert_eq!(redact(public), public);
}

/// Text that still holds ESC or a C1 control after one SGR pass. Each case leaked a password,
/// a URI password or an auth header with some stripping or line-hiding strategy.
const UNSTRIPPABLE: &[&str] = &[
    "\x1b[\x1b[0mpassword=SECRET",
    "\x1b[\x1b[mpassword=SECRET",
    "\x1b[1\x1b[0mpassword=SECRET",
    "x \x1b[\x1b[0mauth_pass=SECRET",
    "\x1b[\x1b[0msip:u:SECRET@h",
    "pass\x1b]0;t\x07word=SECRET",
    "pass\x1bword=SECRET",
    "pass\x1b[?25hword=SECRET",
    "pass\x1b[1 qword=SECRET",
    "pass\u{9b}0mword=SECRET",
    "pass\x1b[\x1b[0m0mword=SECRET",
    "Author\x1b[\x1b[0m0mization: Digest response=\"SECRET\"",
    // An unfinished `ESC [` must not end at the first letter of a keyword or scheme.
    "\x1b[password=SECRET",
    "\x1b[1password=SECRET",
    "\x1b[0;password=SECRET",
    "x \x1b[auth_pass=SECRET",
    "\x1b[sip:u:SECRET@h",
    "<\x1b[sips:u:SECRET@h>",
    "\x1b[Authorization: Digest response=\"SECRET\"",
    "\x1b[Proxy-Authorization: Bearer SECRET",
    // Hiding only the escaped line exposed the value that the password rule matched on the
    // next line.
    "\x1b[?25h password=\r\nSECRET",
    "\x1b[?25h password=\"abc\r\nSECRET\"",
    "\x1b[\x1b[0m password=\"abc\r\nSECRET\"",
];

#[test]
fn text_with_a_control_left_after_stripping_colors_is_hidden_in_full() {
    use zagsip_core::{
        baresip::EngineLog,
        diagnostics::native_sip_log,
        model::{SipCapture, SipLog},
    };
    let capture = SipCapture {
        captured_at_us: Some(1_700_000_000_123_456),
        ..SipCapture::default()
    };
    for input in UNSTRIPPABLE {
        assert_eq!(redact(input), "[REDACTED]", "{input:?}");
        // Neighboring lines are hidden too: nothing of the text is kept.
        let text = format!("before\r\n{input}\r\nafter");
        assert_eq!(redact(&text), "[REDACTED]", "{input:?}");
        let log = system_log(&text, "info");
        assert_eq!((log.raw.as_str(), log.summary.as_str()), ("[REDACTED]", "[REDACTED]"));

        // Metadata stored apart from the text stays; nothing read from the text does.
        let packet = format!(
            "INVITE sip:204@example.test SIP/2.0\r\nCall-ID: keep\r\nCSeq: 1 INVITE\r\n{input}\r\n\r\n"
        );
        let log = native_sip_log(true, "UDP", &packet, capture.clone());
        assert_eq!(log.raw, "[REDACTED]", "{input:?}");
        assert_eq!(log.summary, "[REDACTED]", "{input:?}");
        assert_eq!((log.call_id, log.method), (None, None), "{input:?}");
        assert_eq!(log.transport.as_deref(), Some("UDP"));
        assert_eq!(log.direction, "outbound");
        assert_eq!(log.capture.captured_at_us, capture.captured_at_us);
        assert_eq!(log.time, "2023-11-14T22:13:20.123Z");

        // A log from another engine is hidden when its raw text or its summary holds one.
        for (raw, summary) in [(packet.as_str(), "INVITE"), ("INVITE", input)] {
            let mut log = system_log("", "info");
            log.raw = raw.into();
            log.summary = summary.into();
            log.call_id = Some("keep".into());
            log.method = Some("INVITE".into());
            log.transport = Some("TCP".into());
            let log: SipLog = EngineLog::unredacted(log).into_redacted();
            assert_eq!(log.raw, "[REDACTED]", "{input:?}");
            assert_eq!(log.summary, "[REDACTED]", "{input:?}");
            assert_eq!((log.call_id, log.method), (None, None), "{input:?}");
            assert_eq!(log.transport.as_deref(), Some("TCP"));
        }
    }
}

#[test]
fn trace_packets_with_a_control_left_are_hidden_but_stay_one_packet() {
    let tail = [
        "Authorization: Digest username=\"alice\",",
        " response=\"SECRET\"",
        "Call-ID: keep",
        "CSeq: 1 REGISTER",
        "Content-Length: 0",
        "",
    ];
    let mut packets: Vec<Vec<&str>> = UNSTRIPPABLE
        .iter()
        .map(|input| {
            let mut lines = vec!["REGISTER sip:sip.example SIP/2.0"];
            lines.extend(input.split("\r\n"));
            lines.extend(tail);
            lines
        })
        .collect();
    // Framing reads the line with SGR stripped, so a control in the start line keeps one
    // packet and does not split the folded response into a log of its own.
    packets.push(
        ["INVITE sip:x\x1b[?25h SIP/2.0", "Via: x"]
            .into_iter()
            .chain(tail)
            .collect(),
    );
    packets.push(vec![
        "REGISTER sip:x SIP/2.0",
        "X-A: \x1b[?25h password=\"abc",
        "SECRET\"",
        "Content-Length: 0",
        "",
    ]);
    for lines in packets {
        let mut parser = TraceParser::new(HashSet::new(), None);
        parser.push("\x1b[32mUDP 192.0.2.20:5060 -> 192.0.2.10:5060\x1b[0m\r\n");
        let mut logs = vec![];
        for line in &lines {
            logs.extend(parser.push(&format!("{line}\r\n")));
        }
        assert_eq!(logs.len(), 1, "{lines:?}");
        assert_eq!(logs[0].raw, "[REDACTED]", "{lines:?}");
        assert_eq!(logs[0].summary, "[REDACTED]", "{lines:?}");
        assert_eq!((logs[0].call_id.as_deref(), logs[0].method.as_deref()), (None, None));
        assert_eq!(logs[0].transport.as_deref(), Some("UDP"));
    }
    // A line outside a packet is its own system log, hidden in full.
    let mut parser = TraceParser::new(HashSet::new(), None);
    let logs = parser.push("\x1b[password=SECRET\r\n");
    assert_eq!(logs.len(), 1);
    assert_eq!((logs[0].raw.as_str(), logs[0].summary.as_str()), ("[REDACTED]", "[REDACTED]"));
}

#[test]
fn controls_at_either_edge_of_a_start_line_do_not_split_off_credentials() {
    for start in [
        "INVITE sip:u@h SIP/2.0\x1b[2K",
        "\x1b[2KSIP/2.0 401 Unauthorized",
        "INVITE sip:u@h SIP/\u{9b}2K2.0",
    ] {
        let mut parser = TraceParser::new(HashSet::new(), None);
        let mut logs = vec![];
        for line in [
            start,
            "Authorization: Digest username=\"alice\",",
            " response=\"SECRET\"",
            "Call-ID: public",
            "CSeq: 1 INVITE",
            "",
        ] {
            logs.extend(parser.push(line));
        }
        assert_eq!(logs.len(), 1, "{start:?} -> {logs:?}");
        assert_eq!(logs[0].raw, "[REDACTED]");
        assert_eq!(logs[0].summary, "[REDACTED]");
        assert!(logs[0].call_id.is_none() && logs[0].method.is_none());
        assert!(parser.push("SIP/2.0 200 OK").is_empty());
        assert_eq!(parser.push("")[0].summary, "200 OK");
    }
}

#[test]
fn oversized_traces_discard_continuations_until_the_blank_line() {
    let mut parser = TraceParser::new(HashSet::new(), None);
    assert!(parser.push("INVITE sip:u@h SIP/2.0").is_empty());
    let logs = parser.push(&format!("password=\"{}", "x".repeat(128 * 1024)));
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].level, "warn");
    assert!(parser.push("SECRET\"").is_empty());
    assert!(parser.push("").is_empty());
    assert_eq!(parser.push("ready")[0].raw, "ready");
}

#[test]
fn well_formed_colors_are_stripped_and_plain_auth_headers_are_unchanged() {
    let colored = "\x1b[31mINVITE sip:204@example.test SIP/2.0\x1b[0m";
    assert_eq!(redact(colored), "INVITE sip:204@example.test SIP/2.0");
    assert_eq!(system_log(colored, "info").summary, "INVITE sip:204@example.test SIP/2.0");
    assert_eq!(redact("pass\x1b[0mword=SECRET"), "password=[REDACTED]");
    assert_eq!(
        redact("\x1b[1;32mAuthorization\x1b[0m: Digest response=\"SECRET\""),
        "Authorization: Digest response=\"[REDACTED]\""
    );

    // The engine resets colors with `ESC [ ; m`.
    assert_eq!(redact("\x1b[32mOK \x1b[;m registered"), "OK  registered");

    let digest = concat!(
        "Authorization: Digest username=\"alice\", realm=\"r\", nonce=\"n\", uri=\"sip:r\"\r\n",
        "WWW-Authenticate: Digest realm=\"r\", nonce=\"n\", qop=\"auth\"\r\n",
    );
    assert_eq!(redact(digest), digest);
    let colored = format!("\x1b[31mREGISTER sip:r SIP/2.0\x1b[;m\r\n\x1b[32m{digest}\x1b[0m");
    assert_eq!(redact(&colored), format!("REGISTER sip:r SIP/2.0\r\n{digest}"));

    let mut parser = TraceParser::new(HashSet::new(), None);
    let mut logs = vec![];
    for line in [
        "\x1b[32mUDP 192.0.2.20:5060 -> 192.0.2.10:5060\x1b[0m",
        "\x1b[31mINVITE sip:204@example.test SIP/2.0\x1b[0m",
        "\x1b[1mCall-ID: keep\x1b[0m",
        "CSeq: 1 INVITE",
        "Authorization: Digest username=\"alice\", realm=\"r\", nonce=\"n\", uri=\"sip:r\"",
        "\x1b[32mContent-Length: 0",
        "\x1b[0m",
    ] {
        logs.extend(parser.push(&format!("{line}\r\n")));
    }
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].summary, "INVITE sip:204@example.test SIP/2.0");
    assert_eq!(logs[0].transport.as_deref(), Some("UDP"));
    assert_eq!(logs[0].call_id.as_deref(), Some("keep"));
    assert_eq!(logs[0].method.as_deref(), Some("INVITE"));
    assert!(logs[0].raw.contains(&digest[..digest.find('\r').unwrap()]));
}

#[test]
fn challenge_hides_stun_and_turn_passwords_but_keeps_the_realm() {
    for (stun, turn) in [("stun_pass", "turn_pass"), ("stunpass", "turnpass")] {
        assert_eq!(
            redact(&format!(
                r#"WWW-Authenticate: Digest realm="r", {stun}=SECRET, {turn}=SECRET"#
            )),
            format!(r#"WWW-Authenticate: Digest realm="r", {stun}=[REDACTED], {turn}=[REDACTED]"#)
        );
    }
}

#[test]
fn auth_headers_cannot_close_a_surrounding_password() {
    for header in [
        "Authorization: Digest password=x",
        "WWW-Authenticate: Digest turn_pass=x",
    ] {
        let input = format!("password=\"first\r\n{header}\r\nSECRET\"");
        assert_eq!(redact(&input), "password=[REDACTED]", "{input:?}");
    }
}

#[test]
fn adjacent_assignments_keep_their_own_password_boundaries() {
    assert_eq!(
        redact(r#"turn_pass=x,password="abc SECRET""#),
        "turn_pass=[REDACTED],password=[REDACTED]"
    );
    assert_eq!(
        redact(r#"password=x,SECRET;stunpass=y,"password":"abc SECRET""#),
        r#"password=[REDACTED];stunpass=[REDACTED],"password":[REDACTED]"#
    );
    assert_eq!(
        redact(r#"turn_pass=x,response="abc SECRET""#),
        "turn_pass=[REDACTED],response=[REDACTED]"
    );
}

#[test]
fn nested_and_multiline_passwords_never_survive_redaction() {
    for input in [
        r#"Authorization: Digest realm="password=\"first SECRET\"", response=x"#,
        r#"WWW-Authenticate: Digest realm="r",auth_pass=x,stun_pass=SECRET,turn_pass=SECRET"#,
        "password=\"first\r\nAuthorization: Digest response=x\r\nSECRET\"",
    ] {
        assert!(!redact(input).contains("SECRET"), "{input}");
    }
}

#[test]
fn direct_sinks_cannot_read_unredacted_engine_log_text() {
    use zagsip_core::baresip::EngineLog;

    let mut log = system_log("", "info");
    log.raw = "password=SECRET".into();
    let pending = EngineLog::unredacted(log);
    assert_eq!(pending.redacted_raw(), None);
    assert_eq!(pending.into_redacted().raw, "password=[REDACTED]");
}

#[test]
fn redaction_applies_to_every_log_constructor() {
    use zagsip_core::{diagnostics::native_sip_log, model::SipCapture};
    let packet = concat!(
        "REGISTER sip:sip.example SIP/2.0\r\n",
        "Authorization: Digest username=\"alice\", nonce=\"public\", response=\"secret\"\r\n",
        "Call-ID: keep\r\nCSeq: 2 REGISTER\r\nContent-Length: 0\r\n\r\n",
    );
    let log = native_sip_log(true, "UDP", packet, SipCapture::default());
    assert!(log
        .raw
        .contains(r#"username="alice", nonce="public", response="[REDACTED]""#));
    assert!(!serde_json::to_string(&log).unwrap().contains("\"secret"));
    assert_eq!(log.call_id.as_deref(), Some("keep"));

    let log = system_log("Authorization: Bearer secret-token", "info");
    assert_eq!(log.raw, "Authorization: Bearer [REDACTED]");
    assert_eq!(log.summary, log.raw);

    let mut parser = TraceParser::new(HashSet::new(), None);
    let mut logs = vec![];
    for line in packet.split_inclusive("\r\n") {
        logs.extend(parser.push(line));
    }
    assert_eq!(logs.len(), 1);
    assert!(logs[0].raw.contains(r#"response="[REDACTED]""#));
    assert!(!logs[0].raw.contains("\"secret"));
}

#[test]
fn trace_capture_classifies_directions_and_waits_for_the_message_body() {
    let ips = HashSet::from(["192.0.2.10".parse::<IpAddr>().unwrap()]);
    let mut parser = TraceParser::new(ips, Some(5060));
    let mut captured = vec![];
    for line in [
        "12:00:00.000#",
        "UDP 192.0.2.20:5060 -> 192.0.2.10:5060",
        "INVITE sip:alice@example.test SIP/2.0",
        "Call-ID: inbound-1",
        "CSeq: 1 INVITE",
        "Content-Length: 5",
        "",
    ] {
        captured.extend(parser.push(line));
    }
    assert!(captured.is_empty());
    captured.extend(parser.push("hello"));
    assert_eq!(captured.len(), 1);
    assert_eq!(captured[0].direction, "inbound");
    assert_eq!(captured[0].call_id.as_deref(), Some("inbound-1"));
    assert!(captured[0].raw.contains("hello"));
    let mut output = vec![];
    for line in [
        "TLS 192.0.2.10:5061 -> 192.0.2.20:5061",
        "SIP/2.0 486 Busy Here",
        "Content-Length: 0",
        "",
    ] {
        output.extend(parser.push(line));
    }
    assert_eq!(output[0].direction, "outbound");
    assert_eq!(output[0].level, "error");
}

#[test]
fn ambiguous_local_traffic_is_never_falsely_labelled() {
    let mut parser = TraceParser::new(HashSet::from(["127.0.0.1".parse().unwrap()]), None);
    let mut output = vec![];
    for line in [
        "UDP 127.0.0.1:5100 -> 127.0.0.1:5200",
        "SIP/2.0 200 OK",
        "Content-Length: 0",
        "",
    ] {
        output.extend(parser.push(line));
    }
    assert_eq!(output[0].direction, "unknown");
}

#[tokio::test]
async fn fragmented_unicode_control_frames_use_byte_lengths() {
    use tokio::io::AsyncWriteExt;
    let (mut writer, reader) = tokio::io::duplex(128);
    let expected = json!({ "response": true, "data": "héllo 世界" });
    let frame = control::encode(&expected);
    tokio::spawn(async move {
        for byte in frame {
            writer.write_all(&[byte]).await.unwrap();
            tokio::task::yield_now().await;
        }
    });
    assert_eq!(
        control::read(&mut BufReader::new(reader)).await.unwrap(),
        expected
    );
}

#[tokio::test]
async fn corrupt_or_unbounded_control_frames_are_rejected() {
    for raw in ["999999999:", "1048577:", "wat:", "2:{}!", "0:,"] {
        let mut reader = BufReader::new(raw.as_bytes());
        assert!(control::read(&mut reader).await.is_err(), "{raw}");
    }
}

#[test]
fn closed_calls_cannot_be_resurrected_and_disconnect_ends_live_calls() {
    let mut state = Snapshot::default();
    let event = |kind: &str, id: &str| json!({ "type": kind, "id": id, "peeruri": "sip:204@example.test", "direction": "incoming" });
    state.apply_event(&event("CALL_INCOMING", "one"));
    assert_eq!(state.calls[0].state, "ringing");
    state.apply_event(&event("CALL_ESTABLISHED", "one"));
    let answered = state.calls[0].answered_at.clone();
    state.apply_event(&event("CALL_HOLD", "one"));
    state.apply_event(&event("CALL_RESUME", "one"));
    assert_eq!(state.calls[0].answered_at, answered);
    state.apply_event(&event("CALL_CLOSED", "one"));
    state.apply_event(&event("CALL_ESTABLISHED", "one"));
    assert_eq!(state.calls[0].state, "ended");
    state.apply_event(&event("CALL_OUTGOING", "two"));
    state.disconnected("Network lost");
    assert!(state
        .calls
        .iter()
        .all(|c| c.state == "ended" && c.ended_at.is_some()));
}

#[test]
fn disk_trace_rotation_keeps_two_archives() {
    let directory = tempfile::tempdir().unwrap();
    let store = LogStore::new(directory.path(), 1).unwrap();
    for i in 0..5 {
        store
            .append(&system_log(&format!("event {i}"), "info"))
            .unwrap();
    }
    assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 3);
    assert!(std::fs::read_to_string(directory.path().join("sip.jsonl"))
        .unwrap()
        .contains("event 4"));
    assert!(
        std::fs::read_to_string(directory.path().join("sip.2.jsonl"))
            .unwrap()
            .contains("event 2")
    );
}

#[test]
fn register_responses_report_the_sip_outbound_flow_the_engine_keeps_alive() {
    use zagsip_core::registration::SipOutbound;
    let ok = |extra: &str| {
        format!("SIP/2.0 200 OK\r\nVia: SIP/2.0/UDP 127.0.0.1:5060\r\nCSeq: 2 REGISTER\r\n{extra}Content-Length: 0\r\n\r\n")
    };
    let udp = SipOutbound::from_register_response(
        &ok("Require: path, outbound\r\nFlow-Timer: 25\r\n"),
        "UDP",
    )
    .unwrap();
    assert!(udp.negotiated && udp.flow_timer);
    assert_eq!(
        (udp.transport.as_str(), udp.keep_alive.as_deref(), udp.interval_seconds),
        ("udp", Some("stun"), Some(25))
    );
    assert_eq!(
        udp.summary(),
        "SIP outbound negotiated over UDP: STUN keep-alive every 25 s (registrar Flow-Timer)"
    );
    // Without Flow-Timer, libre's defaults apply; TCP/TLS never ping more often than 20 s.
    let tcp = SipOutbound::from_register_response(&ok("require: outbound\r\n"), "TCP").unwrap();
    assert_eq!(
        (tcp.keep_alive.as_deref(), tcp.interval_seconds, tcp.flow_timer),
        (Some("crlf"), Some(120), false)
    );
    let tls = SipOutbound::from_register_response(
        &ok("Require: outbound\r\nFlow-Timer: 5\r\n"),
        "TLS",
    )
    .unwrap();
    assert_eq!(tls.interval_seconds, Some(20));
    let udp_default =
        SipOutbound::from_register_response(&ok("Require: outbound\r\n"), "UDP").unwrap();
    assert_eq!(udp_default.interval_seconds, Some(29));
    // A registrar that ignores outbound gets no keep-alive, whatever Flow-Timer says.
    let refused =
        SipOutbound::from_register_response(&ok("Flow-Timer: 25\r\n"), "UDP").unwrap();
    assert!(!refused.negotiated && !refused.flow_timer);
    assert_eq!(refused.keep_alive, None);
    assert!(refused.summary().contains("did not answer Require: outbound"));
    // Only 2xx responses to REGISTER describe a flow.
    for (raw, transport) in [
        (ok("Require: outbound\r\n").replace("REGISTER", "INVITE"), "UDP"),
        (
            ok("Require: outbound\r\n").replace("200 OK", "401 Unauthorized"),
            "UDP",
        ),
        ("REGISTER sip:example.test SIP/2.0\r\nCSeq: 1 REGISTER\r\n\r\n".into(), "UDP"),
    ] {
        assert_eq!(SipOutbound::from_register_response(&raw, transport), None);
    }
}

#[test]
fn a_failed_outbound_flow_is_named_in_the_registration_failure() {
    use zagsip_core::registration::Registration;
    let flow = json!({"negotiated":true,"transport":"udp","keepAlive":"stun","intervalSeconds":29,"flowTimer":false});
    let mut state = Registration::default();
    state.apply_event(&json!({"type":"REGISTER_OK","sipOutbound":flow}));
    assert_eq!(
        serde_json::to_value(&state).unwrap(),
        json!({"state":"registered","sipOutbound":flow})
    );
    state.apply_event(&json!({"type":"REGISTER_FAIL","param":"Connection timed out","sipOutboundFlowFailed":true}));
    assert_eq!(
        state.reason(),
        "SIP outbound flow failed (Connection timed out). The engine registers again automatically."
    );
    // A failure the adapter does not attribute to the flow stays as reported.
    state.apply_event(&json!({"type":"REGISTER_OK","sipOutbound":flow}));
    state.apply_event(&json!({"type":"REGISTER_FAIL","param":"Connection timed out"}));
    assert_eq!(state.reason(), "Connection timed out");
}

/// A traced REGISTER (`expires` in its Contact) or a response to one.
fn register_trace(call_id: &str, start: &str, extra: &str) -> String {
    format!("{start}\r\nVia: SIP/2.0/UDP 127.0.0.1:5060\r\nCall-ID: {call_id}\r\nCSeq: 1 REGISTER\r\n{extra}Content-Length: 0\r\n\r\n")
}

#[test]
fn the_reported_flow_is_the_keep_alive_libre_started_not_the_last_response() {
    use zagsip_core::registration::FlowTracker;
    let register = |expires: u32| {
        register_trace("a", "REGISTER sip:example.test SIP/2.0", &format!("Contact: <sip:u@127.0.0.1:5060>;expires={expires};reg-id=1\r\n"))
    };
    let ok = |call_id: &str, extra: &str| register_trace(call_id, "SIP/2.0 200 OK", extra);
    let interval = |tracker: &FlowTracker| tracker.registered().and_then(|f| f.interval_seconds);
    let mut tracker = FlowTracker::default();
    tracker.reset(true);
    tracker.trace(true, "UDP", &register(60));
    tracker.trace(false, "UDP", &ok("a", "Require: outbound\r\nFlow-Timer: 1\r\n"));
    assert_eq!(interval(&tracker), Some(1));
    // libre starts the keep-alive once per client: a refresh with another Flow-Timer, or
    // without Require: outbound, leaves it running as it is.
    tracker.trace(true, "UDP", &register(60));
    tracker.trace(false, "UDP", &ok("a", "Require: outbound\r\nFlow-Timer: 25\r\n"));
    assert_eq!(interval(&tracker), Some(1));
    tracker.trace(true, "UDP", &register(60));
    tracker.trace(false, "UDP", &ok("a", ""));
    let flow = tracker.registered().unwrap();
    assert!(flow.negotiated && flow.flow_timer);
    assert_eq!(flow.interval_seconds, Some(1));
    // A retired client's unregistration, or a response for another Call-ID, changes nothing.
    tracker.trace(true, "UDP", &register(0).replace("Call-ID: a", "Call-ID: old"));
    tracker.trace(false, "UDP", &ok("old", ""));
    assert_eq!(interval(&tracker), Some(1));

    // A UDP REGISTER timeout leaves the keep-alive running; a SIP status is no flow failure.
    tracker.trace(true, "UDP", &register(60));
    assert!(!tracker.failed("Connection timed out"));
    assert!(!tracker.failed("403 Forbidden"));
    assert_eq!(interval(&tracker), Some(1));
    // An error with no REGISTER in flight comes from the keep-alive: the flow is gone, and
    // the next 2xx starts a new keep-alive with its own Flow-Timer.
    assert!(tracker.failed("Connection timed out"));
    tracker.trace(true, "UDP", &register(60));
    tracker.trace(false, "UDP", &ok("a", "Require: outbound\r\nFlow-Timer: 25\r\n"));
    assert_eq!(interval(&tracker), Some(25));

    // A TCP connection lost under a REGISTER ends the keep-alive.
    tracker.reset(true);
    tracker.trace(true, "TCP", &register(60));
    tracker.trace(false, "TCP", &ok("a", "Require: outbound\r\n"));
    assert_eq!(interval(&tracker), Some(120));
    tracker.trace(true, "TCP", &register(60));
    assert!(tracker.failed("Connection reset by peer"));

    // A new client (another Call-ID) starts on a fresh flow; without Require: outbound it
    // runs no keep-alive.
    tracker.trace(true, "UDP", &register(60).replace("Call-ID: a", "Call-ID: b"));
    tracker.trace(false, "UDP", &ok("b", "Flow-Timer: 25\r\n"));
    let flow = tracker.registered().unwrap();
    assert!(!flow.negotiated);
    assert_eq!(flow.keep_alive, None);
    assert!(!tracker.failed("Connection timed out"));

    // Without SIP outbound nothing is reported.
    tracker.reset(false);
    tracker.trace(true, "UDP", &register(60));
    tracker.trace(false, "UDP", &ok("a", "Require: outbound\r\n"));
    assert_eq!(tracker.registered(), None);
}
