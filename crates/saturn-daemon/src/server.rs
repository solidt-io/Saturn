use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use axum::Router;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use futures_util::{FutureExt, SinkExt, StreamExt};
use saturn_base::paths::Paths;
use saturn_base::protocol::RpcRequest;
use saturn_base::token::ensure_token;
use serde_json::{Value, json};
use subtle::ConstantTimeEq;
use tokio::net::TcpListener;

use crate::core::Core;
use crate::emit::{Client, Emitter};

pub struct Daemon {
    pub core: Arc<Core>,
    pub port: u16,
    shutdown: tokio::sync::oneshot::Sender<()>,
    task: tokio::task::JoinHandle<()>,
}

impl Daemon {
    pub async fn close(self) {
        let _ = self.shutdown.send(());
        self.core.emitter().close_all();
        self.core.shutdown();
        let _ = self.task.await;
    }
}

#[derive(Clone)]
struct App {
    core: Arc<Core>,
    token: Arc<String>,
}

static NEXT: AtomicU64 = AtomicU64::new(1);

/// Methods that must run in the order they arrive: keystrokes and resizes for one terminal.
fn in_order(method: &str) -> bool {
    matches!(
        method,
        "pty.input" | "pty.resize" | "pty.attach" | "pty.detach" | "mcp.open" | "mcp.close"
    )
}

pub async fn start_daemon(p: Paths, host: &str, port: u16) -> anyhow::Result<Daemon> {
    start_daemon_with_options(p, host, port, false).await
}

pub async fn start_daemon_with_options(
    p: Paths,
    host: &str,
    port: u16,
    disable_rune: bool,
) -> anyhow::Result<Daemon> {
    bind_daemon(
        p,
        host,
        port,
        BindOptions {
            disable_rune,
            also_loopback: false,
        },
    )
    .await
}

#[derive(Default)]
pub struct BindOptions {
    pub disable_rune: bool,
    pub also_loopback: bool,
}

/// A phone can use one private interface while the local CLI and desktop
/// keep their localhost defaults. Bind both before starting any services.
pub async fn bind_daemon(
    p: Paths,
    host: &str,
    port: u16,
    BindOptions {
        disable_rune,
        also_loopback,
    }: BindOptions,
) -> anyhow::Result<Daemon> {
    let token = ensure_token(&p)?;
    let listener = TcpListener::bind((host, port)).await?;
    let address = listener.local_addr()?;
    let actual = address.port();
    let mut listeners = vec![listener];
    if also_loopback {
        anyhow::ensure!(
            !address.ip().is_unspecified(),
            "Use --also-loopback with a specific address, such as a private VPN IP"
        );
        let local = SocketAddr::from(([127, 0, 0, 1], actual));
        if address != local {
            let extra = TcpListener::bind(local).await.map_err(|error| {
                anyhow::anyhow!("Cannot bind the additional listener on {local} ({error})")
            })?;
            listeners.push(extra);
        }
    }
    let core = Core::with_options(p, Arc::new(Emitter::default()), disable_rune)?;
    core.listening(host, actual);
    core.sync_relay();
    let app = App {
        core: core.clone(),
        token: Arc::new(token),
    };
    let router = Router::new()
        .route("/health", get(health))
        .route("/", get(root))
        .fallback(|| async { StatusCode::NOT_FOUND })
        .with_state(app)
        .merge(saturn_hub::api::router(core.hub.clone()));
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let task = tokio::spawn(async move {
        let shutdown = async move {
            let _ = rx.await;
        }
        .shared();
        let servers = listeners.into_iter().map(|listener| {
            let service = router
                .clone()
                .into_make_service_with_connect_info::<SocketAddr>();
            let shutdown = shutdown.clone();
            async move {
                let _ = axum::serve(listener, service)
                    .with_graceful_shutdown(shutdown)
                    .await;
            }
        });
        futures_util::future::join_all(servers).await;
    });
    Ok(Daemon {
        core,
        port: actual,
        shutdown: tx,
        task,
    })
}

async fn health(State(app): State<App>) -> Response {
    axum::Json(json!({ "ok": true, "machine": app.core.config().machine })).into_response()
}

async fn root(
    State(app): State<App>,
    Query(q): Query<HashMap<String, String>>,
    headers: axum::http::HeaderMap,
    ws: Result<WebSocketUpgrade, axum::extract::ws::rejection::WebSocketUpgradeRejection>,
) -> Response {
    let Ok(ws) = ws else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let phone = q.get("notifications").is_some_and(|v| v == "1");
    let given = if phone {
        headers
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .unwrap_or("")
    } else {
        q.get("token").map(String::as_str).unwrap_or("")
    };
    let ok =
        given.len() == app.token.len() && bool::from(given.as_bytes().ct_eq(app.token.as_bytes()));
    if !ok {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    if phone {
        let after = q.get("epoch").zip(q.get("seq")).and_then(|(epoch, seq)| {
            Some(crate::push::Cursor {
                epoch: epoch.clone(),
                seq: seq.parse().ok()?,
            })
        });
        let previews = q.get("previews").is_some_and(|v| v == "1");
        return ws
            .max_message_size(128)
            .max_frame_size(128)
            .on_upgrade(move |socket| notifications(app.core, socket, after, previews));
    }
    ws.max_message_size(16 * 1024 * 1024)
        .max_frame_size(16 * 1024 * 1024)
        .on_upgrade(move |socket| serve(app.core, socket))
}

// A phone only needs notification packets. Never attach this socket to
// the chat/terminal emitter or accept arbitrary RPCs on it.
async fn notifications(
    core: Arc<Core>,
    mut socket: WebSocket,
    after: Option<crate::push::Cursor>,
    previews: bool,
) {
    let (snapshot, mut live) = core.push.subscribe_phone(after);
    drop(core);
    let initial = json!({"cursor":snapshot.cursor, "notes":snapshot.notes});
    if socket
        .send(Message::Text(initial.to_string().into()))
        .await
        .is_err()
    {
        return;
    }
    loop {
        let packet = tokio::select! {
            result = live.recv() => {
                // A slow phone reconnects from its last received cursor.
                let Ok((cursor,note)) = result else { break };
                let note = if previews {note} else {note.generic()};
                json!({"cursor":cursor,"notes":[note]})
            },
            message = socket.recv() => match message {
                Some(Ok(Message::Text(t))) if t.as_str() == "test" => json!({"test":true}),
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
                _ => break,
            }
        };
        if socket
            .send(Message::Text(packet.to_string().into()))
            .await
            .is_err()
        {
            break;
        }
    }
}

async fn serve(core: Arc<Core>, socket: WebSocket) {
    let (mut sink, mut stream) = socket.split();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    let client = Arc::new(Client {
        uploads: Default::default(),
        id: NEXT.fetch_add(1, Ordering::Relaxed),
        tx,
        attached: Default::default(),
        relay: Default::default(),
    });
    core.emitter().add(client.clone());
    let writer = tokio::spawn(async move {
        while let Some(msg) = rx.recv().await {
            if sink.send(Message::Text(msg.into())).await.is_err() {
                break;
            }
        }
        let _ = sink.close().await;
    });
    let mut terminals = crate::terminal_link::Terminals::default();
    while let Some(Ok(msg)) = stream.next().await {
        let raw = match msg {
            Message::Text(t) => t.to_string(),
            Message::Binary(b) => String::from_utf8_lossy(&b).into_owned(),
            Message::Close(_) => break,
            _ => continue,
        };
        let Ok(req) = serde_json::from_str::<RpcRequest>(&raw) else {
            continue;
        };
        if core.mcp.bound(client.id)
            && !matches!(req.method.as_str(), "mcp.request" | "mcp.changes" | "mcp.cancel" | "mcp.close")
        {
            let _ = client.tx.send(json!({"id": req.id, "error": {"message": "An MCP adapter cannot administer Saturn"}}).to_string());
            continue;
        }
        if req.method == "hub.pty" {
            let result = terminals
                .call(&core, &client, req.params.unwrap_or_default())
                .await;
            let reply = match result {
                Ok(value) => json!({"id": req.id, "result": value}),
                Err(error) => json!({"id": req.id, "error": {"message": error.to_string()}}),
            };
            let _ = client.tx.send(reply.to_string());
        } else if in_order(&req.method) {
            handle(&core, &client, req).await;
        } else {
            let (core, client) = (core.clone(), client.clone());
            tokio::spawn(async move { handle(&core, &client, req).await });
        }
    }
    core.mcp.disconnect(client.id);
    core.emitter().remove(client.id);
    drop(client);
    writer.abort();
}

async fn handle(core: &Arc<Core>, c: &Arc<Client>, req: RpcRequest) {
    let params = req
        .params
        .clone()
        .filter(|v| !v.is_null())
        .unwrap_or_else(|| json!({}));
    let id_param = params.get("id").and_then(Value::as_str).map(str::to_string);
    if req.method == "hub.environments" {
        c.relay.store(true, Ordering::Relaxed);
    }
    let result = if req.method.starts_with("mcp.") {
        core.clone().handle_mcp(c.id, &req.method, params).await
    } else {
        core.clone().handle_client(&req.method, params, &c.uploads).await
    };
    let reply = match result {
        Ok(result) => {
            if let Some(id) = id_param {
                if req.method == "pty.attach" {
                    c.attached.lock().unwrap().insert(id);
                } else if req.method == "pty.detach" {
                    c.attached.lock().unwrap().remove(&id);
                }
            }
            json!({ "id": req.id, "result": result })
        }
        Err(e) => json!({ "id": req.id, "error": { "message": e.to_string() } }),
    };
    if let Ok(s) = serde_json::to_string(&reply) {
        let _ = c.tx.send(s);
    }
}
