use serde_json::json;
use zagsip_core::{
    desktop_view::{
        account_selector, incoming_call_attention, view_model, AttentionRequest, Filter,
    },
    model::Snapshot,
};

fn attention_snapshot(revision: u64, calls: &[(&str, &str, &str)]) -> Snapshot {
    Snapshot {
        revision,
        calls: calls
            .iter()
            .map(|(id, direction, state)| {
                serde_json::from_value(json!({
                    "id": id, "peer": "sip:caller@example.test", "direction": direction,
                    "state": state, "startedAt": "2026-10-22T12:00:00Z", "muted": false
                }))
                .unwrap()
            })
            .collect(),
        ..Default::default()
    }
}

#[test]
fn incoming_attention_alerts_once_per_ringing_transition_even_when_another_call_is_selected() {
    let mut previous = attention_snapshot(1, &[("selected", "outgoing", "active")]);
    previous.current_call_id = Some("selected".into());
    let mut ringing = attention_snapshot(
        2,
        &[
            ("selected", "outgoing", "active"),
            ("first", "incoming", "ringing"),
        ],
    );
    ringing.current_call_id = Some("selected".into());
    assert_eq!(
        incoming_call_attention(&previous, &ringing),
        Some(AttentionRequest::Request)
    );
    assert_eq!(incoming_call_attention(&ringing, &ringing), None);
    let mut repeated = ringing.clone();
    repeated.revision += 1;
    repeated.current_call_id = Some("first".into());
    assert_eq!(incoming_call_attention(&ringing, &repeated), None);
    let mut additional = repeated.clone();
    additional.revision += 1;
    let second = attention_snapshot(0, &[("second", "incoming", "ringing")]);
    additional.calls.extend(second.calls);
    assert_eq!(
        incoming_call_attention(&repeated, &additional),
        Some(AttentionRequest::Request)
    );
    assert_eq!(additional.current_call_id.as_deref(), Some("first"));
    assert_eq!(incoming_call_attention(&additional, &additional), None);
}

#[test]
fn incoming_attention_ignores_outgoing_ringing_and_clears_when_the_last_incoming_ring_stops() {
    let outgoing = attention_snapshot(1, &[("outgoing", "outgoing", "ringing")]);
    assert_eq!(
        incoming_call_attention(&Snapshot::default(), &outgoing),
        None
    );
    let ringing = attention_snapshot(
        2,
        &[
            ("outgoing", "outgoing", "ringing"),
            ("incoming", "incoming", "ringing"),
        ],
    );
    for state in ["active", "held", "ended"] {
        let stopped = attention_snapshot(
            3,
            &[
                ("outgoing", "outgoing", "ringing"),
                ("incoming", "incoming", state),
            ],
        );
        assert_eq!(
            incoming_call_attention(&ringing, &stopped),
            Some(AttentionRequest::Clear),
            "{state}"
        );
        assert_eq!(incoming_call_attention(&stopped, &stopped), None);
    }
    let removed = attention_snapshot(3, &[]);
    assert_eq!(
        incoming_call_attention(&ringing, &removed),
        Some(AttentionRequest::Clear)
    );
    let ringing_again = attention_snapshot(4, &[("incoming", "incoming", "ringing")]);
    assert_eq!(
        incoming_call_attention(&removed, &ringing_again),
        Some(AttentionRequest::Request)
    );
}

#[test]
fn incoming_attention_stays_while_another_call_rings_and_detects_reentry_for_the_same_id() {
    let both = attention_snapshot(
        1,
        &[
            ("first", "incoming", "ringing"),
            ("second", "incoming", "ringing"),
        ],
    );
    let answered = attention_snapshot(
        2,
        &[
            ("first", "incoming", "active"),
            ("second", "incoming", "ringing"),
        ],
    );
    assert_eq!(incoming_call_attention(&both, &answered), None);
    let mut ringing_again = both.clone();
    ringing_again.revision = 3;
    assert_eq!(
        incoming_call_attention(&answered, &ringing_again),
        Some(AttentionRequest::Request)
    );
    let ended = attention_snapshot(4, &[("first", "incoming", "ended")]);
    assert_eq!(
        incoming_call_attention(&answered, &ended),
        Some(AttentionRequest::Clear)
    );
}

#[test]
fn stale_snapshots_cannot_retrigger_or_clear_incoming_attention() {
    let ringing = attention_snapshot(2, &[("incoming", "incoming", "ringing")]);
    let ended = attention_snapshot(3, &[("incoming", "incoming", "ended")]);
    assert_eq!(incoming_call_attention(&ended, &ringing), None);
    let mut later_ring = ringing.clone();
    later_ring.revision = 4;
    assert_eq!(incoming_call_attention(&later_ring, &ended), None);
}

#[test]
fn desktop_rows_render_the_runtime_current_call_without_choosing_a_different_ringing_call() {
    let mut snapshot = Snapshot::default();
    snapshot.calls = serde_json::from_value(json!([
        {"id":"ringing", "peer":"sip:bob@example.test", "direction":"incoming", "state":"ringing", "startedAt":"2026-10-21T12:00:00Z", "muted":false},
        {"id":"chosen", "peer":"sips:alice@example.test", "direction":"outgoing", "state":"held", "startedAt":"2026-10-21T11:59:00Z", "answeredAt":"2026-10-21T12:00:00Z", "muted":true},
        {"id":"ended", "peer":"sip:carol@example.test", "direction":"outgoing", "state":"ended", "startedAt":"2026-10-21T11:00:00Z", "answeredAt":"2026-10-21T11:00:10Z", "endedAt":"2026-10-21T11:01:15Z", "reason":"Busy", "muted":false}
    ])).unwrap();
    snapshot.current_call_id = Some("chosen".into());
    let filter = Filter {
        now: "2026-10-21T14:01:05+02:00".parse().unwrap(),
        ..Default::default()
    };
    let rows = view_model(&snapshot, &filter);
    assert_eq!(
        rows.live_calls
            .iter()
            .map(|c| c.id.as_str())
            .collect::<Vec<_>>(),
        ["ringing", "chosen"]
    );
    assert_eq!(rows.recent_calls.len(), 3);
    assert_eq!(rows.calls[2].duration, "1:05");
    assert_eq!(
        rows.calls[2].detail,
        "13:00:00  |  outgoing  |  ended  |  Busy"
    );
    let current = rows.current_call.unwrap();
    assert_eq!(
        (
            current.id.as_str(),
            current.label.as_str(),
            current.duration.as_str()
        ),
        ("chosen", "alice", "1:05")
    );
    assert!(current.muted);
    assert!(!current.incoming);
    snapshot.current_call_id = None;
    assert!(view_model(&snapshot, &filter).current_call.is_none());
}

#[test]
fn desktop_inspector_uses_shared_filters_latest_first_and_never_keeps_a_hidden_selection() {
    use zagsip_core::query::LogQuery;
    let mut snapshot = Snapshot::default();
    snapshot.logs = serde_json::from_value(json!([
        {"id":"old", "time":"2026-10-21T12:00:00Z", "direction":"outbound", "level":"info", "summary":"INVITE first", "raw":"first raw", "callId":"CASE-42", "transport":"udp 127.0.0.1"},
        {"id":"other", "time":"bad timestamp", "direction":"inbound", "level":"info", "summary":"INVITE other", "raw":"other raw", "callId":"other"},
        {"id":"new", "time":"2026-10-21T12:00:02Z", "direction":"outbound", "level":"info", "summary":"INVITE latest", "raw":"latest raw", "callId":"case-42", "transport":"tcp"}
    ])).unwrap();
    let mut filter = Filter {
        logs: LogQuery {
            query: "invite".into(),
            call_id: "CaSe-42".into(),
            direction: "outbound".into(),
            limit: 1000,
        },
        selected_log: "other".into(),
        ..Default::default()
    };
    let rows = view_model(&snapshot, &filter);
    assert_eq!(rows.total_logs, 3);
    assert_eq!(
        rows.logs.iter().map(|l| l.id.as_str()).collect::<Vec<_>>(),
        ["new", "old"]
    );
    assert_eq!(rows.logs[0].transport, "TCP");
    assert_eq!(rows.logs[1].dir, "OUT");
    assert_eq!(rows.selected_log.unwrap().raw, "latest raw");
    filter.selected_log = "old".into();
    assert_eq!(
        view_model(&snapshot, &filter).selected_log.unwrap().raw,
        "first raw"
    );
    filter.logs.limit = 1;
    assert_eq!(
        view_model(&snapshot, &filter).selected_log.unwrap().id,
        "new"
    );
    filter.logs.call_id = "missing".into();
    let rows = view_model(&snapshot, &filter);
    assert!(rows.logs.is_empty());
    assert!(rows.selected_log.is_none());
}

#[test]
fn desktop_defaults_to_wire_traffic_and_can_reveal_events_without_losing_filters() {
    use zagsip_core::{diagnostics, query};
    let mut snapshot = Snapshot::default();
    snapshot.logs.push(diagnostics::native_sip_log(
        true,
        "UDP",
        "INVITE sip:204@example.test SIP/2.0\r\nCall-ID: test-call\r\n\r\n",
        Default::default(),
    ));
    snapshot.logs.push(diagnostics::native_sip_log(
        false,
        "UDP",
        "SIP/2.0 200 OK\r\nCall-ID: test-call\r\n\r\n",
        Default::default(),
    ));
    let mut unknown =
        diagnostics::native_sip_log(false, "UDP", "SIP/2.0 180 Ringing\r\n\r\n", Default::default());
    unknown.direction = "unknown".into();
    snapshot.logs.push(unknown);
    for _ in 0..20 {
        snapshot
            .logs
            .push(diagnostics::system_log("Call event", "info"));
    }
    let event_id = snapshot.logs.last().unwrap().id.clone();
    let mut filter = Filter {
        selected_log: event_id.clone(),
        ..Default::default()
    };
    filter.logs.limit = 2;
    let rows = view_model(&snapshot, &filter);
    assert_eq!(rows.total_logs, 23);
    assert_eq!(
        rows.logs.iter().map(|l| l.dir.as_str()).collect::<Vec<_>>(),
        ["IN", "OUT"]
    );
    assert_eq!(rows.selected_log.unwrap().raw, snapshot.logs[1].raw);
    // Export and display must use the same filtering, before applying the limit.
    assert_eq!(query::logs(&snapshot, &filter.logs).len(), 2);
    filter.logs.direction = "all".into();
    assert_eq!(
        view_model(&snapshot, &filter).selected_log.unwrap().id,
        event_id
    );
    filter.logs.direction = "system".into();
    assert!(view_model(&snapshot, &filter)
        .logs
        .iter()
        .all(|l| l.dir == "SYS"));
    filter.logs.direction = "unknown".into();
    assert_eq!(view_model(&snapshot, &filter).logs[0].dir, "?");
    filter.logs.direction = "sip".into();
    filter.logs.query = "200".into();
    filter.logs.call_id = "TEST-CALL".into();
    assert_eq!(view_model(&snapshot, &filter).logs[0].response_code, 200);
    filter.logs.call_id = "missing".into();
    assert!(view_model(&snapshot, &filter).selected_log.is_none());
    // Shared/MCP queries keep their existing default, including events.
    assert_eq!(
        query::logs(&snapshot, &query::LogQuery::default()).len(),
        23
    );
}

#[test]
fn desktop_response_codes_come_from_sip_status_lines_not_summary_or_event_text() {
    use zagsip_core::diagnostics;
    let cases = [
        ("SIP/2.0 100 Trying", 100),
        ("SIP/2.0 180 Ringing", 180),
        ("SIP/2.0 200 OK", 200),
        ("SIP/2.0 302 Moved Temporarily", 302),
        ("SIP/2.0 401 Unauthorized", 401),
        ("SIP/2.0 503 Service Unavailable", 503),
        ("SIP/2.0 603 Decline", 603),
        ("INVITE sip:503@example.test SIP/2.0", 0),
        ("SIP/2.0 999 Invalid", 0),
        ("SIP/2.0 20 Invalid", 0),
        ("SIP/2.0 +200 Invalid", 0),
        ("200 OK", 0),
    ];
    for (raw, expected) in cases {
        let mut snapshot = Snapshot::default();
        let mut log = diagnostics::native_sip_log(false, "UDP", raw, Default::default());
        log.summary = "Unrelated summary".into();
        snapshot.logs.push(log);
        assert_eq!(
            view_model(&snapshot, &Filter::default()).logs[0].response_code,
            expected,
            "{raw}"
        );
    }
    let mut snapshot = Snapshot::default();
    snapshot.logs.push(diagnostics::system_log(
        "SIP/2.0 503 is event text",
        "error",
    ));
    let mut filter = Filter::default();
    filter.logs.direction = "all".into();
    assert_eq!(view_model(&snapshot, &filter).logs[0].response_code, 0);
}

fn two_accounts() -> zagsip_core::account::Accounts {
    serde_json::from_value(json!({
        "active": "a",
        "accounts": [
            {"id": "a", "name": "Lab", "server": "lab.test", "username": "1"},
            {"id": "b", "name": "Customer", "server": "pbx.test", "username": "2"}
        ]
    }))
    .unwrap()
}

fn with_accounts(value: serde_json::Value) -> Snapshot {
    let mut base = json!({
        "revision": 1, "engine": "connected", "registrationState": {"state": "registered"},
        "account": "sip:1@lab.test", "calls": [], "logs": [], "mcpEnabled": false,
        "pendingDial": false, "currentCallId": null, "logDirectory": ""
    });
    for (key, value) in value.as_object().unwrap() {
        base[key] = value.clone();
    }
    serde_json::from_value(base).unwrap()
}

#[test]
fn the_account_selector_shows_the_selection_and_any_queued_or_failed_switch() {
    let accounts = two_accounts();
    let lab = json!({"id": "a", "label": "Lab"});
    let customer = json!({"id": "b", "label": "Customer"});

    let idle = account_selector(
        &with_accounts(json!({"selectedAccount": lab, "appliedAccount": lab})),
        &accounts,
    );
    assert_eq!(idle.labels, ["Lab", "Customer"]);
    assert_eq!((idle.index, idle.status.as_str()), (0, ""));
    assert_eq!(idle.transport, "udp");

    let queued = account_selector(
        &with_accounts(
            json!({"selectedAccount": lab, "appliedAccount": lab, "queuedAccount": customer}),
        ),
        &accounts,
    );
    assert_eq!(
        (queued.index, queued.status.as_str()),
        (0, "Switches to \u{201c}Customer\u{201d} after calls end")
    );
    assert!(queued.can_cancel);

    let switching = account_selector(
        &with_accounts(
            json!({"selectedAccount": customer, "appliedAccount": null, "accountApply": {"state": "pending"}}),
        ),
        &accounts,
    );
    assert_eq!(
        (switching.index, switching.status.as_str()),
        (1, "Switching to \u{201c}Customer\u{201d}")
    );

    let failed = account_selector(
        &with_accounts(
            json!({"selectedAccount": customer, "appliedAccount": null, "accountApply": {"state": "failed", "error": "x"}}),
        ),
        &accounts,
    );
    assert_eq!(failed.status, "Switch to \u{201c}Customer\u{201d} failed");
    assert!(!failed.can_cancel);

    let offline = account_selector(
        &with_accounts(
            json!({"engine": "offline", "selectedAccount": customer, "appliedAccount": null}),
        ),
        &accounts,
    );
    assert_eq!((offline.index, offline.status.as_str()), (1, ""));

    let none = account_selector(&with_accounts(json!({"selectedAccount": null})), &accounts);
    assert_eq!(none.index, -1);
}

#[test]
fn log_and_call_timestamps_include_milliseconds_and_show_dates_when_not_from_today() {
    let mut snapshot = Snapshot::default();
    snapshot.logs = serde_json::from_value(json!([
        {"id":"last-year", "time":"2025-12-31T22:59:59.999Z", "direction":"outbound", "level":"info", "summary":"INVITE prev year", "raw":"raw 1"},
        {"id":"yesterday", "time":"2026-12-01T22:30:00.045Z", "direction":"inbound", "level":"info", "summary":"SIP/2.0 200 OK", "raw":"raw 2"},
        {"id":"today-utc-prev", "time":"2026-12-01T23:30:00.120Z", "direction":"outbound", "level":"info", "summary":"REGISTER", "raw":"raw 3"},
        {"id":"today", "time":"2026-12-02T13:03:27.512Z", "direction":"inbound", "level":"info", "summary":"SIP/2.0 200 OK", "raw":"raw 4"},
        {"id":"bad", "time":"not-a-timestamp", "direction":"outbound", "level":"info", "summary":"BAD", "raw":"raw 5"}
    ])).unwrap();
    snapshot.calls = serde_json::from_value(json!([
        {"id":"today", "peer":"sip:alice@example.test", "direction":"outgoing", "state":"ended", "startedAt":"2026-12-02T13:03:27.512Z", "muted":false},
        {"id":"yesterday", "peer":"sip:bob@example.test", "direction":"incoming", "state":"ended", "startedAt":"2026-12-01T22:30:00.045Z", "muted":false},
        {"id":"last-year", "peer":"sip:carol@example.test", "direction":"outgoing", "state":"ended", "startedAt":"2025-12-31T22:59:59.999Z", "muted":false}
    ])).unwrap();

    // Local time is 2026-12-02 14:05:00 +01:00.
    let mut filter = Filter {
        now: "2026-12-02T14:05:00+01:00".parse().unwrap(),
        selected_log: "today".into(),
        ..Default::default()
    };
    let rows = view_model(&snapshot, &filter);
    // Logs are returned newest-first.
    assert_eq!(rows.logs[0].id, "bad");
    assert_eq!((rows.logs[0].time.as_str(), rows.logs[0].full_time.as_str()), ("", ""));

    assert_eq!(rows.logs[1].id, "today");
    assert_eq!(rows.logs[1].time, "14:03:27.512");
    assert_eq!(rows.logs[1].full_time, "2026-12-02 14:03:27.512");

    // 2026-12-01T23:30:00.120Z is 2026-12-02 00:30:00.120 in +01:00 (still today locally).
    assert_eq!(rows.logs[2].id, "today-utc-prev");
    assert_eq!(rows.logs[2].time, "00:30:00.120");
    assert_eq!(rows.logs[2].full_time, "2026-12-02 00:30:00.120");

    assert_eq!(rows.logs[3].id, "yesterday");
    assert_eq!(rows.logs[3].time, "12-01 23:30:00.045");
    assert_eq!(rows.logs[3].full_time, "2026-12-01 23:30:00.045");

    assert_eq!(rows.logs[4].id, "last-year");
    assert_eq!(rows.logs[4].time, "2025-12-31 23:59:59.999");
    assert_eq!(rows.logs[4].full_time, "2025-12-31 23:59:59.999");

    assert_eq!(rows.selected_log_time, "2026-12-02 14:03:27.512");

    // Switching selection updates selected_log_time to that log's full local timestamp.
    filter.selected_log = "yesterday".into();
    assert_eq!(
        view_model(&snapshot, &filter).selected_log_time,
        "2026-12-01 23:30:00.045"
    );

    // Call history and recent calls follow the same date rule.
    assert_eq!(rows.calls[0].time, "14:03");
    assert_eq!(rows.calls[0].full_time, "2026-12-02 14:03:27");
    assert_eq!(rows.calls[0].detail, "14:03:27  |  outgoing  |  ended");

    assert_eq!(rows.calls[1].time, "12-01 23:30");
    assert_eq!(rows.calls[1].full_time, "2026-12-01 23:30:00");
    assert_eq!(rows.calls[1].detail, "12-01 23:30:00  |  incoming  |  ended");

    assert_eq!(rows.calls[2].time, "2025-12-31 23:59");
    assert_eq!(rows.calls[2].full_time, "2025-12-31 23:59:59");
    assert_eq!(rows.calls[2].detail, "2025-12-31 23:59:59  |  outgoing  |  ended");
}

#[test]
fn calls_show_signaling_transport_and_negotiated_audio_separately() {
    let id = "secure-call";
    let mut snapshot = Snapshot::default();
    let row = |snapshot: &Snapshot| view_model(snapshot, &Filter::default()).calls[0].security.clone();
    let event = |kind: &str| json!({"type":kind,"id":id,"direction":"outgoing","peeruri":"sip:p@h"});

    // Records saved before this field existed show nothing.
    let old = attention_snapshot(1, &[("old", "outgoing", "ended")]);
    assert_eq!(row(&old), "");

    snapshot.apply_event(&event("CALL_OUTGOING"));
    snapshot.calls[0].signaling_transport = Some("UDP".into());
    assert_eq!(row(&snapshot), "Signaling: UDP");
    let mut plain = snapshot.clone();
    plain.apply_event(&event("CALL_ESTABLISHED"));
    assert_eq!(row(&plain), "Signaling: UDP  |  Audio: not encrypted");

    // A required key that was never negotiated is not reported as plain audio.
    let mut required = snapshot.clone();
    let mut established = event("CALL_ESTABLISHED");
    established["srtpRequired"] = json!(true);
    required.apply_event(&established);
    assert_eq!(
        row(&required),
        "Signaling: UDP  |  Audio: encryption not negotiated"
    );

    // The key can be negotiated before or after the call is established.
    let mut key = event("CALL_MENC");
    key["param"] = json!("AES_CM_128_HMAC_SHA1_80");
    snapshot.apply_event(&key);
    snapshot.apply_event(&event("CALL_ESTABLISHED"));
    plain.apply_event(&key);
    for snapshot in [&snapshot, &plain] {
        assert_eq!(
            row(snapshot),
            "Signaling: UDP  |  Audio: SRTP (AES_CM_128_HMAC_SHA1_80)"
        );
    }
}
