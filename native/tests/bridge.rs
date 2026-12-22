use serde_json::{json, Value};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use zagsip_core::{
    bridge::Bridge,
    runtime::{Caller, Command, Runtime},
};

#[path = "support/http.rs"]
mod bridge_http;
use bridge_http::http;

#[tokio::test]
async fn independent_bridge_requires_bearer_and_desktop_grant_at_real_loopback_http_boundary() {
    let folder = tempfile::tempdir().unwrap();
    let runtime = Runtime::new(folder.path().into(), |_| {}).await.unwrap();
    assert!(
        !folder.path().join("mcp.json").exists(),
        "runtime must not start its adapter"
    );
    let mut bridge = Bridge::start(Arc::downgrade(&runtime), folder.path().into())
        .await
        .unwrap();
    let discovery: Value =
        serde_json::from_slice(&std::fs::read(bridge.discovery_path()).unwrap()).unwrap();
    assert!(discovery["url"]
        .as_str()
        .unwrap()
        .starts_with("http://127.0.0.1:"));
    if let Some(interface) = if_addrs::get_if_addrs()
        .unwrap()
        .into_iter()
        .find(|interface| !interface.is_loopback() && interface.ip().is_ipv4())
    {
        let port = url::Url::parse(discovery["url"].as_str().unwrap())
            .unwrap()
            .port()
            .unwrap();
        let connection = tokio::time::timeout(
            std::time::Duration::from_secs(1),
            tokio::net::TcpStream::connect(std::net::SocketAddr::new(interface.ip(), port)),
        )
        .await;
        assert!(
            !matches!(connection, Ok(Ok(_))),
            "bridge must refuse non-loopback local interfaces"
        );
    }
    let bearer = format!("Bearer {}", discovery["token"].as_str().unwrap());
    let status = json!({"method":"status"}).to_string();
    for auth in [
        None,
        Some("Bearer wrong"),
        Some(discovery["token"].as_str().unwrap()),
    ] {
        assert!(http(&discovery, auth, false, &status)
            .await
            .starts_with("HTTP/1.1 401"));
    }
    assert!(http(&discovery, Some(&bearer), true, &status)
        .await
        .starts_with("HTTP/1.1 401"));
    assert!(http(&discovery, Some(&bearer), false, &status)
        .await
        .contains("AI access is disabled"));
    runtime
        .execute(Command::SetMcp { enabled: true }, Caller::Desktop)
        .await
        .unwrap();
    let response = http(&discovery, Some(&bearer), false, &status).await;
    assert!(response.starts_with("HTTP/1.1 200"));
    let body: Value = serde_json::from_str(response.split_once("\r\n\r\n").unwrap().1).unwrap();
    assert_eq!(
        body["result"]["mcpDiscovery"],
        bridge.discovery_path().to_str().unwrap()
    );
    assert_eq!(body["result"]["registration"], "Not connected");
    assert_eq!(body["result"]["registrationState"]["state"], "offline");
    bridge.shutdown().await;
    runtime.shutdown().await;
}

#[tokio::test]
async fn dropping_bridge_removes_discovery_and_closes_listener_without_owning_runtime() {
    let folder = tempfile::tempdir().unwrap();
    let runtime = Runtime::new(folder.path().into(), |_| {}).await.unwrap();
    let bridge = Bridge::start(Arc::downgrade(&runtime), folder.path().into())
        .await
        .unwrap();
    let discovery: Value =
        serde_json::from_slice(&std::fs::read(bridge.discovery_path()).unwrap()).unwrap();
    let path = bridge.discovery_path().to_path_buf();
    drop(bridge);
    assert!(!path.exists(), "discovery must have the bridge lifetime");
    tokio::task::yield_now().await;
    let address = discovery["url"]
        .as_str()
        .unwrap()
        .trim_start_matches("http://")
        .trim_end_matches("/dispatch");
    assert!(tokio::net::TcpStream::connect(address).await.is_err());
    assert!(runtime
        .execute(Command::Status, Caller::Desktop)
        .await
        .is_ok());
    runtime.shutdown().await;
}

#[tokio::test]
async fn retiring_bridge_cannot_delete_replacement_discovery() {
    let folder = tempfile::tempdir().unwrap();
    let runtime = Runtime::new(folder.path().into(), |_| {}).await.unwrap();
    let mut old = Bridge::start(Arc::downgrade(&runtime), folder.path().into())
        .await
        .unwrap();
    let mut replacement = Bridge::start(Arc::downgrade(&runtime), folder.path().into())
        .await
        .unwrap();
    let current = std::fs::read(replacement.discovery_path()).unwrap();
    old.shutdown().await;
    drop(old);
    assert_eq!(
        std::fs::read(replacement.discovery_path()).unwrap(),
        current
    );
    replacement.shutdown().await;
    assert!(!replacement.discovery_path().exists());
    runtime.shutdown().await;
}

#[tokio::test]
async fn bridge_reports_shutdown_for_a_live_but_stopped_runtime() {
    let folder = tempfile::tempdir().unwrap();
    let runtime = Runtime::new(folder.path().into(), |_| {}).await.unwrap();
    let mut bridge = Bridge::start(Arc::downgrade(&runtime), folder.path().into())
        .await
        .unwrap();
    let discovery: Value =
        serde_json::from_slice(&std::fs::read(bridge.discovery_path()).unwrap()).unwrap();
    let bearer = format!("Bearer {}", discovery["token"].as_str().unwrap());
    runtime
        .execute(Command::SetMcp { enabled: true }, Caller::Desktop)
        .await
        .unwrap();
    runtime.shutdown().await;
    assert!(
        http(&discovery, Some(&bearer), false, r#"{"method":"status"}"#)
            .await
            .starts_with("HTTP/1.1 503")
    );
    assert!(
        runtime
            .execute(Command::SetMcp { enabled: true }, Caller::Desktop)
            .await
            .is_err(),
        "shutdown cannot be undone by a late callback"
    );
    bridge.shutdown().await;
}

#[tokio::test]
async fn unauthorized_bodies_are_rejected_before_json_decoding() {
    let folder = tempfile::tempdir().unwrap();
    let runtime = Runtime::new(folder.path().into(), |_| {}).await.unwrap();
    let mut bridge = Bridge::start(Arc::downgrade(&runtime), folder.path().into())
        .await
        .unwrap();
    let discovery: Value =
        serde_json::from_slice(&std::fs::read(bridge.discovery_path()).unwrap()).unwrap();
    assert!(http(&discovery, None, false, "not-json")
        .await
        .starts_with("HTTP/1.1 401"));
    bridge.shutdown().await;
    runtime.shutdown().await;
}

#[tokio::test]
async fn client_configuration_is_available_only_for_a_resolved_adapter_and_loader() {
    let folder = tempfile::tempdir().unwrap();
    let checkout = tempfile::Builder::new()
        .prefix("Zag SIP#")
        .tempdir()
        .unwrap();
    let runtime = Runtime::new(folder.path().into(), |_| {}).await.unwrap();
    let mut bridge = Bridge::start(Arc::downgrade(&runtime), folder.path().into())
        .await
        .unwrap();
    let error = bridge
        .client_configuration(Some(checkout.path()))
        .unwrap_err();
    assert!(error.contains("mcp/index.ts") && error.contains("npm install"));
    std::fs::create_dir_all(checkout.path().join("mcp")).unwrap();
    std::fs::write(checkout.path().join("mcp/index.ts"), "").unwrap();
    assert!(
        bridge.client_configuration(Some(checkout.path())).is_err(),
        "missing tsx must not produce plausible broken configuration"
    );
    std::fs::create_dir_all(checkout.path().join("node_modules/tsx/dist")).unwrap();
    std::fs::write(checkout.path().join("node_modules/tsx/dist/loader.mjs"), "").unwrap();
    let config = bridge.client_configuration(Some(checkout.path())).unwrap();
    let server = &config["mcpServers"]["zagsip"];
    assert_eq!(server["command"], "node");
    assert_eq!(server["args"][0], "--import");
    let loader = server["args"][1].as_str().unwrap();
    assert!(
        loader.starts_with("file:///"),
        "Node import must use a file URL: {loader}"
    );
    assert!(loader.contains("Zag%20SIP%23"));
    assert!(std::path::Path::new(server["args"][2].as_str().unwrap()).is_file());
    assert_eq!(
        server["env"]["ZAGSIP_DISCOVERY"],
        bridge.discovery_path().to_str().unwrap()
    );
    bridge.shutdown().await;
    runtime.shutdown().await;
}

#[cfg(feature = "test-fixture")]
async fn queued_request_during_slow_engine_ack(revoke: bool) {
    use std::time::Duration;
    use zagsip_core::model::EngineSettings;
    let folder = tempfile::tempdir().unwrap();
    let settings = EngineSettings::default();
    zagsip_core::account::save(folder.path(), &settings, serde_json::from_value(json!({"server":"example.test","username":"test","password":"fixture-only","transport":"udp"})).unwrap()).unwrap();
    let runtime = Runtime::new_with_factory(
        folder.path().into(),
        |_| {},
        Arc::new(zagsip_core::baresip::fixture::Fixture::default()),
    )
    .await
    .unwrap();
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
    tokio::time::timeout(Duration::from_secs(3), async {
        while !runtime.snapshot().calls.iter().any(|c| c.state == "active") {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .unwrap();
    runtime
        .execute(Command::SetMcp { enabled: true }, Caller::Desktop)
        .await
        .unwrap();
    let mut bridge = Bridge::start(Arc::downgrade(&runtime), folder.path().into())
        .await
        .unwrap();
    let discovery: Value =
        serde_json::from_slice(&std::fs::read(bridge.discovery_path()).unwrap()).unwrap();
    let acting = runtime.clone();
    let action = tokio::spawn(async move {
        acting
            .execute(
                Command::Dtmf {
                    call_id: None,
                    digits: "888".into(),
                },
                Caller::Desktop,
            )
            .await
    });
    tokio::time::timeout(Duration::from_secs(2), async {
        while !runtime
            .snapshot()
            .logs
            .iter()
            .any(|l| l.summary.starts_with("Desktop requested dtmf"))
        {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .unwrap();
    let request_discovery = discovery.clone();
    let mut queued = tokio::spawn(async move {
        let bearer = format!("Bearer {}", request_discovery["token"].as_str().unwrap());
        http(
            &request_discovery,
            Some(&bearer),
            false,
            r#"{"method":"history"}"#,
        )
        .await
    });
    assert!(tokio::time::timeout(Duration::from_millis(30), &mut queued)
        .await
        .is_err());
    if revoke {
        runtime
            .execute(Command::SetMcp { enabled: false }, Caller::Desktop)
            .await
            .unwrap();
        assert!(
            !action.is_finished(),
            "access revocation must bypass queued engine work"
        );
        let response = queued.await.unwrap();
        assert!(
            response.starts_with("HTTP/1.1 400") && response.contains("AI access is disabled"),
            "{response}"
        );
    } else {
        bridge.shutdown().await;
        let response = tokio::time::timeout(Duration::from_millis(100), queued)
            .await
            .expect("shutdown must release queued HTTP before the engine acknowledgment")
            .unwrap();
        assert!(response.starts_with("HTTP/1.1 503"), "{response}");
    }
    bridge.shutdown().await;
    action.await.unwrap().unwrap();
    runtime.shutdown().await;
}

#[cfg(feature = "test-fixture")]
#[tokio::test]
async fn bridge_shutdown_cancels_requests_already_waiting_on_runtime_commands() {
    queued_request_during_slow_engine_ack(false).await;
}

#[cfg(feature = "test-fixture")]
#[tokio::test]
async fn desktop_revocation_immediately_denies_queued_http_commands() {
    queued_request_during_slow_engine_ack(true).await;
}

#[tokio::test]
async fn bridge_enforces_catalog_privileges_json_validation_and_request_size() {
    let folder = tempfile::tempdir().unwrap();
    let runtime = Runtime::new(folder.path().into(), |_| {}).await.unwrap();
    let mut bridge = Bridge::start(Arc::downgrade(&runtime), folder.path().into())
        .await
        .unwrap();
    let discovery: Value =
        serde_json::from_slice(&std::fs::read(bridge.discovery_path()).unwrap()).unwrap();
    let bearer = format!("Bearer {}", discovery["token"].as_str().unwrap());
    runtime
        .execute(Command::SetMcp { enabled: true }, Caller::Desktop)
        .await
        .unwrap();
    for info in Command::CATALOG.iter().filter(|info| info.tool.is_none()) {
        let body =
            json!({"method": info.method, "args": "intentionally malformed privileged payload"})
                .to_string();
        let response = http(&discovery, Some(&bearer), false, &body).await;
        assert!(
            response.starts_with("HTTP/1.1 400") && response.contains("unavailable through MCP"),
            "{}: {response}",
            info.method
        );
    }
    let invalid = http(
        &discovery,
        Some(&bearer),
        false,
        r#"{"method":"hold","args":{"held":"yes"}}"#,
    )
    .await;
    assert!(invalid.starts_with("HTTP/1.1 400") && invalid.contains("Invalid command arguments"));
    let unknown = http(&discovery, Some(&bearer), false, r#"{"method":"bogus"}"#).await;
    assert!(unknown.starts_with("HTTP/1.1 400") && unknown.contains("Unknown operation"));
    let oversized = json!({"method":"logs", "args":{"query":"x".repeat(9000)}}).to_string();
    assert!(http(&discovery, Some(&bearer), false, &oversized)
        .await
        .starts_with("HTTP/1.1 413"));
    assert!(
        http(&discovery, Some(&bearer), false, r#"{"method":"status"}"#)
            .await
            .starts_with("HTTP/1.1 200")
    );
    bridge.shutdown().await;
    runtime.shutdown().await;
}

#[tokio::test]
async fn bridge_holds_only_a_weak_runtime_and_reports_its_departure() {
    let folder = tempfile::tempdir().unwrap();
    let runtime = Runtime::new(folder.path().into(), |_| {}).await.unwrap();
    let weak = Arc::downgrade(&runtime);
    let mut bridge = Bridge::start(weak.clone(), folder.path().into())
        .await
        .unwrap();
    let discovery: Value =
        serde_json::from_slice(&std::fs::read(bridge.discovery_path()).unwrap()).unwrap();
    let bearer = format!("Bearer {}", discovery["token"].as_str().unwrap());
    drop(runtime);
    tokio::time::timeout(std::time::Duration::from_secs(1), async {
        while weak.upgrade().is_some() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("bridge must not keep the runtime alive");
    assert!(
        http(&discovery, Some(&bearer), false, r#"{"method":"status"}"#)
            .await
            .starts_with("HTTP/1.1 503")
    );
    bridge.shutdown().await;
    assert!(!bridge.discovery_path().exists());
}

#[tokio::test]
async fn shutdown_closes_an_already_accepted_idle_http_connection() {
    use tokio::io::{AsyncBufReadExt, BufReader};
    let folder = tempfile::tempdir().unwrap();
    let runtime = Runtime::new(folder.path().into(), |_| {}).await.unwrap();
    runtime
        .execute(Command::SetMcp { enabled: true }, Caller::Desktop)
        .await
        .unwrap();
    let mut bridge = Bridge::start(Arc::downgrade(&runtime), folder.path().into())
        .await
        .unwrap();
    let discovery: Value =
        serde_json::from_slice(&std::fs::read(bridge.discovery_path()).unwrap()).unwrap();
    let address = discovery["url"]
        .as_str()
        .unwrap()
        .trim_start_matches("http://")
        .trim_end_matches("/dispatch");
    let mut socket = tokio::net::TcpStream::connect(address).await.unwrap();
    let body = r#"{"method":"status"}"#;
    let request = format!("POST /dispatch HTTP/1.1\r\nHost: {address}\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: keep-alive\r\n\r\n{body}", discovery["token"].as_str().unwrap(), body.len());
    socket.write_all(request.as_bytes()).await.unwrap();
    let mut reader = BufReader::new(socket);
    let mut length = None;
    let mut line = String::new();
    reader.read_line(&mut line).await.unwrap();
    assert!(line.starts_with("HTTP/1.1 200"));
    loop {
        line.clear();
        assert!(reader.read_line(&mut line).await.unwrap() > 0);
        if line == "\r\n" {
            break;
        }
        if let Some((key, value)) = line.split_once(':') {
            if key.eq_ignore_ascii_case("content-length") {
                length = Some(value.trim().parse::<usize>().unwrap());
            }
        }
    }
    reader
        .read_exact(&mut vec![0; length.unwrap()])
        .await
        .unwrap();
    bridge.shutdown().await;
    let mut byte = [0];
    let read = tokio::time::timeout(
        std::time::Duration::from_millis(200),
        reader.read(&mut byte),
    )
    .await
    .expect("an idle accepted connection must close with its bridge")
    .unwrap();
    assert_eq!(read, 0);
    runtime.shutdown().await;
}

#[cfg(feature = "test-fixture")]
#[tokio::test]
async fn assistants_list_switch_and_dial_saved_accounts_by_id_over_the_bridge() {
    use zagsip_core::{model::EngineSettings, runtime::Outcome};
    let folder = tempfile::tempdir().unwrap();
    let settings = EngineSettings::default();
    zagsip_core::account::save(folder.path(), &settings, serde_json::from_value(json!({"server":"example.test","username":"test","password":"fixture-only","transport":"udp"})).unwrap()).unwrap();
    let runtime = Runtime::new_with_factory(
        folder.path().into(),
        |_| {},
        Arc::new(zagsip_core::baresip::fixture::Fixture::default()),
    )
    .await
    .unwrap();
    runtime
        .execute(Command::Connect(settings), Caller::Desktop)
        .await
        .unwrap();
    let Outcome::AccountStored { id: second } = runtime
        .execute(
            Command::CreateAccount {
                input: serde_json::from_value(json!({
                    "name": "Lab", "server": "lab.example.test", "username": "lab",
                    "password": "second-secret", "transport": "tcp", "registerAccount": false,
                    "headers": [{"name": "X-Token", "value": "header-secret"}],
                    "mediaTraversal": "turn", "traversalServer": "relay-host.example.test:3478",
                    "traversalUsername": "relay-user", "traversalPassword": "relay-secret"
                }))
                .unwrap(),
            },
            Caller::Desktop,
        )
        .await
        .unwrap()
    else {
        panic!("Expected stored account")
    };
    let mut bridge = Bridge::start(Arc::downgrade(&runtime), folder.path().into())
        .await
        .unwrap();
    let discovery: Value =
        serde_json::from_slice(&std::fs::read(bridge.discovery_path()).unwrap()).unwrap();
    let bearer = format!("Bearer {}", discovery["token"].as_str().unwrap());
    let send = |body: Value| {
        let discovery = discovery.clone();
        let bearer = bearer.clone();
        async move {
            let response = http(&discovery, Some(&bearer), false, &body.to_string()).await;
            let ok = response.starts_with("HTTP/1.1 200");
            let body: Value =
                serde_json::from_str(response.split_once("\r\n\r\n").unwrap().1).unwrap();
            (ok, body)
        }
    };
    let (ok, body) = send(json!({"method":"listAccounts"})).await;
    assert!(
        !ok && body["error"]
            .as_str()
            .unwrap()
            .contains("AI access is disabled")
    );
    runtime
        .execute(Command::SetMcp { enabled: true }, Caller::Desktop)
        .await
        .unwrap();

    let (ok, body) = send(json!({"method":"listAccounts"})).await;
    assert!(ok, "{body}");
    let text = body.to_string();
    for secret in [
        "fixture-only",
        "second-secret",
        "header-secret",
        "X-Token",
        "relay-secret",
        "relay-user",
        "relay-host",
    ] {
        assert!(!text.contains(secret), "{secret} leaked: {text}");
    }
    let listed = body["result"]["accounts"].as_array().unwrap();
    let first = listed.iter().find(|a| a["id"] != second.as_str()).unwrap();
    let first_id = first["id"].as_str().unwrap().to_owned();
    assert_eq!(first["selected"], true);
    assert_eq!(first["active"], true);
    assert_eq!(first["hasCredential"], true);
    assert_eq!(first["mediaTraversal"], "off");
    assert_eq!(first["hasTraversalCredential"], false);
    let lab = listed.iter().find(|a| a["id"] == second.as_str()).unwrap();
    assert_eq!(
        lab,
        &json!({
            "id": second, "label": "Lab", "identity": "sip:lab@lab.example.test",
            "displayName": "", "transport": "tcp", "registerAccount": false, "hasCredential": true,
            "mediaTraversal": "turn", "mediaEncryption": "off", "hasTraversalCredential": true,
            "selected": false, "active": false, "pending": false
        })
    );

    let (_, status) = send(json!({"method":"status"})).await;
    assert_eq!(status["result"]["selectedAccountId"], first_id.as_str());
    assert_eq!(status["result"]["activeAccountId"], first_id.as_str());
    assert_eq!(status["result"]["pendingAccountId"], Value::Null);

    let (ok, body) =
        send(json!({"method":"switchAccount","args":{"accountId":second,"mode":"whenever"}})).await;
    assert!(
        !ok && body["error"]
            .as_str()
            .unwrap()
            .contains("Invalid command arguments")
    );
    let (ok, body) = send(json!({"method":"switchAccount","args":{"accountId":"deleted"}})).await;
    assert!(
        !ok && body["error"]
            .as_str()
            .unwrap()
            .contains("No saved SIP account")
    );
    // The mode defaults to ifIdle.
    let (ok, body) = send(json!({"method":"switchAccount","args":{"accountId":second}})).await;
    assert!(ok, "{body}");
    assert_eq!(body["result"], json!({"switch": "applied"}));
    let (_, status) = send(json!({"method":"status"})).await;
    assert_eq!(status["result"]["selectedAccountId"], second.as_str());
    assert_eq!(status["result"]["activeAccountId"], second.as_str());
    assert_eq!(status["result"]["registrationState"]["state"], "disabled");
    assert_eq!(status["result"]["registration"], "Registration disabled");
    assert_eq!(status["result"]["accountApply"]["state"], "applied");
    assert_eq!(status["result"]["accountSwitch"], json!({"state": "idle"}));
    // Applying the TURN account reveals none of its traversal secrets in status or logs.
    let (_, logs) = send(json!({"method":"logs","args":{}})).await;
    for text in [status.to_string(), logs.to_string()] {
        assert!(
            !text.contains("relay-secret"),
            "TURN password leaked: {text}"
        );
    }

    // The fixture rejects accounts carrying X-Fail inside the engine.
    let Outcome::AccountStored { id: broken } = runtime
        .execute(
            Command::CreateAccount {
                input: serde_json::from_value(json!({
                    "name": "Broken", "server": "example.test", "username": "broken",
                    "password": "broken-secret", "transport": "udp",
                    "headers": [{"name": "X-Fail", "value": "1"}]
                }))
                .unwrap(),
            },
            Caller::Desktop,
        )
        .await
        .unwrap()
    else {
        panic!("Expected stored account")
    };
    let (ok, body) = send(json!({"method":"switchAccount","args":{"accountId":broken}})).await;
    assert!(
        !ok && body["error"].as_str().unwrap().contains("switch failed"),
        "{body}"
    );
    let (_, status) = send(json!({"method":"status"})).await;
    assert_eq!(status["result"]["activeAccountId"], Value::Null);
    assert_eq!(status["result"]["accountSwitch"]["state"], "failed");
    assert_eq!(
        status["result"]["accountSwitch"]["accountId"],
        broken.as_str()
    );
    assert!(status["result"]["accountSwitch"]["error"].is_string());
    let (ok, body) = send(json!({"method":"switchAccount","args":{"accountId":second}})).await;
    assert!(ok, "{body}");

    let (ok, body) =
        send(json!({"method":"dial","args":{"target":"204","accountId":first_id}})).await;
    assert!(
        !ok && body["error"].as_str().unwrap().contains("“Lab”"),
        "{body}"
    );
    let (ok, body) =
        send(json!({"method":"dial","args":{"target":"204","accountId":second}})).await;
    assert!(ok, "{body}");
    let (ok, body) = send(
        json!({"method":"switchAccount","args":{"accountId":first_id,"mode":"afterCallsEnd"}}),
    )
    .await;
    assert!(ok, "{body}");
    assert_eq!(body["result"], json!({"switch": "queued"}));
    let (_, status) = send(json!({"method":"status"})).await;
    assert_eq!(status["result"]["pendingAccountId"], first_id.as_str());
    assert_eq!(status["result"]["activeAccountId"], second.as_str());
    assert_eq!(
        status["result"]["accountSwitch"],
        json!({"state": "queued", "accountId": first_id})
    );
    bridge.shutdown().await;
    runtime.shutdown().await;
}
