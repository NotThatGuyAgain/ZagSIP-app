//! Authenticated local MCP adapter. The application owns this independently of Runtime.
use crate::runtime::{Caller, CommandError, Runtime};
use axum::{
    extract::{DefaultBodyLimit, Request, State},
    http::StatusCode,
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Weak,
};
use tokio::{net::TcpListener, sync::watch, task::JoinHandle};
use uuid::Uuid;

mod wire;

#[derive(Clone)]
struct Connection {
    runtime: Weak<Runtime>,
    stopping: watch::Receiver<bool>,
    token: String,
    discovery: PathBuf,
}

pub struct Bridge {
    discovery: PathBuf,
    token: String,
    server: Option<JoinHandle<()>>,
    stopping: watch::Sender<bool>,
}

impl Bridge {
    pub async fn start(runtime: Weak<Runtime>, directory: PathBuf) -> Result<Self, String> {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|e| e.to_string())?;
        let address = listener.local_addr().map_err(|e| e.to_string())?;
        let token = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
        let discovery = directory.join("mcp.json");
        fs::write(&discovery, serde_json::to_vec_pretty(&json!({
            "url": format!("http://{address}/dispatch"), "token": token, "pid": std::process::id()
        })).unwrap()).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&discovery, fs::Permissions::from_mode(0o600))
                .map_err(|e| e.to_string())?;
        }
        let (stopping, stopped) = watch::channel(false);
        let connection = Connection {
            runtime,
            stopping: stopped,
            token: token.clone(),
            discovery: discovery.clone(),
        };
        let router = Router::new()
            .route("/dispatch", post(remote_dispatch))
            .layer(DefaultBodyLimit::max(8192))
            .route_layer(middleware::from_fn_with_state(
                connection.clone(),
                authorize,
            ))
            .with_state(connection);
        let server = tokio::spawn(async move {
            if let Err(error) = axum::serve(listener, router).await {
                eprintln!("Local MCP listener stopped: {error}");
            }
        });
        Ok(Self {
            discovery,
            token,
            server: Some(server),
            stopping,
        })
    }

    pub fn discovery_path(&self) -> &Path {
        &self.discovery
    }

    /// Resolve an installed source adapter. An explicit checkout overrides discovery
    /// from the current directory and build checkout; no placeholder paths are emitted.
    pub fn client_configuration(&self, checkout: Option<&Path>) -> Result<Value, String> {
        let candidates = match checkout {
            Some(path) => vec![path.to_path_buf()],
            None => std::env::current_dir()
                .ok()
                .into_iter()
                .chain(
                    Path::new(env!("CARGO_MANIFEST_DIR"))
                        .parent()
                        .map(Path::to_path_buf),
                )
                .collect(),
        };
        let root = candidates.into_iter()
            .filter_map(|path| std::path::absolute(path).ok())
            .find(|path| path.join("mcp/index.ts").is_file()
                && path.join("node_modules/tsx/dist/loader.mjs").is_file())
            .ok_or("MCP configuration unavailable: open a ZagSIP checkout containing mcp/index.ts and run npm install to install the tsx loader. You can then run npm run mcp with ZAGSIP_DISCOVERY set to the discovery path shown above.")?;
        let loader = url::Url::from_file_path(root.join("node_modules/tsx/dist/loader.mjs"))
            .map_err(|_| "MCP configuration unavailable: the tsx loader path cannot be converted to a file URL")?;
        Ok(json!({"mcpServers":{"zagsip":{
            "command":"node",
            "args":["--import",loader.as_str(),root.join("mcp/index.ts")],
            "env":{"ZAGSIP_DISCOVERY":self.discovery}
        }}}))
    }

    pub async fn shutdown(&mut self) {
        self.stopping.send_replace(true);
        if let Some(server) = self.server.take() {
            server.abort();
            let _ = server.await;
        }
        self.remove_discovery();
    }

    fn remove_discovery(&self) {
        let owned = fs::read(&self.discovery)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .is_some_and(|value| value["token"].as_str() == Some(&self.token));
        if owned {
            let _ = fs::remove_file(&self.discovery);
        }
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        self.stopping.send_replace(true);
        if let Some(server) = self.server.take() {
            server.abort();
        }
        self.remove_discovery();
    }
}

async fn authorize(State(connection): State<Connection>, request: Request, next: Next) -> Response {
    let headers = request.headers();
    if headers.contains_key("origin")
        || headers.get("authorization").and_then(|v| v.to_str().ok())
            != Some(format!("Bearer {}", connection.token).as_str())
    {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({"error":"Invalid local authorization"})),
        )
            .into_response();
    }
    next.run(request).await
}

async fn remote_dispatch(
    State(mut connection): State<Connection>,
    Json(request): Json<wire::Request>,
) -> (StatusCode, Json<Value>) {
    let Some(runtime) = connection.runtime.upgrade() else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({"error":"Desktop is shutting down"})),
        );
    };
    if runtime.is_shutdown() {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({"error":"Desktop is shutting down"})),
        );
    }
    let dispatch = async {
        if !runtime.snapshot().mcp_enabled {
            Err(CommandError::AccessDisabled)
        } else {
            match wire::decode(request) {
                Ok(command) => runtime.execute(command, Caller::Mcp).await,
                Err(error) => Err(error),
            }
        }
    };
    let result = tokio::select! {
        biased;
        _ = connection.stopping.changed() => {
            return (StatusCode::SERVICE_UNAVAILABLE, Json(json!({"error":"Bridge is shutting down; an in-flight action may have occurred"})));
        }
        result = dispatch => result,
    };
    match result {
        Ok(result) => (
            StatusCode::OK,
            Json(json!({"result":wire::encode(result, &connection.discovery)})),
        ),
        Err(error) => (
            if error == CommandError::ShuttingDown {
                StatusCode::SERVICE_UNAVAILABLE
            } else {
                StatusCode::BAD_REQUEST
            },
            Json(json!({"error":error.to_string()})),
        ),
    }
}
