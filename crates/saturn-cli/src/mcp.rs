//! MCP stdio adapter. The authenticated owning daemon resolves all tools,
//! prompts, resources and instructions and binds them to a single session.
mod profile;
#[cfg(test)]
mod tests;

use crate::client::SaturnClient;
use futures_util::{StreamExt, future::BoxFuture, stream::FuturesUnordered};
pub(crate) use profile::command;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::future::Future;
use std::io;
use std::time::Duration;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::mpsc;

const VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];
const MAX_FRAME: usize = 1024 * 1024;

pub trait Rpc: Sync {
    fn call(
        &self,
        method: &str,
        params: Value,
    ) -> impl Future<Output = anyhow::Result<Value>> + Send;

    fn watch(&self, signal: mpsc::Sender<()>) -> Box<dyn FnOnce() + Send> {
        Box::new(move || drop(signal))
    }
}

impl Rpc for SaturnClient {
    fn call(
        &self,
        method: &str,
        params: Value,
    ) -> impl Future<Output = anyhow::Result<Value>> + Send {
        SaturnClient::call(self, method, params)
    }
    fn watch(&self, signal: mpsc::Sender<()>) -> Box<dyn FnOnce() + Send> {
        let subscriptions = [
            "mcp.changed",
            "config.changed",
            "wiki.changed",
            "bots.changed",
        ]
        .map(|event| {
            let tx = signal.clone();
            self.on(event, move |_| {
                let _ = tx.try_send(());
            })
        });
        Box::new(move || {
            for unsubscribe in subscriptions {
                unsubscribe();
            }
        })
    }
}

fn error(id: &Value, code: i32, message: &str) -> Value {
    json!({"id":id,"error":{"code":code,"message":message}})
}

async fn send<W: AsyncWrite + Unpin>(out: &mut W, mut msg: Value) -> io::Result<()> {
    msg["jsonrpc"] = json!("2.0");
    let mut bytes = serde_json::to_vec(&msg)?;
    bytes.push(b'\n');
    out.write_all(&bytes).await?;
    out.flush().await
}

enum Incoming {
    Reply(Value, anyhow::Result<Value>),
    Changes(anyhow::Result<Value>),
    Cancelled,
}

#[derive(Default, PartialEq, Eq)]
enum Phase {
    #[default]
    Start,
    Initializing,
    Ready,
    // Older Saturn clients omit clientInfo/capabilities or send tools/list
    // directly. Do not send these clients unsolicited notifications.
    Legacy,
}

struct Session<'a, C> {
    client: &'a C,
    opened: Value,
    phase: Phase,
    seen: HashSet<String>,
    pending: HashSet<String>,
    cancelled: HashSet<String>,
    inflight: FuturesUnordered<BoxFuture<'a, Incoming>>,
    refreshing: bool,
}

impl<C: Rpc> Session<'_, C> {
    fn input(&mut self, frame: Value) -> Option<Value> {
        let id = &frame["id"];
        let Some(method) = frame["method"]
            .as_str()
            .filter(|_| frame["jsonrpc"] == "2.0")
        else {
            return Some(error(&Value::Null, -32600, "Invalid JSON-RPC request"));
        };
        let params = frame
            .get("params")
            .filter(|p| !p.is_null())
            .cloned()
            .unwrap_or_else(|| json!({}));
        let client = self.client;
        let connection = &self.opened["connectionId"];
        if frame.get("id").is_none() {
            match method {
                "notifications/initialized"
                    if matches!(self.phase, Phase::Initializing | Phase::Legacy) =>
                {
                    self.phase = Phase::Ready
                }
                "notifications/cancelled" => {
                    let request = &params["requestId"];
                    let key = request.to_string();
                    if self.pending.contains(&key) && self.cancelled.insert(key) {
                        let cancel = json!({"connectionId":connection,"requestId":request});
                        self.inflight.push(Box::pin(async move {
                            let _ = client.call("mcp.cancel", cancel).await;
                            Incoming::Cancelled
                        }));
                    }
                }
                _ => {}
            }
            return None;
        }
        if !(id.is_i64() || id.is_u64() || id.as_str().is_some_and(|s| s.len() <= 256)) {
            return Some(error(&Value::Null, -32600, "Invalid request id"));
        }
        if self.seen.len() >= 65536 || !self.seen.insert(id.to_string()) {
            return Some(error(
                id,
                -32600,
                "Request id already used or connection limit reached",
            ));
        }
        if !params.is_object() {
            return Some(error(id, -32602, "Expected named parameters"));
        }
        match method {
            "ping" => Some(json!({"id":id,"result":{}})),
            "initialize" if self.phase == Phase::Start => {
                let requested = params["protocolVersion"].as_str().unwrap_or_default();
                let version = if VERSIONS.contains(&requested) {
                    requested
                } else {
                    VERSIONS[0]
                };
                self.phase =
                    if params.get("clientInfo").is_some() || params.get("capabilities").is_some() {
                        Phase::Initializing
                    } else {
                        Phase::Legacy
                    };
                Some(json!({"id":id,"result":{
                    "protocolVersion":version,
                    "capabilities":self.opened["capabilities"],
                    "serverInfo":{"name":"saturn","version":env!("CARGO_PKG_VERSION")},
                    "instructions":self.opened["instructions"]
                }}))
            }
            "initialize" => Some(error(id, -32600, "Already initialized")),
            _ if self.phase == Phase::Initializing => {
                Some(error(id, -32002, "Send notifications/initialized first"))
            }
            "tools/list"
            | "tools/call"
            | "resources/list"
            | "resources/read"
            | "resources/templates/list"
            | "prompts/list"
            | "prompts/get" => {
                if self.phase == Phase::Start {
                    if method != "tools/list" {
                        return Some(error(id, -32002, "Initialize first"));
                    }
                    self.phase = Phase::Legacy;
                }
                if self.pending.len() >= 32 {
                    return Some(error(id, -32000, "Too many concurrent MCP requests"));
                }
                let request = json!({"connectionId":connection,"requestId":id,"method":method,"params":params});
                self.pending.insert(id.to_string());
                let id = id.clone();
                self.inflight.push(Box::pin(async move {
                    Incoming::Reply(id, client.call("mcp.request", request).await)
                }));
                None
            }
            _ => Some(error(id, -32601, "Method not found")),
        }
    }

    fn changes(&mut self) {
        if self.phase != Phase::Ready || self.refreshing {
            return;
        }
        self.refreshing = true;
        let client = self.client;
        let request = json!({"connectionId":self.opened["connectionId"]});
        self.inflight.push(Box::pin(async move {
            Incoming::Changes(client.call("mcp.changes", request).await)
        }));
    }

    async fn serve<R: AsyncBufRead + Unpin, W: AsyncWrite + Unpin>(
        &mut self,
        mut input: R,
        mut output: W,
        mut signal: mpsc::Receiver<()>,
    ) -> io::Result<()> {
        let mut line = vec![];
        let mut periodic = tokio::time::interval(Duration::from_secs(15));
        periodic.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            let mut reader = (&mut input).take((MAX_FRAME + 1 - line.len()) as u64);
            tokio::select! {
                n=reader.read_until(b'\n',&mut line)=>{
                    if n?==0{return Ok(())}
                    if line.len()>MAX_FRAME{
                        send(&mut output,error(&Value::Null,-32600,"MCP request exceeds 1 MiB")).await?;
                        return Ok(());
                    }
                    if !line.iter().all(u8::is_ascii_whitespace){
                        match serde_json::from_slice::<Value>(&line){
                            Ok(frame)=>if let Some(reply)=self.input(frame){send(&mut output,reply).await?;},
                            Err(_)=>send(&mut output,error(&Value::Null,-32700,"Parse error")).await?,
                        }
                    }
                    line.clear();
                }
                Some(())=signal.recv(),if self.phase==Phase::Ready && !self.refreshing=>self.changes(),
                _=periodic.tick(),if self.phase==Phase::Ready && !self.refreshing=>self.changes(),
                Some(response)=self.inflight.next(),if !self.inflight.is_empty()=>{
                    match response{
                        Incoming::Reply(id,reply)=>{
                            self.pending.remove(&id.to_string());
                            if self.cancelled.remove(&id.to_string()){continue}
                            let mut body=match reply{
                                Ok(value) if value.get("result").is_some() || value.get("error").is_some()=>value,
                                Ok(_)=>error(&id,-32603,"Invalid daemon reply"),
                                Err(e)=>error(&id,-32603,&e.to_string()),
                            };
                            body["id"]=id;
                            send(&mut output,body).await?;
                        }
                        Incoming::Changes(result)=>{
                            self.refreshing=false;
                            if let Ok(result)=result{
                                for method in result["notifications"].as_array().into_iter().flatten().filter_map(Value::as_str){
                                    send(&mut output,json!({"method":method})).await?;
                                }
                            }
                        }
                        Incoming::Cancelled=>{}
                    }
                }
            }
        }
    }
}

pub async fn serve_mcp<C: Rpc, R: AsyncBufRead + Unpin, W: AsyncWrite + Unpin>(
    client: &C,
    parent: &str,
    input: R,
    output: W,
) -> io::Result<()> {
    let (tx, rx) = mpsc::channel(1);
    let opened = client
        .call("mcp.open", json!({"sessionId":parent}))
        .await
        .map_err(io::Error::other)?;
    let close = json!({"connectionId":opened["connectionId"]});
    let unsubscribe = client.watch(tx);
    let mut session = Session {
        client,
        opened,
        phase: Phase::Start,
        seen: HashSet::new(),
        pending: HashSet::new(),
        cancelled: HashSet::new(),
        inflight: FuturesUnordered::new(),
        refreshing: false,
    };
    let status = session.serve(input, output, rx).await;
    unsubscribe();
    drop(session);
    let _ = tokio::time::timeout(Duration::from_millis(750), client.call("mcp.close", close)).await;
    status
}
