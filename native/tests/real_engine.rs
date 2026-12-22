#![cfg(feature = "embedded-engine")]
//! Explicit opt-in verification against the compiled native engine, never a public trunk.
use serde_json::json;
use std::{path::Path, sync::Arc, time::Duration};
use tokio::net::UdpSocket;
use zagsip_core::{
    account,
    model::EngineSettings,
    runtime::{AccountSaveDisposition, Caller, Command, Outcome, Runtime},
};

#[path = "support/loopback.rs"]
mod loopback;
use loopback::{embedded, header, response, wait};
fn port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}
fn sip_port() -> u16 {
    std::net::UdpSocket::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}
use zagsip_core::baresip::EmbeddedConfig;
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());
#[cfg(feature = "test-fixture")]
#[tokio::test]
#[ignore = "Opt-in synthetic loopback endpoint with an injected engine exit"]
async fn unexpected_native_loop_exit_ends_calls_and_registration_after_reconnect() {
    use zagsip_core::{baresip::NativeFaults, registration::Registration};
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let address = socket.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let mut bytes = [0; 65536];
        loop {
            let (len, peer) = socket.recv_from(&mut bytes).await.unwrap();
            let request = String::from_utf8_lossy(&bytes[..len]);
            if request.starts_with("REGISTER ") {
                let reply = response(
                    &request,
                    "200 OK",
                    &format!(
                        "Contact: {};expires=300\r\nExpires: 300\r\n",
                        header(&request, "Contact")
                    ),
                );
                socket.send_to(reply.as_bytes(), peer).await.unwrap();
            }
        }
    });
    let folder = tempfile::tempdir().unwrap();
    let settings = EngineSettings::default();
    account::save(folder.path(), &settings, serde_json::from_value(json!({
        "server":address.to_string(), "username":"dut", "password":"synthetic-only", "transport":"udp"
    })).unwrap()).unwrap();
    let sip = sip_port();
    let runtime = embedded(
        folder.path(),
        EmbeddedConfig::loopback()
            .with_loopback_media(sip, &folder.path().join("received.wav"))
            .with_faults(NativeFaults {
                exit_after: Some(Duration::from_secs(2)),
                ..Default::default()
            }),
    )
    .await;
    runtime
        .execute(Command::Connect(settings.clone()), Caller::Desktop)
        .await
        .unwrap();
    wait(&runtime, |s| {
        matches!(s.registration, Registration::Registered { .. })
    })
    .await;
    // Same native loop, new runtime generation: loss must reach the replacement sink.
    runtime
        .execute(Command::Disconnect, Caller::Desktop)
        .await
        .unwrap();
    runtime
        .execute(Command::Connect(settings), Caller::Desktop)
        .await
        .unwrap();
    wait(&runtime, |s| {
        matches!(s.registration, Registration::Registered { .. })
    })
    .await;
    let caller = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let from = caller.local_addr().unwrap();
    let packet = format!("INVITE sip:dut@127.0.0.1:{sip} SIP/2.0\r\nVia: SIP/2.0/UDP {from};branch=z9hG4bK-loop-exit;rport\r\nFrom: <sip:peer@{from}>;tag=loop-exit\r\nTo: <sip:dut@127.0.0.1:{sip}>\r\nCall-ID: live-at-loop-exit\r\nCSeq: 1 INVITE\r\nContact: <sip:peer@{from}>\r\nMax-Forwards: 70\r\nContent-Length: 0\r\n\r\n");
    caller
        .send_to(packet.as_bytes(), ("127.0.0.1", sip))
        .await
        .unwrap();
    wait(&runtime, |s| s.calls.iter().any(|c| c.state == "ringing")).await;
    // Collect the result before asserting so the red case also joins native threads.
    tokio::time::sleep(Duration::from_millis(2200)).await;
    let snapshot = runtime.snapshot();
    runtime.shutdown().await;
    account::forget_password(folder.path());
    server.abort();
    assert_eq!(snapshot.engine, "offline");
    assert_eq!(snapshot.registration, Registration::Offline);
    assert_eq!(snapshot.calls[0].state, "ended");
    assert_eq!(
        snapshot.calls[0].reason.as_deref(),
        Some("Native engine loop exited unexpectedly (error 5)")
    );
    assert!(snapshot
        .logs
        .iter()
        .any(|l| l.raw == "Native engine loop exited unexpectedly (error 5)"));
}
struct Peer {
    events: Vec<serde_json::Value>,
    child: tokio::process::Child,
    stream: tokio::io::BufReader<tokio::net::TcpStream>,
}
impl Peer {
    async fn start(folder: &Path, sip: u16) -> Self {
        let exe = std::env::var("ZAGSIP_TEST_PEER_EXE")
            .expect("Set ZAGSIP_TEST_PEER_EXE to the pinned test-only peer executable");
        let ctrl = port();
        let wav = folder
            .join("received.wav")
            .to_string_lossy()
            .replace('\\', "/");
        std::fs::write(folder.join("config"),format!("net_interface 127.0.0.1\nsip_listen 127.0.0.1:{sip}\nsip_transports udp\naudio_player aufile,{wav}\naudio_source ausine,660\naudio_alert aufile,{wav}.alert.wav\nausrc_format s16\nauplay_format s16\nauenc_format s16\naudec_format s16\nmodule g711\nmodule auconv\nmodule auresamp\nmodule aufile\nmodule ausine\nmodule_app account\nmodule_app menu\nmodule_app ctrl_tcp\nctrl_tcp_listen 127.0.0.1:{ctrl}\n")).unwrap();
        std::fs::write(
            folder.join("accounts"),
            format!("<sip:peer@127.0.0.1:{sip}>;regint=0\n"),
        )
        .unwrap();
        let log = std::fs::File::create(folder.join("peer.log")).unwrap();
        let mut command = tokio::process::Command::new(exe);
        command
            .args(["-f", folder.to_str().unwrap(), "-s", "-c"])
            .stdin(std::process::Stdio::null())
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .kill_on_drop(true);
        #[cfg(windows)]
        command.creation_flags(0x08000000);
        let mut child = command.spawn().unwrap();
        let socket = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                if let Ok(stream) = tokio::net::TcpStream::connect(("127.0.0.1", ctrl)).await {
                    break stream;
                }
                assert!(child.try_wait().unwrap().is_none(), "Test peer exited");
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
        })
        .await
        .unwrap();
        Self {
            events: vec![],
            child,
            stream: tokio::io::BufReader::new(socket),
        }
    }
    async fn command(&mut self, command: &str, params: &str) {
        use tokio::io::AsyncWriteExt;
        let token = uuid::Uuid::new_v4().to_string();
        self.stream
            .get_mut()
            .write_all(&zagsip_core::control::encode(
                &json!({"command":command,"params":params,"token":token}),
            ))
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let reply = zagsip_core::control::read(&mut self.stream).await.unwrap();
                if reply["event"] == true {
                    self.events.push(reply.clone());
                }
                if reply["token"] == token && reply["response"] == true {
                    assert_eq!(reply["ok"], true, "{reply}");
                    break;
                }
            }
        })
        .await
        .unwrap();
    }
    async fn stop(mut self) {
        let _ = self.child.kill().await;
        let _ = self.child.wait().await;
    }
}
fn has_audio(path: &Path) -> Vec<i16> {
    let wave = std::fs::read(path).unwrap();
    assert!(
        wave.len() > 4000,
        "RTP audio not captured: {}",
        path.display()
    );
    let start = wave
        .windows(4)
        .position(|w| w == b"data")
        .expect("WAV data chunk")
        + 8;
    let samples: Vec<i16> = wave[start..]
        .chunks_exact(2)
        .map(|s| i16::from_le_bytes([s[0], s[1]]))
        .collect();
    assert!(
        samples.iter().filter(|s| s.unsigned_abs() > 100).count() > 1000,
        "Captured RTP is silent"
    );
    samples
}

#[tokio::test]
#[ignore = "Opt-in loopback only; media test needs ZAGSIP_TEST_PEER_EXE"]
async fn native_digest_registration_and_bidirectional_sip_rtp_audio() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let registrar = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let address = registrar.local_addr().unwrap();
    let auth = tokio::spawn(async move {
        let mut bytes = vec![0; 65536];
        loop {
            let (length, peer) = registrar.recv_from(&mut bytes).await.unwrap();
            let request = String::from_utf8_lossy(&bytes[..length]);
            let authorization = header(&request, "Authorization");
            if authorization.is_empty() {
                registrar.send_to(response(&request, "401 Unauthorized", "WWW-Authenticate: Digest realm=\"zagsip-loopback\",nonce=\"local-nonce\",algorithm=MD5\r\n").as_bytes(), peer).await.unwrap();
            } else {
                let uri = request.split_whitespace().nth(1).unwrap();
                let a1 = format!(
                    "{:x}",
                    md5::compute("test-user:zagsip-loopback:test-p@ss!$#")
                );
                let a2 = format!("{:x}", md5::compute(format!("REGISTER:{uri}")));
                let expected = format!("{:x}", md5::compute(format!("{a1}:local-nonce:{a2}")));
                assert!(
                    authorization.contains(&format!("response=\"{expected}\"")),
                    "Digest authentication did not use the locally saved credential"
                );
                registrar
                    .send_to(
                        response(
                            &request,
                            "200 OK",
                            &format!(
                                "Contact: {};expires=300\r\nExpires: 300\r\n",
                                header(&request, "Contact")
                            ),
                        )
                        .as_bytes(),
                        peer,
                    )
                    .await
                    .unwrap();
                break;
            }
        }
    });
    let directory = tempfile::tempdir().unwrap();
    let settings = EngineSettings::default();
    let input = serde_json::from_value(json!({ "server": address.to_string(), "username":"test-user", "password":"test-p@ss!$#", "transport":"udp" })).unwrap();
    let settings = account::save(directory.path(), &settings, input).unwrap();
    let runtime = embedded(directory.path(), EmbeddedConfig::loopback()).await;
    runtime
        .execute(Command::Connect(settings.clone()), Caller::Desktop)
        .await
        .unwrap_or_else(|error| {
            panic!(
                "{error}; diagnostics={:?}",
                runtime
                    .snapshot()
                    .logs
                    .iter()
                    .map(|l| &l.summary)
                    .collect::<Vec<_>>()
            )
        });
    wait(&runtime, |s| {
        matches!(
            s.registration,
            zagsip_core::registration::Registration::Registered { .. }
        )
    })
    .await;
    tokio::time::timeout(Duration::from_secs(1), auth)
        .await
        .unwrap()
        .unwrap();
    assert!(!serde_json::to_string(&runtime.snapshot())
        .unwrap()
        .contains("test-p@ss"));
    runtime.shutdown().await;

    account::forget_password(directory.path());
    let caller_dir = tempfile::tempdir().unwrap();
    let peer_dir = tempfile::tempdir().unwrap();
    let caller_port = sip_port();
    let peer_port = sip_port();
    let mut peer = Peer::start(peer_dir.path(), peer_port).await;
    let settings = EngineSettings::default();
    let input=serde_json::from_value(json!({"server":format!("127.0.0.1:{peer_port}"),"username":"dut","password":"synthetic-only","transport":"udp"})).unwrap();
    account::save(caller_dir.path(), &settings, input).unwrap();
    let caller = embedded(
        caller_dir.path(),
        EmbeddedConfig::loopback()
            .with_loopback_media(caller_port, &caller_dir.path().join("received.wav")),
    )
    .await;
    caller
        .execute(Command::Connect(settings.clone()), Caller::Desktop)
        .await
        .unwrap();
    caller
        .execute(
            Command::Dial {
                target: format!("sip:peer@127.0.0.1:{peer_port}"),
                account_id: None,
            },
            Caller::Desktop,
        )
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    peer.command("accept", "").await;
    wait(&caller, |s| s.calls.iter().any(|c| c.state == "active")).await;
    let dut = std::net::SocketAddr::from(([127, 0, 0, 1], caller_port));
    let remote = std::net::SocketAddr::from(([127, 0, 0, 1], peer_port));
    for (direction, source, destination) in [("outbound", dut, remote), ("inbound", remote, dut)] {
        wait(&caller, |s| {
            s.logs.iter().any(|log| {
                log.method.as_deref() == Some("INVITE")
                    && log.direction == direction
                    && log.transport.as_deref() == Some("UDP")
                    && log.capture.source == Some(source)
                    && log.capture.destination == Some(destination)
                    && log.capture.captured_at_us.is_some()
            })
        })
        .await;
    }
    tokio::time::sleep(Duration::from_millis(1200)).await;
    caller
        .execute(
            Command::Hold {
                call_id: None,
                held: true,
            },
            Caller::Desktop,
        )
        .await
        .unwrap();
    wait(&caller, |s| {
        s.logs.iter().any(|l| {
            l.direction == "outbound"
                && l.raw.starts_with("INVITE")
                && (l.raw.contains("a=sendonly") || l.raw.contains("a=inactive"))
        })
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    caller
        .execute(
            Command::Hold {
                call_id: None,
                held: false,
            },
            Caller::Desktop,
        )
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(1000)).await;
    caller
        .execute(
            Command::Mute {
                call_id: None,
                muted: true,
            },
            Caller::Desktop,
        )
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(1000)).await;
    caller
        .execute(
            Command::Mute {
                call_id: None,
                muted: false,
            },
            Caller::Desktop,
        )
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(1000)).await;
    caller
        .execute(
            Command::Dtmf {
                call_id: None,
                digits: "12#".into(),
            },
            Caller::Desktop,
        )
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            peer.command("reginfo", "").await;
            if peer
                .events
                .iter()
                .filter(|e| e["type"] == "CALL_DTMF_START")
                .count()
                == 3
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("Peer must receive all three queued RTP telephone events");
    let digits: Vec<_> = peer
        .events
        .iter()
        .filter(|e| e["type"] == "CALL_DTMF_START")
        .map(|e| e["param"].as_str().unwrap_or(""))
        .collect();
    assert_eq!(
        digits,
        ["1", "2", "#"],
        "Peer DTMF events: {:?}",
        peer.events
    );
    let edit = caller.execute(Command::SaveAccount {
        input: serde_json::from_value(json!({"server":format!("127.0.0.1:{peer_port}"),"username":"dut","transport":"udp","displayName":"After Call"})).unwrap(),
        engine_settings: None,
        connect: false,
    }, Caller::Desktop).await.unwrap();
    assert!(matches!(
        edit,
        Outcome::AccountSaved {
            applied: AccountSaveDisposition::AfterCall,
            ..
        }
    ));
    caller
        .execute(Command::Hangup { call_id: None }, Caller::Desktop)
        .await
        .unwrap();
    wait(&caller, |s| s.calls.iter().all(|c| c.state == "ended")).await;
    wait(&caller, |s| {
        matches!(
            s.account_apply,
            zagsip_core::registration::AccountApply::Applied
        )
    })
    .await;
    has_audio(&caller_dir.path().join("received.wav"));
    let samples = has_audio(&peer_dir.path().join("received.wav"));
    assert!(
        samples
            .windows(1600)
            .any(|w| w.iter().all(|s| s.unsigned_abs() < 10)),
        "Peer did not receive a muted interval"
    );
    // Core call_accept must create an incoming call even without menu.
    peer.command("dial", &format!("sip:dut@127.0.0.1:{caller_port}"))
        .await;
    wait(&caller, |s| {
        s.calls
            .iter()
            .any(|c| c.direction == "incoming" && c.state == "ringing")
    })
    .await;
    caller
        .execute(Command::Answer { call_id: None }, Caller::Desktop)
        .await
        .unwrap();
    wait(&caller, |s| {
        s.calls
            .iter()
            .any(|c| c.direction == "incoming" && c.state == "active")
    })
    .await;
    caller
        .execute(Command::Hangup { call_id: None }, Caller::Desktop)
        .await
        .unwrap();
    wait(&caller, |s| s.calls.iter().all(|c| c.state == "ended")).await;
    // Disconnect/reconnect retains the embedded stack and re-applies the account.
    for _ in 0..3 {
        caller
            .execute(Command::Disconnect, Caller::Desktop)
            .await
            .unwrap();
        caller
            .execute(Command::Connect(settings.clone()), Caller::Desktop)
            .await
            .unwrap();
    }
    caller.shutdown().await;
    peer.stop().await;

    assert!(!caller_dir.path().join("account/accounts").exists());
    assert!(!caller_dir.path().join("account/config").exists());
    account::forget_password(caller_dir.path());
}

#[tokio::test]
#[ignore = "Opt-in loopback only; media test needs ZAGSIP_TEST_PEER_EXE"]
async fn managed_headers_and_display_name_are_on_first_register_and_invite_and_update_live() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let socket = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
    let address = socket.local_addr().unwrap();
    let (tx, mut received) = tokio::sync::mpsc::unbounded_channel::<String>();
    let serving = socket.clone();
    let server = tokio::spawn(async move {
        let mut bytes = vec![0; 65536];
        loop {
            let (length, peer) = serving.recv_from(&mut bytes).await.unwrap();
            let request = String::from_utf8_lossy(&bytes[..length]).into_owned();
            let method = request.split_whitespace().next().unwrap_or("");
            if method == "REGISTER" {
                serving
                    .send_to(
                        response(
                            &request,
                            "200 OK",
                            &format!(
                                "Contact: {};expires=300\r\nExpires: 300\r\n",
                                header(&request, "Contact")
                            ),
                        )
                        .as_bytes(),
                        peer,
                    )
                    .await
                    .unwrap();
            } else if method == "INVITE" {
                // A final failure lets the test observe the INVITE and finish the call without hardware audio.
                serving
                    .send_to(response(&request, "486 Busy Here", "").as_bytes(), peer)
                    .await
                    .unwrap();
            }
            tx.send(request).unwrap();
        }
    });
    async fn packet(
        received: &mut tokio::sync::mpsc::UnboundedReceiver<String>,
        method: &str,
        value: &str,
    ) -> String {
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let request = received.recv().await.unwrap();
                if request.starts_with(method)
                    && (method != "REGISTER" || !header(&request, "Contact").contains(";expires=0"))
                {
                    assert_eq!(
                        header(&request, "X-Zag-Test"),
                        value,
                        "The first matching SIP request must carry the decoded header"
                    );
                    assert!(request.lines().any(|line| line.starts_with("X-Empty:")));
                    return request;
                }
            }
        })
        .await
        .expect("Expected SIP packet with the configured custom header")
    }
    let folder = tempfile::tempdir().unwrap();
    let runtime = embedded(folder.path(), EmbeddedConfig::loopback()).await;
    let settings = EngineSettings::default();
    let input = json!({"server":address.to_string(), "username":"test", "password":"local-secret", "transport":"udp",
        "displayName":"First Name", "headers":[{"name":"X-Zag-Test", "value":"first 100% = é yes"},{"name":"X-Empty", "value":""}]});
    let saved = account::save(
        folder.path(),
        &settings,
        serde_json::from_value(input.clone()).unwrap(),
    )
    .unwrap();
    runtime
        .execute(Command::Connect(saved.clone()), Caller::Desktop)
        .await
        .unwrap_or_else(|error| {
            panic!(
                "{error}; recent diagnostics={:?}",
                runtime
                    .snapshot()
                    .logs
                    .iter()
                    .rev()
                    .take(15)
                    .map(|l| &l.summary)
                    .collect::<Vec<_>>()
            )
        });
    let register = packet(&mut received, "REGISTER", "first 100% = é yes").await;
    assert!(header(&register, "Contact")
        .split(';')
        .any(|p| p == "expires=300"));
    assert!(header(&register, "From").contains("First Name"));
    wait(&runtime, |s| {
        matches!(
            s.registration,
            zagsip_core::registration::Registration::Registered { .. }
        )
    })
    .await;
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
    let invite = packet(&mut received, "INVITE", "first 100% = é yes").await;
    assert!(header(&invite, "From").contains("First Name"));
    wait(&runtime, |s| {
        !s.pending_dial && !s.calls.is_empty() && s.calls.iter().all(|c| c.state == "ended")
    })
    .await;
    let mut changed = input;
    changed["displayName"] = json!("Updated Name");
    changed["password"] = json!("");
    changed["headers"][0]["value"] = json!("new value");
    let result = runtime
        .execute(
            Command::SaveAccount {
                input: serde_json::from_value(changed).unwrap(),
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
            applied: AccountSaveDisposition::Now,
            ..
        }
    ));
    let register = packet(&mut received, "REGISTER", "new value").await;
    assert!(header(&register, "From").contains("Updated Name"));
    assert_eq!(runtime.snapshot().engine, "connected");
    wait(&runtime, |s| {
        matches!(
            s.registration,
            zagsip_core::registration::Registration::Registered { .. }
        )
    })
    .await;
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
    let invite = packet(&mut received, "INVITE", "new value").await;
    assert!(header(&invite, "From").contains("Updated Name"));
    assert!(!serde_json::to_string(&runtime.snapshot())
        .unwrap()
        .contains("local-secret"));
    runtime.shutdown().await;
    account::forget_password(folder.path());
    assert!(!folder.path().join("account/accounts").exists());
    server.abort();
}

#[tokio::test]
#[ignore = "Opt-in synthetic loopback endpoint with the compiled native engine"]
async fn identity_domain_and_route_shape_register_and_invite() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let socket = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
    let address = socket.local_addr().unwrap();
    let (tx, mut received) = tokio::sync::mpsc::unbounded_channel::<String>();
    let serving = socket.clone();
    let server = tokio::spawn(async move {
        let mut bytes = vec![0; 65536];
        loop {
            let (length, peer) = serving.recv_from(&mut bytes).await.unwrap();
            let request = String::from_utf8_lossy(&bytes[..length]).into_owned();
            let reply = match request.split_whitespace().next().unwrap_or("") {
                "REGISTER" if header(&request, "Authorization").is_empty() => response(
                    &request,
                    "401 Unauthorized",
                    "WWW-Authenticate: Digest realm=\"zagsip-loopback\",nonce=\"route-nonce\",algorithm=MD5\r\n",
                ),
                "REGISTER" => response(
                    &request,
                    "200 OK",
                    &format!(
                        "Contact: {};expires=300\r\nExpires: 300\r\n",
                        header(&request, "Contact")
                    ),
                ),
                "INVITE" => response(&request, "486 Busy Here", ""),
                _ => String::new(),
            };
            if !reply.is_empty() {
                serving.send_to(reply.as_bytes(), peer).await.unwrap();
            }
            tx.send(request).unwrap();
        }
    });
    async fn next(
        received: &mut tokio::sync::mpsc::UnboundedReceiver<String>,
        method: &str,
    ) -> String {
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let request = received.recv().await.unwrap();
                if request.starts_with(method)
                    && !header(&request, "Contact").contains(";expires=0")
                {
                    return request;
                }
            }
        })
        .await
        .unwrap_or_else(|_| panic!("Expected {method} at the synthetic endpoint"))
    }
    let route = format!("<sip:{address};transport=udp;lr>");
    // The domain never resolves, so every request must reach the endpoint through the route.
    for (fields, auth_username) in [
        (
            json!({"server":address.to_string(), "domain":"identity.invalid", "authUsername":"auth-dut"}),
            "auth-dut",
        ),
        (
            json!({"server":"identity.invalid", "outboundProxy":format!("sip:{address};transport=udp;lr")}),
            "dut",
        ),
    ] {
        let folder = tempfile::tempdir().unwrap();
        let runtime = embedded(folder.path(), EmbeddedConfig::loopback()).await;
        let mut input = json!({"username":"dut", "password":"synthetic-only", "transport":"udp",
            "headers":[{"name":"X-Zag-Route", "value":"first"}]});
        input
            .as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        let saved = account::save(
            folder.path(),
            &EngineSettings::default(),
            serde_json::from_value(input).unwrap(),
        )
        .unwrap();
        runtime
            .execute(Command::Connect(saved), Caller::Desktop)
            .await
            .unwrap();
        for authorized in [false, true] {
            let register = next(&mut received, "REGISTER").await;
            assert!(
                register.starts_with("REGISTER sip:identity.invalid;transport=udp SIP/2.0\r\n"),
                "{register}"
            );
            assert_eq!(header(&register, "Route"), route);
            assert!(header(&register, "From").contains("sip:dut@identity.invalid"));
            assert!(header(&register, "To").contains("sip:dut@identity.invalid"));
            assert_eq!(header(&register, "X-Zag-Route"), "first");
            assert_eq!(
                header(&register, "Authorization")
                    .contains(&format!("username=\"{auth_username}\"")),
                authorized
            );
        }
        wait(&runtime, |s| {
            matches!(
                s.registration,
                zagsip_core::registration::Registration::Registered { .. }
            )
        })
        .await;
        runtime
            .execute(
                Command::Dial {
                    target: "1234".into(),
                    account_id: None,
                },
                Caller::Desktop,
            )
            .await
            .unwrap();
        let invite = next(&mut received, "INVITE").await;
        assert!(
            invite.starts_with("INVITE sip:1234@identity.invalid;transport=udp SIP/2.0\r\n"),
            "{invite}"
        );
        assert_eq!(header(&invite, "Route"), route);
        assert!(header(&invite, "From").contains("sip:dut@identity.invalid"));
        assert_eq!(header(&invite, "X-Zag-Route"), "first");
        wait(&runtime, |s| {
            !s.pending_dial && !s.calls.is_empty() && s.calls.iter().all(|c| c.state == "ended")
        })
        .await;
        runtime.shutdown().await;
        account::forget_password(folder.path());
    }
    server.abort();
}

#[tokio::test]
#[ignore = "Opt-in synthetic loopback registrar; delays replies across UA replacement"]
async fn disconnect_with_registration_in_flight_does_not_reuse_retired_registration() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let socket = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
    let address = socket.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let mut bytes = vec![0; 65536];
        loop {
            let (len, peer) = socket.recv_from(&mut bytes).await.unwrap();
            let request = String::from_utf8_lossy(&bytes[..len]).into_owned();
            if !request.starts_with("REGISTER ") {
                continue;
            }
            let socket = socket.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(20)).await;
                let reply = response(
                    &request,
                    "200 OK",
                    &format!(
                        "Contact: {};expires=300\r\nExpires: 300\r\n",
                        header(&request, "Contact")
                    ),
                );
                let _ = socket.send_to(reply.as_bytes(), peer).await;
            });
        }
    });
    let folder = tempfile::tempdir().unwrap();
    let settings = EngineSettings::default();
    account::save(folder.path(), &settings, serde_json::from_value(json!({"server":address.to_string(),"username":"local-only","password":"synthetic-only","transport":"udp"})).unwrap()).unwrap();
    let runtime = embedded(folder.path(), EmbeddedConfig::loopback()).await;
    for _ in 0..40 {
        runtime
            .execute(Command::Connect(settings.clone()), Caller::Desktop)
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(2)).await;
        runtime
            .execute(Command::Disconnect, Caller::Desktop)
            .await
            .unwrap();
    }
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(runtime.snapshot().engine, "offline");
    runtime.shutdown().await;
    account::forget_password(folder.path());
    server.abort();
}

#[tokio::test]
#[ignore = "Opt-in synthetic loopback registrar with the shipping engine configuration"]
async fn shipping_engine_can_register_to_loopback_without_a_custom_engine_config() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let address = socket.local_addr().unwrap();
    let serving = tokio::spawn(async move {
        let mut bytes = vec![0; 65536];
        let (len, peer) = socket.recv_from(&mut bytes).await.unwrap();
        let request = String::from_utf8_lossy(&bytes[..len]);
        assert!(request.starts_with("REGISTER "));
        socket
            .send_to(
                response(
                    &request,
                    "200 OK",
                    &format!(
                        "Contact: {};expires=300\r\nExpires: 300\r\n",
                        header(&request, "Contact")
                    ),
                )
                .as_bytes(),
                peer,
            )
            .await
            .unwrap();
    });
    let folder = tempfile::tempdir().unwrap();
    let settings = EngineSettings::default();
    account::save(folder.path(), &settings, serde_json::from_value(json!({"server":address.to_string(),"username":"shipping-local","password":"synthetic-only","transport":"udp"})).unwrap()).unwrap();
    let runtime = Runtime::new(folder.path().into(), |_| {}).await.unwrap();
    let connected = runtime
        .execute(Command::Connect(settings), Caller::Desktop)
        .await;
    if let Err(error) = connected {
        runtime.shutdown().await;
        account::forget_password(folder.path());
        serving.abort();
        panic!("Shipping configuration cannot register to loopback: {error}");
    }
    wait(&runtime, |s| {
        matches!(
            s.registration,
            zagsip_core::registration::Registration::Registered { .. }
        )
    })
    .await;
    serving.await.unwrap();
    runtime.shutdown().await;
    account::forget_password(folder.path());
}
