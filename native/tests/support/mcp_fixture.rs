//! Own a real runtime/HTTP bridge for the TypeScript MCP contract test.
//! The external engine is an injected intent fixture; the runtime/bridge are real.
use serde_json::json;
use std::{io::Write, path::PathBuf};
use tokio::io::AsyncReadExt;
use zagsip_core::{
    bridge::Bridge,
    model::EngineSettings,
    runtime::{Caller, Command, Runtime},
};

#[tokio::main]
async fn main() {
    let arguments: Vec<_> = std::env::args_os().collect();
    let directory = PathBuf::from(&arguments[1]);
    std::fs::create_dir_all(&directory).unwrap();
    let settings = EngineSettings::default();
    zagsip_core::account::save(&directory, &settings, serde_json::from_value(json!({"server":"example.test","username":"test","password":"fixture-only","transport":"udp"})).unwrap()).unwrap();
    let runtime = Runtime::new_with_factory(
        directory.clone(),
        |_| {},
        std::sync::Arc::new(zagsip_core::baresip::fixture::Fixture::default()),
    )
    .await
    .unwrap();
    let mut bridge = Bridge::start(std::sync::Arc::downgrade(&runtime), directory.clone())
        .await
        .unwrap();
    runtime
        .execute(Command::Connect(settings), Caller::Desktop)
        .await
        .unwrap();
    runtime
        .execute(Command::SetMcp { enabled: true }, Caller::Desktop)
        .await
        .unwrap();
    let catalog: Vec<_> = Command::CATALOG
        .iter()
        .filter_map(|info| {
            info.tool
                .map(|tool| json!({ "method": info.method, "tool": tool }))
        })
        .collect();
    println!(
        "{}",
        json!({ "discovery": directory.join("mcp.json"), "catalog": catalog })
    );
    std::io::stdout().flush().unwrap();
    let _ = tokio::io::stdin().read_to_end(&mut Vec::new()).await;
    bridge.shutdown().await;
    runtime.shutdown().await;
}
