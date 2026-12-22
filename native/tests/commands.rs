use zagsip_core::runtime::{Caller, Command, CommandError, Outcome, Runtime};

#[tokio::test]
async fn typed_status_requires_desktop_grant_for_mcp_callers() {
    let folder = tempfile::tempdir().unwrap();
    let runtime = Runtime::new(folder.path().into(), |_| {}).await.unwrap();
    assert!(matches!(
        runtime.execute(Command::Status, Caller::Mcp).await,
        Err(CommandError::AccessDisabled)
    ));
    let Outcome::Status(status) = runtime
        .execute(Command::Status, Caller::Desktop)
        .await
        .unwrap()
    else {
        panic!("Status must return a typed snapshot");
    };
    assert_eq!(status.engine, "offline");
    runtime.shutdown().await;
}

#[tokio::test]
async fn typed_log_query_returns_the_latest_matching_diagnostics() {
    let folder = tempfile::tempdir().unwrap();
    let runtime = Runtime::new(folder.path().into(), |_| {}).await.unwrap();
    runtime
        .execute(Command::SetMcp { enabled: true }, Caller::Desktop)
        .await
        .unwrap();
    runtime
        .execute(Command::SetMcp { enabled: false }, Caller::Desktop)
        .await
        .unwrap();
    let Outcome::Logs(logs) = runtime
        .execute(
            Command::Logs(zagsip_core::runtime::LogQuery {
                query: "AI ACCESS".into(),
                direction: "system".into(),
                limit: 1,
                ..Default::default()
            }),
            Caller::Desktop,
        )
        .await
        .unwrap()
    else {
        panic!("Expected logs")
    };
    assert_eq!(
        logs.iter().map(|l| l.summary.as_str()).collect::<Vec<_>>(),
        ["AI access disabled from desktop"]
    );
    runtime.shutdown().await;
}

#[tokio::test]
async fn desktop_preference_changes_return_typed_values_and_survive_restart() {
    let folder = tempfile::tempdir().unwrap();
    let runtime = Runtime::new(folder.path().into(), |_| {}).await.unwrap();
    assert!(matches!(
        runtime
            .execute(Command::SetAutoConnect { enabled: false }, Caller::Desktop)
            .await
            .unwrap(),
        Outcome::Preferences {
            auto_connect: false
        }
    ));
    runtime.shutdown().await;
    let runtime = Runtime::new(folder.path().into(), |_| {}).await.unwrap();
    assert!(matches!(
        runtime
            .execute(Command::Preferences, Caller::Desktop)
            .await
            .unwrap(),
        Outcome::Preferences {
            auto_connect: false
        }
    ));
    runtime.shutdown().await;
}

#[tokio::test]
async fn desktop_grant_allows_status_but_cannot_be_changed_by_mcp() {
    let folder = tempfile::tempdir().unwrap();
    let runtime = Runtime::new(folder.path().into(), |_| {}).await.unwrap();
    assert!(matches!(
        runtime
            .execute(Command::SetMcp { enabled: true }, Caller::Desktop)
            .await
            .unwrap(),
        Outcome::McpAccess { enabled: true }
    ));
    assert!(matches!(
        runtime
            .execute(Command::SetMcp { enabled: false }, Caller::Mcp)
            .await,
        Err(CommandError::UnavailableThroughMcp)
    ));
    let Outcome::Status(status) = runtime.execute(Command::Status, Caller::Mcp).await.unwrap()
    else {
        panic!("Expected status")
    };
    assert!(status.mcp_enabled);
    runtime.shutdown().await;
}

#[tokio::test]
async fn engine_user_agent_cannot_inject_sip_headers() {
    let folder = tempfile::tempdir().unwrap();
    let runtime = Runtime::new(folder.path().into(), |_| {}).await.unwrap();
    let error = runtime
        .execute(
            Command::Connect(zagsip_core::model::EngineSettings {
                user_agent: "ZagSIP\r\nX-Injected: yes".into(),
            }),
            Caller::Desktop,
        )
        .await
        .unwrap_err();
    assert!(
        matches!(&error, CommandError::InvalidConfiguration(message) if message.contains("User-Agent")),
        "{error}"
    );
    runtime.shutdown().await;
}
