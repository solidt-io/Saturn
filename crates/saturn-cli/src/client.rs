//! A websocket RPC client for saturnd: requests are `{id, method, params}`, answers `{id, result}` or
//! `{id, error: {message}}`, and events `{event, data}`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message;
use url::Url;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ClientState {
    Connecting,
    Open,
    #[default]
    Closed,
}

type Handler = Arc<dyn Fn(&Value) + Send + Sync>;
type StateHandler = Arc<dyn Fn(ClientState) + Send + Sync>;
type Pending = Box<dyn FnOnce(Result<Value, String>) + Send>;

#[derive(Default)]
struct Shared {
    conn: Option<mpsc::UnboundedSender<Message>>,
    /// Bumped on every connection, so a reader that ends late cannot tear down its successor.
    generation: u64,
    pending: HashMap<u64, Pending>,
    handlers: HashMap<String, Vec<(u64, Handler)>>,
    state_handlers: Vec<(u64, StateHandler)>,
    state: ClientState,
    retry: Option<tokio::task::JoinHandle<()>>,
    closed_by_user: bool,
}

struct Inner {
    url: String,
    reconnect: bool,
    seq: AtomicU64,
    next_handler: AtomicU64,
    shared: Mutex<Shared>,
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn set_state(&self, s: ClientState) {
        let handlers: Vec<StateHandler> = {
            let mut g = self.lock();
            g.state = s;
            g.state_handlers.iter().map(|(_, h)| h.clone()).collect()
        };
        for h in handlers {
            h(s);
        }
    }
}

#[derive(Clone)]
pub struct SaturnClient {
    inner: Arc<Inner>,
}

impl SaturnClient {
    pub fn new(url: &str, token: Option<&str>, reconnect: bool) -> anyhow::Result<Self> {
        let mut u = Url::parse(url)?;
        if let Some(t) = token.filter(|t| !t.is_empty()) {
            set_param(&mut u, "token", t);
        }
        Ok(Self {
            inner: Arc::new(Inner {
                url: u.to_string(),
                reconnect,
                seq: AtomicU64::new(0),
                next_handler: AtomicU64::new(0),
                shared: Mutex::default(),
            }),
        })
    }

    pub fn url(&self) -> &str {
        &self.inner.url
    }

    pub fn reconnect(&self) -> bool {
        self.inner.reconnect
    }

    pub fn state(&self) -> ClientState {
        self.inner.lock().state
    }

    pub async fn connect(&self) -> anyhow::Result<()> {
        connect(&self.inner).await
    }

    pub fn close(&self) {
        let conn = {
            let mut g = self.inner.lock();
            g.closed_by_user = true;
            if let Some(r) = g.retry.take() {
                r.abort();
            }
            g.conn.take()
        };
        if let Some(c) = conn {
            let _ = c.send(Message::Close(None));
        }
    }

    pub async fn call(&self, method: &str, params: Value) -> anyhow::Result<Value> {
        let (tx, rx) = oneshot::channel();
        self.call_then(method, params, move |r| {
            let _ = tx.send(r);
        });
        match rx.await {
            Ok(r) => r.map_err(|message| anyhow::anyhow!(message)),
            Err(_) => Err(anyhow::anyhow!("connection closed")),
        }
    }

    /// Calls `f` with the answer before any later message is read, so an answer and the events around it keep the
    /// order saturnd sent them in.
    pub fn call_then(
        &self,
        method: &str,
        params: Value,
        f: impl FnOnce(Result<Value, String>) + Send + 'static,
    ) {
        let id = self.inner.seq.fetch_add(1, Ordering::Relaxed) + 1;
        let request = json!({ "id": id, "method": method, "params": params }).to_string();
        let refused: Pending = {
            let mut g = self.inner.lock();
            match g.conn.clone() {
                None => Box::new(f),
                Some(conn) => {
                    g.pending.insert(id, Box::new(f));
                    if conn.send(Message::text(request)).is_ok() {
                        return;
                    }
                    match g.pending.remove(&id) {
                        Some(p) => p,
                        None => return,
                    }
                }
            }
        };
        refused(Err("not connected to saturnd".into()));
    }

    pub async fn call_as<T: DeserializeOwned>(
        &self,
        method: &str,
        params: Value,
    ) -> anyhow::Result<T> {
        let v = self.call(method, params).await?;
        serde_json::from_value(v).map_err(|e| anyhow::anyhow!("unexpected answer to {method}: {e}"))
    }

    /// Calls `f` with the data of every `event`; the returned closure unsubscribes.
    pub fn on(
        &self,
        event: &str,
        f: impl Fn(&Value) + Send + Sync + 'static,
    ) -> impl FnOnce() + Send + 'static {
        let id = self.inner.next_handler.fetch_add(1, Ordering::Relaxed);
        self.inner
            .lock()
            .handlers
            .entry(event.to_string())
            .or_default()
            .push((id, Arc::new(f)));
        let weak = Arc::downgrade(&self.inner);
        let event = event.to_string();
        move || {
            if let Some(inner) = weak.upgrade()
                && let Some(list) = inner.lock().handlers.get_mut(&event)
            {
                list.retain(|(x, _)| *x != id);
            }
        }
    }

    pub fn on_state(
        &self,
        f: impl Fn(ClientState) + Send + Sync + 'static,
    ) -> impl FnOnce() + Send + 'static {
        let id = self.inner.next_handler.fetch_add(1, Ordering::Relaxed);
        self.inner.lock().state_handlers.push((id, Arc::new(f)));
        let weak = Arc::downgrade(&self.inner);
        move || {
            if let Some(inner) = weak.upgrade() {
                inner.lock().state_handlers.retain(|(x, _)| *x != id);
            }
        }
    }
}

async fn connect(inner: &Arc<Inner>) -> anyhow::Result<()> {
    inner.lock().closed_by_user = false;
    inner.set_state(ClientState::Connecting);
    let ws = match tokio_tungstenite::connect_async(inner.url.as_str()).await {
        Ok((ws, _)) => ws,
        Err(_) => {
            inner.set_state(ClientState::Closed);
            schedule_retry(inner);
            anyhow::bail!("could not connect to {}", redact(&inner.url));
        }
    };
    let (mut sink, mut stream) = ws.split();
    let (tx, mut rx) = mpsc::unbounded_channel::<Message>();
    let generation = {
        let mut g = inner.lock();
        g.generation += 1;
        g.conn = Some(tx);
        g.generation
    };
    tokio::spawn(async move {
        while let Some(m) = rx.recv().await {
            let last = matches!(m, Message::Close(_));
            if sink.send(m).await.is_err() || last {
                break;
            }
        }
        let _ = sink.close().await;
    });
    inner.set_state(ClientState::Open);
    let weak = Arc::downgrade(inner);
    tokio::spawn(async move {
        while let Some(Ok(msg)) = stream.next().await {
            let text = match msg {
                Message::Text(t) => t.as_str().to_string(),
                Message::Binary(b) => String::from_utf8_lossy(&b).into_owned(),
                Message::Close(_) => break,
                _ => continue,
            };
            let Some(inner) = weak.upgrade() else { return };
            receive(&inner, &text);
        }
        if let Some(inner) = weak.upgrade() {
            closed(&inner, generation);
        }
    });
    Ok(())
}

fn closed(inner: &Arc<Inner>, generation: u64) {
    let pending: Vec<Pending> = {
        let mut g = inner.lock();
        if g.generation != generation {
            return;
        }
        g.conn = None;
        g.pending.drain().map(|(_, p)| p).collect()
    };
    for p in pending {
        p(Err("connection closed".into()));
    }
    inner.set_state(ClientState::Closed);
    schedule_retry(inner);
}

fn schedule_retry(inner: &Arc<Inner>) {
    if !inner.reconnect || inner.lock().closed_by_user {
        return;
    }
    let weak: Weak<Inner> = Arc::downgrade(inner);
    let task = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(1)).await;
        if let Some(inner) = weak.upgrade() {
            let _ = connect(&inner).await;
        }
    });
    if let Some(old) = inner.lock().retry.replace(task) {
        old.abort();
    }
}

fn receive(inner: &Inner, raw: &str) {
    let Ok(msg) = serde_json::from_str::<Value>(raw) else {
        return;
    };
    if let Some(event) = msg.get("event") {
        let data = msg.get("data").cloned().unwrap_or(Value::Null);
        let handlers: Vec<Handler> = event
            .as_str()
            .and_then(|e| {
                inner
                    .lock()
                    .handlers
                    .get(e)
                    .map(|l| l.iter().map(|(_, h)| h.clone()).collect())
            })
            .unwrap_or_default();
        for h in handlers {
            h(&data);
        }
        return;
    }
    let Some(id) = msg.get("id").and_then(Value::as_u64) else {
        return;
    };
    let Some(p) = inner.lock().pending.remove(&id) else {
        return;
    };
    let reply = match msg.get("error").filter(|e| truthy(e)) {
        Some(e) => Err(e
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()),
        None => Ok(msg.get("result").cloned().unwrap_or(Value::Null)),
    };
    p(reply);
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

fn set_param(u: &mut Url, key: &str, value: &str) {
    let rest: Vec<(String, String)> = u
        .query_pairs()
        .filter(|(k, _)| k != key)
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    u.query_pairs_mut()
        .clear()
        .extend_pairs(rest)
        .append_pair(key, value);
}

pub fn redact(url: &str) -> String {
    match Url::parse(url) {
        Ok(mut u) if u.query_pairs().any(|(k, _)| k == "token") => {
            set_param(&mut u, "token", "…");
            u.to_string()
        }
        Ok(u) => u.to_string(),
        Err(_) => url.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{Fake, Reply};

    #[test]
    fn puts_the_token_in_the_url_and_redacts_it() {
        let c = SaturnClient::new("ws://127.0.0.1:7999", Some("s3cret"), false).unwrap();
        assert_eq!(c.url(), "ws://127.0.0.1:7999/?token=s3cret");
        assert_eq!(redact(c.url()), "ws://127.0.0.1:7999/?token=%E2%80%A6");
        let c = SaturnClient::new("ws://h:1/?a=b&token=old", Some("new"), false).unwrap();
        assert_eq!(c.url(), "ws://h:1/?a=b&token=new");
        assert_eq!(
            SaturnClient::new("ws://h:1", Some(""), false)
                .unwrap()
                .url(),
            "ws://h:1/"
        );
        assert!(SaturnClient::new("not a url", None, false).is_err());
    }

    #[tokio::test]
    async fn calls_methods_and_receives_events() {
        let fake = Fake::start("tok", |method, params| match method {
            "hello" => Reply::ok(json!({ "echo": params })).event("ping", json!(1)),
            _ => Reply::err(format!("unknown method {method}")),
        })
        .await;
        let c = SaturnClient::new(&fake.url(), Some("tok"), false).unwrap();
        assert_eq!(c.state(), ClientState::Closed);
        let err = c.call("hello", json!({})).await.unwrap_err();
        assert_eq!(err.to_string(), "not connected to saturnd");
        c.connect().await.unwrap();
        assert_eq!(c.state(), ClientState::Open);
        let (tx, mut rx) = mpsc::unbounded_channel();
        let off = c.on("ping", move |d| {
            let _ = tx.send(d.clone());
        });
        assert_eq!(
            c.call("hello", json!({ "x": 1 })).await.unwrap(),
            json!({ "echo": { "x": 1 } })
        );
        assert_eq!(rx.recv().await, Some(json!(1)));
        off();
        let err = c.call("nope", json!({})).await.unwrap_err();
        assert_eq!(err.to_string(), "unknown method nope");
        assert_eq!(fake.methods(), vec!["hello", "nope"]);

        let (stx, mut srx) = mpsc::unbounded_channel();
        let _ = c.on_state(move |s| {
            let _ = stx.send(s);
        });
        c.close();
        assert_eq!(srx.recv().await, Some(ClientState::Closed));
        assert!(c.call("hello", json!({})).await.is_err());
    }

    #[tokio::test]
    async fn answers_and_events_keep_their_order() {
        let fake = Fake::start("tok", |_, params| {
            Reply::ok(params.clone()).event("ping", params.clone())
        })
        .await;
        let c = SaturnClient::new(&fake.url(), Some("tok"), false).unwrap();
        let (tx, mut rx) = mpsc::unbounded_channel();
        let events = tx.clone();
        let _ = c.on("ping", move |d| {
            let _ = events.send(("event", d.clone()));
        });
        let early = tx.clone();
        c.call_then("a", json!(0), move |r| {
            assert_eq!(r.unwrap_err(), "not connected to saturnd");
            let _ = early.send(("refused", json!(0)));
        });
        assert_eq!(rx.recv().await, Some(("refused", json!(0))));
        c.connect().await.unwrap();
        for i in 0..50 {
            let answers = tx.clone();
            c.call_then("a", json!(i), move |r| {
                let _ = answers.send(("answer", r.unwrap()));
            });
        }
        for i in 0..50 {
            assert_eq!(rx.recv().await, Some(("answer", json!(i))));
            assert_eq!(rx.recv().await, Some(("event", json!(i))));
        }
    }

    #[tokio::test]
    async fn rejects_a_wrong_token_and_fails_pending_calls_on_close() {
        let fake = Fake::start("tok", |method, _| match method {
            "hang" => Reply::ok(json!(null)).drop_connection(),
            _ => Reply::ok(json!(null)),
        })
        .await;
        let bad = SaturnClient::new(&fake.url(), Some("nope"), false).unwrap();
        let err = bad.connect().await.unwrap_err();
        assert!(
            err.to_string()
                .starts_with("could not connect to ws://127.0.0.1:")
        );
        assert!(err.to_string().ends_with("/?token=%E2%80%A6"));

        let c = SaturnClient::new(&fake.url(), Some("tok"), false).unwrap();
        c.connect().await.unwrap();
        assert_eq!(
            c.call("hang", json!({})).await.unwrap_err().to_string(),
            "connection closed"
        );
    }

    #[tokio::test]
    async fn reconnects_when_asked_to() {
        let fake = Fake::start("tok", |method, _| match method {
            "drop" => Reply::ok(json!(null)).drop_connection(),
            _ => Reply::ok(json!("ok")),
        })
        .await;
        let c = SaturnClient::new(&fake.url(), Some("tok"), true).unwrap();
        c.connect().await.unwrap();
        assert!(c.call("drop", json!({})).await.is_err());
        let mut ok = false;
        for _ in 0..40 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            if c.state() == ClientState::Open {
                ok = c.call("again", json!({})).await.ok() == Some(json!("ok"));
                break;
            }
        }
        assert!(ok);
        c.close();
    }
}
