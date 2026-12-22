#![cfg(feature = "embedded-engine")]
use std::sync::Arc;
use zagsip_core::{
    baresip::{EmbeddedConfig, EmbeddedFactory, EngineEvent, EngineFactory, Intent},
    model::EngineSettings,
};
#[path = "support/loopback.rs"]
mod loopback;
#[path = "support/redaction.rs"]
mod redaction;
use loopback::{embedded, header, response, wait};

static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[path = "support/srtp.rs"]
mod srtp;
#[path = "support/traversal.rs"]
mod traversal;

#[tokio::test]
async fn media_traversal_gathers_before_invite_and_carries_two_way_audio() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    for mode in ["stun", "turn", "ice"] {
        tokio::time::timeout(std::time::Duration::from_secs(12), check_traversal(mode))
            .await
            .unwrap_or_else(|_| panic!("No offer or media for {mode}"));
    }
}

#[tokio::test]
async fn failed_turn_does_not_send_an_invite_or_block_the_next_account() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    for failure in ["rejected", "unreachable"] {
        tokio::time::timeout(std::time::Duration::from_secs(12), check_traversal(failure))
            .await
            .unwrap_or_else(|_| panic!("No failure or recovery for {failure}"));
    }
}

#[tokio::test]
async fn ice_without_a_relay_offers_reflexive_or_host_candidates() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    for mode in ["ice-stun", "ice-host"] {
        tokio::time::timeout(std::time::Duration::from_secs(12), check_traversal(mode))
            .await
            .unwrap_or_else(|_| panic!("No offer for {mode}"));
    }
}

async fn check_traversal(case: &str) {
    use traversal::{socket, Endpoint, PASSWORD};
    use zagsip_core::account::AccountProfile;

    let folder = tempfile::tempdir().unwrap();
    let wav = folder.path().join("received.wav");
    let mut config = EmbeddedConfig::loopback()
        .with_loopback_media(0, &wav)
        .with_required_module("stun")
        .with_required_module("turn")
        .with_required_module("ice");
    // ICE skips loopback, so host and reflexive candidates need a real interface as base.
    let ice = case.starts_with("ice");
    if ice && case != "ice" {
        config = config.with_all_interfaces();
    }
    let factory = EmbeddedFactory::new(config);
    let (tx, mut events) = tokio::sync::mpsc::unbounded_channel();
    let engine = factory
        .start(
            EngineSettings::default(),
            Arc::new(move |event| {
                let _ = tx.send(event);
            }),
        )
        .await
        .unwrap();
    let sip = socket().await;
    let peer = socket().await;
    let mut endpoint = Endpoint::new().await;
    let server = sip.local_addr().unwrap().to_string();
    let dial = || Intent::Dial(format!("sip:peer@{server}"));
    let failure = matches!(case, "unreachable" | "rejected");
    // Reserve a loopback TCP port without listening on it.
    let unreachable = tokio::net::TcpSocket::new_v4().unwrap();
    unreachable.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let refused = unreachable.local_addr().unwrap().to_string();
    // macOS ignores a connection to a bound port without a listener. Free it to get a refusal.
    #[cfg(target_os = "macos")]
    drop(unreachable);
    let profile = AccountProfile {
        server: server.clone(),
        username: "dut".into(),
        register_account: false,
        media_traversal: if failure {
            "turn"
        } else if ice {
            "ice"
        } else {
            case
        }
        .into(),
        ice_server_kind: if case == "ice" { "turn" } else { "stun" }.into(),
        traversal_server: if case == "unreachable" {
            refused
        } else if case == "ice-host" {
            String::new()
        } else {
            endpoint.addr()
        },
        traversal_transport: if case == "unreachable" { "tcp" } else { "udp" }.into(),
        traversal_username: "relay".into(),
        ..Default::default()
    };
    engine
        .execute(Intent::ApplyAccount {
            profile,
            password: String::new(),
            traversal_password: if case == "rejected" {
                "wrong-relay-only"
            } else {
                PASSWORD
            }
            .into(),
        })
        .await
        .unwrap();
    engine.execute(dial()).await.unwrap();

    let mut bytes = [0; 8192];
    let mut closed = false;
    let (n, dut) = loop {
        tokio::select! {
            () = endpoint.respond(&peer), if !closed => {}
            packet = sip.recv_from(&mut bytes) => break packet.unwrap(),
            event = events.recv() => {
                match event.unwrap() {
                    EngineEvent::Message(event) if event["type"] == "CALL_CLOSED" => {
                        assert!(failure && !closed, "Unexpected close during {case}");
                        assert!(!event.to_string().contains("wrong-relay-only"));
                        assert_eq!(endpoint.rejected, case == "rejected");
                        closed = true;
                        engine.execute(Intent::ApplyAccount {
                            profile: AccountProfile {
                                server: server.clone(),
                                username: "direct".into(),
                                register_account: false,
                                ..Default::default()
                            },
                            password: String::new(),
                            traversal_password: String::new(),
                        }).await.unwrap();
                        engine.execute(dial()).await.unwrap();
                    }
                    EngineEvent::Log(log) => {
                        let raw = log.redacted_raw().expect("Unredacted log in native queue");
                        assert!(!raw.contains(PASSWORD) && !raw.contains("wrong-relay-only"));
                    }
                    _ => {}
                }
            }
        }
    };
    let offer = std::str::from_utf8(&bytes[..n]).unwrap();
    assert!(offer.starts_with("INVITE "));
    assert!(!offer.contains(PASSWORD) && !offer.contains("wrong-relay-only"));
    assert_eq!(closed, failure);
    let port = offer
        .lines()
        .find_map(|line| line.strip_prefix("m=audio "))
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap()
        .parse::<u16>()
        .unwrap();
    assert_eq!(offer.contains("a=candidate:"), ice);
    let candidates: Vec<&str> = offer
        .lines()
        .filter(|line| line.starts_with("a=candidate:"))
        .collect();
    let allocated = |line: &&str| {
        line.split_whitespace()
            .nth(5)
            .and_then(|p| p.parse().ok())
            .is_some_and(|p| endpoint.has_port(p))
    };
    if case == "ice-stun" {
        assert!(
            candidates
                .iter()
                .any(|line| line.contains(" typ srflx") && allocated(line)),
            "No reflexive candidate from the STUN server: {candidates:?}"
        );
        assert!(!offer.contains(" typ relay"));
    } else if case == "ice-host" {
        assert!(candidates.iter().all(|line| line.contains(" typ host")));
        assert!(!endpoint.has_port(port));
    } else if case == "ice" {
        assert!(offer.contains("a=ice-ufrag:") && offer.contains("a=ice-pwd:"));
        assert!(offer.lines().any(|line| {
            line.starts_with("a=candidate:")
                && line.contains(" typ relay")
                && line
                    .split_whitespace()
                    .nth(5)
                    .and_then(|p| p.parse().ok())
                    .is_some_and(|p| endpoint.has_port(p))
        }));
    } else {
        assert_eq!(endpoint.has_port(port), !failure);
    }
    if failure || ice {
        if failure {
            assert!(header(offer, "From").contains("sip:direct@"));
        }
        sip.send_to(response(offer, "486 Busy Here", "").as_bytes(), dut)
            .await
            .unwrap();
    } else {
        let media_port = peer.local_addr().unwrap().port();
        let sdp = format!("v=0\r\no=peer 1 1 IN IP4 127.0.0.1\r\ns=loopback\r\nc=IN IP4 127.0.0.1\r\nt=0 0\r\nm=audio {media_port} RTP/AVP 0\r\na=rtpmap:0 PCMU/8000\r\na=sendrecv\r\n");
        let answer = response(
            offer,
            "200 OK",
            &format!("Contact: <sip:peer@{server}>\r\nContent-Type: application/sdp\r\n"),
        )
        .replace(
            "Content-Length: 0",
            &format!("Content-Length: {}", sdp.len()),
        ) + &sdp;
        sip.send_to(answer.as_bytes(), dut).await.unwrap();
        endpoint.echo(&peer, port, case == "turn").await;
        engine.execute(Intent::Hangup(None)).await.unwrap();
        loop {
            let (n, from) = sip.recv_from(&mut bytes).await.unwrap();
            let request = std::str::from_utf8(&bytes[..n]).unwrap();
            if request.starts_with("BYE ") {
                sip.send_to(response(request, "200 OK", "").as_bytes(), from)
                    .await
                    .unwrap();
                break;
            }
        }
    }
    factory.shutdown().await;
    if matches!(case, "stun" | "turn") {
        let wave = std::fs::read(wav).unwrap();
        let start = wave.windows(4).position(|w| w == b"data").unwrap() + 8;
        assert!(
            wave[start..]
                .chunks_exact(2)
                .filter(|s| i16::from_le_bytes([s[0], s[1]]).unsigned_abs() > 100)
                .count()
                > 1000,
            "{case} inbound audio was silent"
        );
    }
}

#[cfg(feature = "test-fixture")]
async fn shutdown_survives_failed_native_queue(explicit: bool) {
    use std::time::{Duration, Instant};
    use zagsip_core::baresip::{EngineError, NativeFaults};
    let factory = EmbeddedFactory::new(EmbeddedConfig::loopback().with_faults(NativeFaults {
        reject_queue: true,
        // Safety net for the red regression: shutdown must finish before this
        // independent unexpected exit, rather than hanging the test process.
        exit_after: Some(Duration::from_secs(2)),
    }));
    let (tx, mut events) = tokio::sync::mpsc::unbounded_channel();
    let engine = factory
        .start(
            EngineSettings::default(),
            Arc::new(move |event| {
                let _ = tx.send(event);
            }),
        )
        .await
        .unwrap();
    assert!(
        matches!(
            engine.execute(Intent::RegistrationInfo).await,
            Err(EngineError::Rejected(_))
        ),
        "The fault must reach the real native queue boundary"
    );
    let start = Instant::now();
    if explicit {
        engine.execute(Intent::Stop).await.unwrap();
        assert!(matches!(
            engine.execute(Intent::RegistrationInfo).await,
            Err(EngineError::Disconnected)
        ));
        factory.shutdown().await;
        assert!(engine.is_closed());
        assert!(matches!(
            engine.execute(Intent::RegistrationInfo).await,
            Err(EngineError::Disconnected)
        ));
    }
    drop(engine);
    drop(factory);
    let elapsed = start.elapsed();
    let stopped = std::iter::from_fn(|| events.try_recv().ok())
        .any(|event| matches!(event, EngineEvent::Stopped(_)));
    // Successful acquisition after either shutdown path also establishes that
    // the first native context was released, rather than detached and leaked.
    let next = EmbeddedFactory::new(EmbeddedConfig::loopback());
    next.start(EngineSettings::default(), Arc::new(|_| {}))
        .await
        .unwrap();
    next.shutdown().await;
    assert!(
        elapsed < Duration::from_secs(1),
        "Shutdown relied on the fallback loop exit: {elapsed:?}"
    );
    assert!(
        !stopped,
        "Explicit shutdown must not report an unexpected loop exit"
    );
}

#[cfg(feature = "test-fixture")]
#[tokio::test]
async fn async_shutdown_survives_failed_native_queue() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    shutdown_survives_failed_native_queue(true).await;
}

#[cfg(feature = "test-fixture")]
#[tokio::test]
async fn drop_shutdown_survives_failed_native_queue() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    shutdown_survives_failed_native_queue(false).await;
}

#[tokio::test]
async fn embedded_engine_dispatches_and_reconnects_without_a_second_initialization() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let failed = EmbeddedFactory::new(
        EmbeddedConfig::loopback().with_required_module("zagsip_missing_module"),
    );
    assert!(failed
        .start(EngineSettings::default(), Arc::new(|_| {}))
        .await
        .is_err());
    let factory = EmbeddedFactory::new(EmbeddedConfig::loopback());
    let engine = factory
        .start(EngineSettings::default(), Arc::new(|_| {}))
        .await
        .unwrap();
    assert!(
        !engine
            .execute(Intent::RegistrationInfo)
            .await
            .unwrap()
            .registered
    );
    let other = EmbeddedFactory::new(EmbeddedConfig::loopback());
    assert!(other
        .start(EngineSettings::default(), Arc::new(|_| {}))
        .await
        .is_err());
    engine.execute(Intent::Disconnect).await.unwrap();
    let reconnected = factory
        .start(EngineSettings::default(), Arc::new(|_| {}))
        .await
        .unwrap();
    assert!(!reconnected.is_closed());
    engine
        .execute(Intent::ApplyAccount {
            profile: zagsip_core::account::AccountProfile {
                server: "127.0.0.1:9".into(),
                username: "synthetic".into(),
                transport: "udp".into(),
                ..Default::default()
            },
            password: "local-only".into(),
            traversal_password: String::new(),
        })
        .await
        .unwrap();
    let blocked = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let observed = blocked.clone();
    factory.start(EngineSettings::default(), Arc::new(move |event| {
        if matches!(event, zagsip_core::baresip::EngineEvent::Log(ref log)
            if log.redacted_raw().is_some_and(|raw| raw.starts_with("INVITE ")))
        {
            observed.store(true, std::sync::atomic::Ordering::Release);
            std::thread::sleep(std::time::Duration::from_millis(300));
        }
    })).await.unwrap();
    tokio::time::timeout(
        std::time::Duration::from_millis(150),
        engine.execute(Intent::Dial("sip:peer@127.0.0.1:9".into())),
    )
    .await
    .expect("A slow event consumer must not block the native engine queue")
    .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while !blocked.load(std::sync::atomic::Ordering::Acquire) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let mut queries = tokio::task::JoinSet::new();
    for _ in 0..256 {
        let engine = engine.clone();
        queries.spawn(async move { engine.execute(Intent::RegistrationInfo).await });
    }
    factory.shutdown().await;
    while let Some(result) = queries.join_next().await {
        assert!(matches!(
            result.unwrap(),
            Ok(_)
                | Err(zagsip_core::baresip::EngineError::Disconnected)
                | Err(zagsip_core::baresip::EngineError::Rejected(_))
        ));
    }
    assert!(engine.is_closed());
    assert!(matches!(
        engine.execute(Intent::RegistrationInfo).await,
        Err(zagsip_core::baresip::EngineError::Disconnected)
    ));
}

#[tokio::test]
async fn retiring_an_account_releases_live_call_priority() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let socket = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let address = socket.local_addr().unwrap();
    let factory = EmbeddedFactory::new(EmbeddedConfig::loopback());
    let engine = factory
        .start(EngineSettings::default(), Arc::new(|_| {}))
        .await
        .unwrap();
    let account = |name: &str| Intent::ApplyAccount {
        profile: zagsip_core::account::AccountProfile {
            server: address.to_string(),
            username: name.into(),
            transport: "udp".into(),
            ..Default::default()
        },
        password: String::new(),
        traversal_password: String::new(),
    };
    for retire in [Intent::Disconnect, account("replacement")] {
        engine.execute(account("dut")).await.unwrap();
        engine
            .execute(Intent::Dial(format!("sip:peer@{address}")))
            .await
            .unwrap();
        assert_eq!(factory.prioritized_call_count().await, 1);
        engine.execute(retire).await.unwrap();
        assert_eq!(factory.prioritized_call_count().await, 0);
    }
    factory.shutdown().await;
}

#[tokio::test]
async fn incoming_native_event_redacts_peer_password_without_changing_call_id() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let port = std::net::UdpSocket::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let folder = tempfile::tempdir().unwrap();
    let factory = EmbeddedFactory::new(
        EmbeddedConfig::loopback().with_loopback_media(port, &folder.path().join("received.wav")),
    );
    let (tx, mut events) = tokio::sync::mpsc::unbounded_channel();
    let engine = factory
        .start(
            EngineSettings::default(),
            Arc::new(move |event| {
                let _ = tx.send(event);
            }),
        )
        .await
        .unwrap();
    engine
        .execute(Intent::ApplyAccount {
            profile: zagsip_core::account::AccountProfile {
                server: format!("127.0.0.1:{port}"),
                username: "dut".into(),
                transport: "udp".into(),
                ..Default::default()
            },
            password: "synthetic-only".into(),
            traversal_password: String::new(),
        })
        .await
        .unwrap();
    let socket = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let from = socket.local_addr().unwrap();
    // Call-ID is opaque, even when its bytes happen to resemble a credential URI.
    let id = "sip:opaque:keep-me@loopback";
    let packet = format!("INVITE sip:dut@127.0.0.1:{port} SIP/2.0\r\nVia: SIP/2.0/UDP {from};branch=z9hG4bK-redaction;rport\r\nFrom: <sip:alice:peer-secret@{from}>;tag=redaction\r\nTo: <sip:dut@127.0.0.1:{port}>\r\nCall-ID: {id}\r\nCSeq: 1 INVITE\r\nContact: <sip:alice@{from}>\r\nMax-Forwards: 70\r\nContent-Length: 0\r\n\r\n");
    socket
        .send_to(packet.as_bytes(), ("127.0.0.1", port))
        .await
        .unwrap();
    let observed = tokio::time::timeout(std::time::Duration::from_secs(3), async {
        let mut incoming = None;
        let mut invite = None;
        let mut response = None;
        while incoming.is_none() || invite.is_none() || response.is_none() {
            match events.recv().await.expect("Native event stream closed") {
                EngineEvent::Message(event) if event["type"] == "CALL_INCOMING" => {
                    incoming = Some(event);
                }
                EngineEvent::Log(log) => {
                    let raw = log.redacted_raw().expect("Unredacted log in native queue");
                    if !raw.contains("z9hG4bK-redaction") {
                        continue;
                    }
                    if raw.starts_with("INVITE ") {
                        assert!(!raw.contains("peer-secret"));
                        invite = Some(log.into_redacted());
                    } else if raw.starts_with("SIP/2.0 100 ") || raw.starts_with("SIP/2.0 180 ") {
                        response = Some(log.into_redacted());
                    }
                }
                _ => {}
            }
        }
        (incoming.unwrap(), invite.unwrap(), response.unwrap())
    })
    .await;
    let now = chrono::Utc::now().timestamp_micros();
    factory.shutdown().await;
    let (event, invite, response) =
        observed.expect("Expected the incoming call, its INVITE and a provisional response");
    let dut = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    for (log, direction, source, destination) in [
        (invite, "inbound", from, dut),
        (response, "outbound", dut, from),
    ] {
        assert_eq!(log.direction, direction);
        assert_eq!(log.call_id.as_deref(), event["id"].as_str());
        assert_eq!(log.transport.as_deref(), Some("UDP"));
        assert_eq!(log.capture.source, Some(source));
        assert_eq!(log.capture.destination, Some(destination));
        let captured = log.capture.captured_at_us.expect("Missing capture time");
        assert!(captured.abs_diff(now) < 5_000_000);
    }
    assert_eq!(event["id"], id);
    assert_eq!(event["peeruri"], format!("sip:alice:[REDACTED]@{from}"));
}

async fn invite_status(
    socket: &tokio::net::UdpSocket,
    peer: std::net::SocketAddr,
    user: &str,
    id: &str,
) -> u16 {
    let from = socket.local_addr().unwrap();
    let target = format!("sip:{user}@{peer}");
    let packet = format!(
        "INVITE {target} SIP/2.0\r\n\
             Via: SIP/2.0/UDP {from};branch=z9hG4bK-{id};rport\r\n\
             From: <sip:caller@{from}>;tag={id}\r\nTo: <{target}>\r\n\
             Call-ID: {id}\r\nCSeq: 1 INVITE\r\nContact: <sip:caller@{from}>\r\n\
             Max-Forwards: 70\r\nContent-Length: 0\r\n\r\n"
    );
    socket.send_to(packet.as_bytes(), peer).await.unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        let mut buf = [0; 8192];
        loop {
            let (len, _) = socket.recv_from(&mut buf).await.unwrap();
            let reply = String::from_utf8_lossy(&buf[..len]);
            if reply.starts_with("SIP/2.0 ")
                && header(&reply, "Call-ID") == id
                && !reply.starts_with("SIP/2.0 100 ")
            {
                return reply.split_whitespace().nth(1).unwrap().parse().unwrap();
            }
        }
    })
    .await
    .expect("Expected a SIP response to the INVITE")
}

#[tokio::test]
async fn unmatched_destinations_ring_only_while_registered() {
    use std::time::Duration;
    use tokio::{net::UdpSocket, time::timeout};
    use zagsip_core::{
        account,
        registration::Registration,
        runtime::{Caller, Command},
    };

    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let folder = tempfile::tempdir().unwrap();
    let input = serde_json::from_value(serde_json::json!({
        "server": socket.local_addr().unwrap().to_string(), "username": "dut",
        "displayName": "Test Desk", "password": "loopback-only"
    }))
    .unwrap();
    account::create(folder.path(), input).unwrap();
    let runtime = embedded(folder.path(), EmbeddedConfig::loopback()).await;
    runtime
        .execute(Command::Connect(Default::default()), Caller::Desktop)
        .await
        .unwrap();
    account::forget_password(folder.path());
    let mut buf = [0; 8192];
    let (len, peer) = timeout(Duration::from_secs(3), socket.recv_from(&mut buf))
        .await
        .unwrap()
        .unwrap();
    let register = String::from_utf8_lossy(&buf[..len]);
    let contact = header(&register, "Contact");
    assert!(contact.contains("sip:dut@"));
    assert!(header(&register, "From").contains("Test Desk"));
    assert_eq!(
        invite_status(&socket, peer, "+12025550123", "early").await,
        404
    );
    let ok = response(&register, "200 OK", &format!("Contact: {contact}\r\n"));
    socket.send_to(ok.as_bytes(), peer).await.unwrap();
    wait(&runtime, |s| {
        matches!(s.registration, Registration::Registered { .. })
    })
    .await;

    for (user, id) in [("+12025550123", "public"), ("4321", "extension")] {
        assert_eq!(invite_status(&socket, peer, user, id).await, 180, "{user}");
        wait(&runtime, |s| {
            s.calls.iter().any(|c| {
                c.id == id
                    && c.direction == "incoming"
                    && c.state == "ringing"
                    && c.account == s.applied_account
            })
        })
        .await;
        runtime
            .execute(
                Command::Hangup {
                    call_id: Some(id.into()),
                },
                Caller::Desktop,
            )
            .await
            .unwrap();
        wait(&runtime, |s| {
            s.calls.iter().any(|c| c.id == id && c.state == "ended")
        })
        .await;
    }
    runtime
        .execute(Command::Disconnect, Caller::Desktop)
        .await
        .unwrap();
    let after_disconnect = invite_status(&socket, peer, "+12025550123", "offline").await;
    runtime.shutdown().await;
    assert_eq!(after_disconnect, 404);
}

#[tokio::test]
async fn native_invite_redacts_credentials_once_before_every_sink() {
    use zagsip_core::{
        account,
        runtime::{Caller, Command},
    };

    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let socket = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let from = socket.local_addr().unwrap().to_string();
    let folder = tempfile::tempdir().unwrap();
    let input = serde_json::from_value(serde_json::json!({
        "server": from, "username": "dut", "password": "synthetic-only"
    }))
    .unwrap();
    account::create(folder.path(), input).unwrap();
    let runtime = embedded(folder.path(), EmbeddedConfig::loopback()).await;
    runtime
        .execute(Command::Connect(Default::default()), Caller::Desktop)
        .await
        .unwrap();
    let mut buffer = [0; 65536];
    let (_, peer) = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        socket.recv_from(&mut buffer),
    )
    .await
    .unwrap()
    .unwrap();
    let invite = redaction::invite(&format!("INVITE sip:dut@{peer} SIP/2.0"), &from);
    socket.send_to(invite.as_bytes(), peer).await.unwrap();
    wait(&runtime, |s| {
        s.logs.iter().any(|log| {
            log.call_id.as_deref() == Some(redaction::ID) && log.raw.starts_with("INVITE ")
        })
    })
    .await;
    redaction::check_sinks(&runtime, folder.path()).await;
}

#[tokio::test]
async fn passwordless_account_dials_with_its_identity_without_registering() {
    use std::time::Duration;
    use zagsip_core::{
        account,
        registration::Registration,
        runtime::{Caller, Command, Runtime},
    };

    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let socket = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let address = socket.local_addr().unwrap();
    let folder = tempfile::tempdir().unwrap();
    let input = serde_json::from_value(serde_json::json!({
        "server": address.to_string(), "username": "direct", "registerAccount": false
    }))
    .unwrap();
    account::create(folder.path(), input).unwrap();
    let runtime = Runtime::new_with_factory(
        folder.path().into(),
        |_| {},
        Arc::new(EmbeddedFactory::new(EmbeddedConfig::loopback())),
    )
    .await
    .unwrap();
    runtime
        .execute(Command::Connect(Default::default()), Caller::Desktop)
        .await
        .unwrap();
    runtime
        .execute(Command::Register, Caller::Desktop)
        .await
        .unwrap();
    assert_eq!(runtime.snapshot().registration, Registration::Disabled);
    runtime
        .execute(
            Command::Dial {
                target: format!("sip:peer@{address}"),
                account_id: None,
            },
            Caller::Desktop,
        )
        .await
        .unwrap();
    let mut buffer = [0; 65536];
    let (len, peer) = tokio::time::timeout(Duration::from_secs(5), socket.recv_from(&mut buffer))
        .await
        .unwrap()
        .unwrap();
    let first = String::from_utf8_lossy(&buffer[..len]);
    assert!(first.starts_with("INVITE "), "{first}");
    let id = header(&first, "Call-ID");
    assert!(!id.is_empty());
    wait(&runtime, |s| {
        s.calls.iter().any(|call| call.id == id)
            && s.logs.iter().any(|log| log.call_id.as_deref() == Some(id))
    })
    .await;
    let zagsip_core::runtime::Outcome::Logs(messages) = runtime
        .execute(
            Command::CallMessages { call_id: id.into() },
            Caller::Desktop,
        )
        .await
        .unwrap()
    else {
        panic!("Expected capture")
    };
    assert!(messages[0].raw.starts_with("INVITE "));
    assert!(first
        .lines()
        .any(|line| line.starts_with("From:") && line.contains(&format!("sip:direct@{address}"))));
    assert_eq!(
        invite_status(&socket, peer, "other", "direct-mismatch").await,
        404
    );
    runtime.shutdown().await;
}

#[tokio::test]
async fn registration_retries_minimum_and_reports_the_negotiated_expiry() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    check_registration_expiry(None, 300).await;
    check_registration_expiry(Some(120), 120).await;
}

async fn check_registration_expiry(configured: Option<u32>, requested: u32) {
    use serde_json::json;
    use std::time::Duration;
    use tokio::net::UdpSocket;
    use zagsip_core::{
        account,
        registration::Registration,
        runtime::{Caller, Command},
    };
    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let folder = tempfile::tempdir().unwrap();
    let mut input: account::AccountInput = serde_json::from_value(json!({
        "server":socket.local_addr().unwrap().to_string(), "username":"desk",
        "password":"loopback-only"
    }))
    .unwrap();
    if let Some(seconds) = configured {
        input.profile.registration_expiry_seconds = seconds;
    }
    account::create(folder.path(), input).unwrap();
    let runtime = embedded(folder.path(), EmbeddedConfig::loopback()).await;
    runtime
        .execute(Command::Connect(Default::default()), Caller::Desktop)
        .await
        .unwrap();

    let mut bytes = [0; 65536];
    for expected in [requested, 600] {
        let (len, peer) =
            tokio::time::timeout(Duration::from_secs(5), socket.recv_from(&mut bytes))
                .await
                .unwrap()
                .unwrap();
        let request = String::from_utf8_lossy(&bytes[..len]);
        assert!(request.starts_with("REGISTER "));
        let contact = header(&request, "Contact");
        assert!(contact
            .split(';')
            .any(|p| p == format!("expires={expected}")));
        let reply = if expected == requested {
            response(&request, "423 Interval Too Brief", "Min-Expires: 600\r\n")
        } else {
            let contact = contact.replace(";expires=600", ";expires=480");
            response(&request, "200 OK", &format!("Contact: {contact}\r\n"))
        };
        socket.send_to(reply.as_bytes(), peer).await.unwrap();
    }
    wait(&runtime, |s| {
        matches!(
            s.registration,
            Registration::Registered {
                effective_expiry_seconds: Some(480)
            }
        )
    })
    .await;
    runtime
        .execute(Command::Register, Caller::Desktop)
        .await
        .unwrap();
    loop {
        let (len, peer) =
            tokio::time::timeout(Duration::from_secs(5), socket.recv_from(&mut bytes))
                .await
                .unwrap()
                .unwrap();
        let request = String::from_utf8_lossy(&bytes[..len]);
        assert!(request.starts_with("REGISTER "));
        let contact = header(&request, "Contact");
        if contact.split(';').any(|p| p == "expires=0") {
            socket
                .send_to(response(&request, "200 OK", "").as_bytes(), peer)
                .await
                .unwrap();
            continue;
        }
        assert!(contact
            .split(';')
            .any(|p| p == format!("expires={requested}")));
        socket
            .send_to(
                response(&request, "423 Interval Too Brief", "").as_bytes(),
                peer,
            )
            .await
            .unwrap();
        break;
    }
    wait(
        &runtime,
        |s| matches!(&s.registration, Registration::Failed { reason } if reason.contains("423")),
    )
    .await;
    runtime.shutdown().await;
    account::forget_password(folder.path());
}

#[tokio::test]
async fn digest_challenge_stays_visible_and_credentials_are_redacted_in_the_trace() {
    use serde_json::json;
    use std::time::Duration;
    use tokio::net::UdpSocket;
    use zagsip_core::{
        account,
        registration::Registration,
        runtime::{Caller, Command},
    };
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let folder = tempfile::tempdir().unwrap();
    let input = serde_json::from_value(json!({
        "server":socket.local_addr().unwrap().to_string(), "username":"digest",
        "password":"loopback-digest-secret"
    }))
    .unwrap();
    account::create(folder.path(), input).unwrap();
    let runtime = embedded(folder.path(), EmbeddedConfig::loopback()).await;
    runtime
        .execute(Command::Connect(Default::default()), Caller::Desktop)
        .await
        .unwrap();

    let challenge = r#"WWW-Authenticate: Digest realm="loopback", nonce="public-nonce", algorithm=MD5, qop="auth""#;
    let mut bytes = [0; 65536];
    let (len, peer) = tokio::time::timeout(Duration::from_secs(5), socket.recv_from(&mut bytes))
        .await
        .unwrap()
        .unwrap();
    let request = String::from_utf8_lossy(&bytes[..len]).into_owned();
    assert!(request.starts_with("REGISTER "));
    assert_eq!(header(&request, "Authorization"), "");
    let reply = response(&request, "401 Unauthorized", &format!("{challenge}\r\n"));
    socket.send_to(reply.as_bytes(), peer).await.unwrap();

    let (len, peer) = tokio::time::timeout(Duration::from_secs(5), socket.recv_from(&mut bytes))
        .await
        .unwrap()
        .unwrap();
    let request = String::from_utf8_lossy(&bytes[..len]).into_owned();
    assert!(request.starts_with("REGISTER "));
    // The credential values libre actually put on the wire.
    let wire = |key: &str| {
        header(&request, "Authorization")
            .split(',')
            .find_map(|param| {
                let (name, value) = param.split_once('=')?;
                name.trim()
                    .rsplit(' ')
                    .next()?
                    .eq_ignore_ascii_case(key)
                    .then(|| value.trim().trim_matches('"').to_owned())
            })
            .unwrap_or_else(|| panic!("No {key} in {request}"))
    };
    let (wire_response, wire_cnonce) = (wire("response"), wire("cnonce"));
    assert!(wire_response.len() >= 32 && !wire_cnonce.is_empty());
    let contact = header(&request, "Contact");
    let reply = response(&request, "200 OK", &format!("Contact: {contact}\r\n"));
    socket.send_to(reply.as_bytes(), peer).await.unwrap();
    wait(&runtime, |s| {
        matches!(s.registration, Registration::Registered { .. })
            && s.logs
                .iter()
                .any(|l| l.raw.starts_with("REGISTER ") && l.raw.contains("Authorization:"))
    })
    .await;

    let snapshot = runtime.snapshot();
    assert!(snapshot
        .logs
        .iter()
        .any(|l| l.raw.starts_with("SIP/2.0 401 ") && l.raw.contains(challenge)));
    let logged = snapshot
        .logs
        .iter()
        .find(|l| l.raw.starts_with("REGISTER ") && l.raw.contains("Authorization:"))
        .unwrap();
    let authorization = header(&logged.raw, "Authorization");
    for visible in [
        r#"username="digest""#,
        r#"realm="loopback""#,
        r#"nonce="public-nonce""#,
        r#"response="[REDACTED]""#,
        r#"cnonce="[REDACTED]""#,
    ] {
        assert!(authorization.contains(visible), "{authorization}");
    }
    let state = serde_json::to_string(&snapshot).unwrap();
    let disk = std::fs::read_to_string(folder.path().join("logs/sip.jsonl")).unwrap();
    for secret in [&wire_response, &wire_cnonce, "loopback-digest-secret"] {
        assert!(
            !state.contains(secret) && !disk.contains(secret),
            "{secret} leaked"
        );
    }
    runtime.shutdown().await;
    account::forget_password(folder.path());
}

/// A connected account with an SRTP policy, using synthetic audio and no registration.
async fn srtp_runtime(
    folder: &std::path::Path,
    policy: &str,
    traversal: &str,
    server: &str,
    port: u16,
) -> Arc<zagsip_core::runtime::Runtime> {
    use zagsip_core::runtime::{Caller, Command};
    let input = serde_json::from_value(serde_json::json!({
        "server": server, "username": "dut", "password": "synthetic-only",
        "registerAccount": false, "mediaEncryption": policy, "mediaTraversal": traversal
    }))
    .unwrap();
    zagsip_core::account::create(folder, input).unwrap();
    let mut config = EmbeddedConfig::loopback()
        .with_loopback_media(port, &folder.join("received.wav"))
        .with_required_module("srtp");
    if traversal == "ice" {
        // ICE skips loopback, so it needs a real interface to gather from.
        config = config.with_required_module("ice").with_all_interfaces();
    }
    let runtime = embedded(folder, config).await;
    runtime
        .execute(Command::Connect(Default::default()), Caller::Desktop)
        .await
        .unwrap();
    runtime
}

/// No key may reach the snapshot or the disk; the rest of the crypto line stays readable.
fn assert_no_srtp_key(folder: &std::path::Path, snapshot: &str, raws: &[String]) {
    let keys: Vec<&str> = raws
        .iter()
        .filter_map(|raw| srtp::crypto(raw))
        .map(|line| line.split("inline:").nth(1).unwrap())
        .map(|key| key.split(['|', ' ']).next().unwrap())
        .collect();
    assert!(!keys.is_empty());
    let mut stored = vec![snapshot.to_owned()];
    for file in ["logs/sip.jsonl", "captures.db"] {
        let bytes = std::fs::read(folder.join(file)).unwrap();
        stored.push(String::from_utf8_lossy(&bytes).into_owned());
    }
    for text in &stored {
        for key in &keys {
            assert!(key.len() > 20 && !text.contains(key), "Leaked SRTP key");
        }
    }
    assert!(snapshot.contains(&format!("{} inline:[REDACTED]", srtp::SUITE)));
}

#[tokio::test]
async fn srtp_policy_decides_the_offer_and_the_call_reports_what_was_negotiated() {
    use srtp::{Answer, Peer, ENCRYPTED, PLAIN, SUITE};
    use zagsip_core::{
        model::MediaSecurity,
        runtime::{Caller, Command},
    };
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let encrypted = MediaSecurity::Srtp {
        suite: SUITE.into(),
    };
    for (policy, answer, profile, security) in [
        ("off", Answer::Plain, "RTP/AVP", MediaSecurity::Unencrypted),
        ("optional", Answer::Encrypted, "RTP/AVP", encrypted.clone()),
        ("optional", Answer::NoKey, "RTP/AVP", MediaSecurity::Unencrypted),
        ("required", Answer::Encrypted, "RTP/SAVP", encrypted.clone()),
    ] {
        let case = format!("{policy} {answer:?}");
        let folder = tempfile::tempdir().unwrap();
        let peer = Peer::new(answer).await;
        let runtime = srtp_runtime(folder.path(), policy, "off", &peer.address, 0).await;
        let dial = Command::Dial {
            target: format!("sip:peer@{}", peer.address),
            account_id: None,
        };
        runtime.execute(dial, Caller::Desktop).await.unwrap();
        wait(&runtime, |s| s.calls.iter().any(|c| c.state == "active")).await;
        peer.wait("media", |s| s.media.len() > 50).await;
        let size = if security == encrypted { ENCRYPTED } else { PLAIN };
        {
            let seen = peer.seen.lock().unwrap();
            assert_eq!(srtp::proto(&seen.offers[0]), profile, "{case}");
            assert_eq!(srtp::crypto(&seen.offers[0]).is_some(), policy != "off", "{case}");
            assert!(seen.media.iter().all(|n| *n == size), "{case}: {:?}", seen.media);
        }
        let call = runtime.snapshot().calls[0].clone();
        assert_eq!(call.media_security, Some(security.clone()), "{case}");
        assert_eq!(call.signaling_transport.as_deref(), Some("UDP"), "{case}");
        if security == encrypted {
            // Hold and resume renegotiate the session. Neither may fall back to plain RTP.
            for (held, state) in [(true, "held"), (false, "active")] {
                let offers = peer.seen.lock().unwrap().offers.len();
                let hold = Command::Hold {
                    call_id: None,
                    held,
                };
                runtime.execute(hold, Caller::Desktop).await.unwrap();
                peer.wait("a re-INVITE", |s| s.offers.len() > offers).await;
                wait(&runtime, |s| s.calls[0].state == state).await;
            }
            let before = peer.seen.lock().unwrap().media.len();
            peer.wait("media after resuming", |s| s.media.len() > before + 50)
                .await;
            let seen = peer.seen.lock().unwrap();
            assert!(seen.offers.iter().all(|o| srtp::crypto(o).is_some()
                && srtp::proto(o) == profile));
            assert!(seen.media.iter().all(|n| *n == size), "{case}: {:?}", seen.media);
            drop(seen);
            assert_eq!(runtime.snapshot().calls[0].media_security, Some(security));
        }
        let hangup = Command::Hangup { call_id: None };
        runtime.execute(hangup, Caller::Desktop).await.unwrap();
        wait(&runtime, |s| s.calls[0].state == "ended").await;
        let snapshot = serde_json::to_string(&runtime.snapshot()).unwrap();
        runtime.shutdown().await;
        if policy != "off" {
            let offers = peer.seen.lock().unwrap().offers.clone();
            assert_no_srtp_key(folder.path(), &snapshot, &offers);
        }
        // The peer echoes the engine's packets, so audible output proves they decrypted.
        let wave = std::fs::read(folder.path().join("received.wav")).unwrap();
        let start = wave.windows(4).position(|w| w == b"data").unwrap() + 8;
        let loud = wave[start..]
            .chunks_exact(2)
            .filter(|s| i16::from_le_bytes([s[0], s[1]]).unsigned_abs() > 100)
            .count();
        assert!(loud > 1000, "{case}: inbound audio was silent");
    }
}

#[tokio::test]
async fn required_srtp_ends_the_call_without_sending_plain_audio() {
    use srtp::{Answer, Peer};
    use zagsip_core::runtime::{Caller, Command};
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    for (answer, traversal) in [
        (Answer::NoKey, "off"),
        (Answer::ShortKey, "off"),
        (Answer::Plain, "off"),
        (Answer::Refused, "off"),
        // ICE may still be connecting, so the call gets 10 seconds to negotiate a key.
        // Nothing may be sent meanwhile.
        (Answer::NoKey, "ice"),
    ] {
        let folder = tempfile::tempdir().unwrap();
        let peer = Peer::new(answer).await;
        let runtime = srtp_runtime(folder.path(), "required", traversal, &peer.address, 0).await;
        let dial = Command::Dial {
            target: format!("sip:peer@{}", peer.address),
            account_id: None,
        };
        runtime.execute(dial, Caller::Desktop).await.unwrap();
        if traversal == "ice" {
            wait(&runtime, |s| s.calls.iter().any(|c| c.state == "active")).await;
            tokio::time::sleep(std::time::Duration::from_secs(3)).await;
        }
        wait(&runtime, |s| s.calls.iter().any(|c| c.state == "ended")).await;
        if answer != Answer::Refused {
            peer.wait("a BYE", |s| s.byes > 0).await;
        }
        // Late packets would arrive now.
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        let call = runtime.snapshot().calls[0].clone();
        runtime.shutdown().await;
        let reason = call.reason.unwrap_or_default();
        assert!(reason.contains("requires SRTP"), "{answer:?}: {reason}");
        assert_eq!(call.media_security, None, "{answer:?}");
        assert_eq!(peer.seen.lock().unwrap().media, [0usize; 0], "{answer:?}");
    }
}

#[tokio::test]
async fn incoming_calls_follow_the_srtp_policy() {
    use srtp::{Answer, Peer, ENCRYPTED, KEY, PLAIN, SUITE};
    use zagsip_core::{
        model::MediaSecurity,
        runtime::{Caller, Command},
    };
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let key = format!("a=crypto:1 {SUITE} inline:{KEY}\r\n");
    let encrypted = MediaSecurity::Srtp {
        suite: SUITE.into(),
    };
    for (policy, profile, crypto, security) in [
        ("required", "RTP/SAVP", key.as_str(), Some(encrypted.clone())),
        ("required", "RTP/AVP", "", None),
        ("optional", "RTP/SAVP", key.as_str(), Some(encrypted.clone())),
        ("optional", "RTP/AVP", "", Some(MediaSecurity::Unencrypted)),
    ] {
        let case = format!("{policy} {profile}");
        let port = std::net::UdpSocket::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let folder = tempfile::tempdir().unwrap();
        let peer = Peer::new(Answer::Plain).await;
        let runtime = srtp_runtime(folder.path(), policy, "off", &peer.address, port).await;
        peer.invite(port, "incoming-srtp", profile, crypto).await;
        if let Some(security) = security {
            wait(&runtime, |s| s.calls.iter().any(|c| c.state == "ringing")).await;
            let answer = Command::Answer { call_id: None };
            runtime.execute(answer, Caller::Desktop).await.unwrap();
            wait(&runtime, |s| s.calls[0].state == "active").await;
            peer.wait("media", |s| s.media.len() > 10).await;
            assert_eq!(runtime.snapshot().calls[0].media_security, Some(security.clone()), "{case}");
            let snapshot = serde_json::to_string(&runtime.snapshot()).unwrap();
            runtime.shutdown().await;
            let seen = peer.seen.lock().unwrap();
            let size = if security == encrypted { ENCRYPTED } else { PLAIN };
            assert!(seen.media.iter().all(|n| *n == size), "{case}: {:?}", seen.media);
            if security == encrypted {
                let mut raws = seen.answers.clone();
                raws.retain(|raw| raw.contains("m=audio"));
                raws.push(key.clone());
                assert_no_srtp_key(folder.path(), &snapshot, &raws);
            }
        } else {
            peer.wait("a refusal", |s| s.statuses.iter().any(|c| c == "488"))
                .await;
            wait(&runtime, |s| {
                s.logs
                    .iter()
                    .any(|log| log.level == "warn" && log.raw.contains("requires SRTP"))
            })
            .await;
            assert!(runtime.snapshot().calls.is_empty(), "{case}");
            runtime.shutdown().await;
            assert!(peer.seen.lock().unwrap().media.is_empty(), "{case}");
        }
    }
}
