use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc, oneshot};
use tokio_tungstenite::{
    Connector, MaybeTlsStream, WebSocketStream,
    tungstenite::{Message, client::IntoClientRequest},
};
use url::Url;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ClientState {
    Connecting,
    Open,
    #[default]
    Closed,
}

type Handler = Arc<dyn Fn(u64, &Value) + Send + Sync>;
type StateHandler = Arc<dyn Fn(u64, ClientState) + Send + Sync>;
pub(crate) type Pending = Box<dyn FnOnce(Result<Value, Delivery>) + Send>;

const MAX_PENDING: usize = 4096;
const MAX_REQUEST: usize = 16 * 1024 * 1024;
const MAX_QUEUED_BYTES: usize = 2 * MAX_REQUEST;

pub(crate) type Socket = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

/// A standalone build has no daemon HTTP stack to select a rustls provider.
/// Select it per connection, leaving the host's default provider untouched.
pub(crate) async fn dial(request: impl IntoClientRequest + Unpin) -> anyhow::Result<Socket> {
    let request = request.into_client_request()?;
    let tls = if request.uri().scheme_str() == Some("wss") {
        // Keep the mobile build on the available cross-platform provider
        // until its host can package aws-lc on every supported architecture.
        #[allow(deprecated, reason = "rustls 0.23.49 warns that ring lacks post-quantum suites")]
        let provider = rustls::crypto::ring::default_provider();
        let roots =
            rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let config = rustls::ClientConfig::builder_with_provider(Arc::new(provider))
            .with_safe_default_protocol_versions()?
            .with_root_certificates(roots)
            .with_no_client_auth();
        Some(Connector::Rustls(Arc::new(config)))
    } else {
        None
    };
    let (ws, _) =
        tokio_tungstenite::connect_async_tls_with_config(request, None, false, tls).await?;
    Ok(ws)
}

#[derive(Debug)]
pub(crate) enum Delivery {
    Offline,
    Disconnected,
    Rejected(String),
    Busy,
    TooLarge,
}

impl Delivery {
    fn message(self) -> String {
        match self {
            Self::Offline => "not connected to saturnd".into(),
            Self::Disconnected => "connection closed".into(),
            Self::Rejected(message) => message,
            Self::Busy => "Saturn request queue is full".into(),
            Self::TooLarge => "Saturn request exceeds 16 MiB".into(),
        }
    }
}

#[derive(Default)]
struct Shared {
    conn: Option<mpsc::Sender<(Message, OwnedSemaphorePermit)>>,
    stop: Option<oneshot::Sender<()>>,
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
    budget: Arc<Semaphore>,
    shared: Mutex<Shared>,
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn announce(&self, generation: u64, state: ClientState) {
        let handlers: Vec<StateHandler> = {
            let g = self.lock();
            if g.generation != generation || g.state != state {
                return;
            }
            g.state_handlers.iter().map(|(_, h)| h.clone()).collect()
        };
        for handler in handlers {
            handler(generation, state);
        }
    }
}

/// A WebSocket connection. Requests have unique IDs across reconnects and
/// pending operations fail on disconnect. The client never replays requests.
#[derive(Clone)]
pub struct SaturnClient {
    inner: Arc<Inner>,
}

pub(crate) struct Waiting {
    inner: Weak<Inner>,
    id: u64,
}

impl Drop for Waiting {
    fn drop(&mut self) {
        if let Some(inner) = self.inner.upgrade() {
            inner.lock().pending.remove(&self.id);
        }
    }
}

impl SaturnClient {
    pub fn new(url: &str, token: Option<&str>, reconnect: bool) -> anyhow::Result<Self> {
        let mut u = Url::parse(url)?;
        anyhow::ensure!(
            matches!(u.scheme(), "ws" | "wss")
                && u.username().is_empty()
                && u.password().is_none()
                && u.fragment().is_none(),
            "expected a WebSocket URL without credentials or fragment"
        );
        if let Some(t) = token.filter(|t| !t.is_empty()) {
            set_param(&mut u, "token", t);
        }
        Ok(Self {
            inner: Arc::new(Inner {
                url: u.to_string(),
                reconnect,
                seq: AtomicU64::new(0),
                next_handler: AtomicU64::new(0),
                budget: Arc::new(Semaphore::new(MAX_QUEUED_BYTES)),
                shared: Mutex::default(),
            }),
        })
    }

    /// The full URL carries a credential. Use [redact] before logging.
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
        connect(&self.inner, None).await
    }

    /// Stop retries and release the connection, including an in-flight
    /// handshake. Closing the socket doesn't stop the sessions it displayed.
    pub fn close(&self) {
        let mut g = self.inner.lock();
        g.closed_by_user = true;
        if let Some(retry) = g.retry.take() {
            retry.abort();
        }
        g.conn.take();
        if let Some(stop) = g.stop.take() {
            let _ = stop.send(());
        }
    }

    pub async fn call(&self, method: &str, params: Value) -> anyhow::Result<Value> {
        let (tx, rx) = oneshot::channel();
        let id = self
            .queue(
                None,
                method,
                params,
                Box::new(move |r| {
                    let _ = tx.send(r);
                }),
            )
            .map_err(|(error, _)| anyhow::anyhow!(error.message()))?;
        let _waiting = self.waiting(id);
        rx.await
            .unwrap_or(Err(Delivery::Disconnected))
            .map_err(|error| anyhow::anyhow!(error.message()))
    }

    /// Invoke the callback before reading any subsequent frame.
    pub fn call_then(
        &self,
        method: &str,
        params: Value,
        f: impl FnOnce(Result<Value, String>) + Send + 'static,
    ) {
        let callback =
            Box::new(move |reply: Result<Value, Delivery>| f(reply.map_err(Delivery::message)));
        if let Err((error, callback)) = self.queue(None, method, params, callback) {
            callback(Err(error));
        }
    }

    pub(crate) fn waiting(&self, id: u64) -> Waiting {
        Waiting {
            inner: Arc::downgrade(&self.inner),
            id,
        }
    }

    /// Check the socket epoch and publish the request in a single critical
    /// section. Never invoke a callback while holding the transport lock.
    pub(crate) fn queue(
        &self,
        expected: Option<u64>,
        method: &str,
        params: Value,
        callback: Pending,
    ) -> Result<u64, (Delivery, Pending)> {
        let id = self.inner.seq.fetch_add(1, Ordering::Relaxed) + 1;
        let request = json!({ "id": id, "method": method, "params": params }).to_string();
        if request.len() > MAX_REQUEST {
            return Err((Delivery::TooLarge, callback));
        }
        let mut g = self.inner.lock();
        let Some(conn) = g
            .conn
            .as_ref()
            .filter(|_| expected.is_none_or(|epoch| epoch == g.generation))
        else {
            return Err((Delivery::Offline, callback));
        };
        if g.pending.len() >= MAX_PENDING {
            return Err((Delivery::Busy, callback));
        }
        let Ok(budget) = self
            .inner
            .budget
            .clone()
            .try_acquire_many_owned(request.len() as u32)
        else {
            return Err((Delivery::Busy, callback));
        };
        if let Err(error) = conn.try_send((Message::text(request), budget)) {
            return Err((
                match error {
                    mpsc::error::TrySendError::Full(_) => Delivery::Busy,
                    mpsc::error::TrySendError::Closed(_) => Delivery::Offline,
                },
                callback,
            ));
        }
        g.pending.insert(id, callback);
        Ok(id)
    }

    pub async fn call_as<T: DeserializeOwned>(
        &self,
        method: &str,
        params: Value,
    ) -> anyhow::Result<T> {
        let v = self.call(method, params).await?;
        serde_json::from_value(v).map_err(|e| anyhow::anyhow!("unexpected answer to {method}: {e}"))
    }

    /// Calls f with the data of every event. The returned closure unsubscribes.
    pub fn on(
        &self,
        event: &str,
        f: impl Fn(&Value) + Send + Sync + 'static,
    ) -> impl FnOnce() + Send + 'static {
        self.listen(event, move |_, data| f(data))
    }

    pub(crate) fn listen(
        &self,
        event: &str,
        f: impl Fn(u64, &Value) + Send + Sync + 'static,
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
        self.listen_state(move |_, state| f(state))
    }

    pub(crate) fn listen_state(
        &self,
        f: impl Fn(u64, ClientState) + Send + Sync + 'static,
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

// Drops on timeout, cancellation, failure, EOF or when the socket task exits.
struct ConnectionGuard {
    owner: Weak<Inner>,
    generation: u64,
}

impl Drop for ConnectionGuard {
    fn drop(&mut self) {
        if let Some(inner) = self.owner.upgrade() {
            closed(&inner, self.generation);
        }
    }
}

async fn connect(inner: &Arc<Inner>, retry: Option<u64>) -> anyhow::Result<()> {
    let (stop_tx, mut stop) = oneshot::channel();
    let (generation, abandoned) = {
        let mut g = inner.lock();
        if let Some(expected) = retry
            && (g.closed_by_user || expected != g.generation || g.state != ClientState::Closed)
        {
            return Ok(());
        }
        if !g.closed_by_user && g.state == ClientState::Open {
            return Ok(());
        }
        anyhow::ensure!(
            g.closed_by_user || g.state != ClientState::Connecting,
            "already connecting to saturnd"
        );
        if let Some(old) = g.retry.take()
            && retry.is_none()
        {
            old.abort();
        }
        g.closed_by_user = false;
        g.state = ClientState::Connecting;
        g.generation += 1;
        g.stop = Some(stop_tx);
        (g.generation, std::mem::take(&mut g.pending))
    };
    let guard = ConnectionGuard {
        owner: Arc::downgrade(inner),
        generation,
    };
    for pending in abandoned.into_values() {
        pending(Err(Delivery::Disconnected));
    }
    inner.announce(generation, ClientState::Connecting);
    let handshake = tokio::time::timeout(Duration::from_secs(12), dial(inner.url.as_str()));
    let ws = tokio::select! {
        result = handshake => match result {
            Ok(Ok(socket))=>socket,
            _=>anyhow::bail!("could not connect to {}",redact(&inner.url)),
        },
        _=&mut stop=>anyhow::bail!("connection closed"),
    };
    let (mut sink, mut stream) = ws.split();
    let (tx, mut rx) = mpsc::channel(512);
    {
        let mut g = inner.lock();
        anyhow::ensure!(
            g.generation == generation && !g.closed_by_user,
            "connection closed"
        );
        g.conn = Some(tx);
        g.state = ClientState::Open;
    }
    inner.announce(generation, ClientState::Open);
    tokio::spawn(async move {
        let reader = async {
            while let Some(Ok(msg)) = stream.next().await {
                let Some(inner) = guard.owner.upgrade() else {
                    return;
                };
                match msg {
                    Message::Text(t) => receive(&inner, generation, t.as_str()),
                    Message::Binary(b) => receive(&inner, generation, &String::from_utf8_lossy(&b)),
                    Message::Close(_) => break,
                    _ => continue,
                }
            }
        };
        let writer = async {
            while let Some((message, _budget)) = rx.recv().await {
                if sink.send(message).await.is_err() {
                    break;
                }
            }
        };
        tokio::select! {
            biased;
            _ = stop => (),
            _ = writer => (),
            _ = reader => (),
        }
        drop(guard);
        let _ = tokio::time::timeout(Duration::from_millis(200), sink.close()).await;
    });
    Ok(())
}

fn closed(inner: &Arc<Inner>, generation: u64) {
    let pending = {
        let mut g = inner.lock();
        if g.generation != generation {
            return;
        }
        g.state = ClientState::Closed;
        g.conn = None;
        g.stop = None;
        std::mem::take(&mut g.pending)
    };
    for p in pending.into_values() {
        p(Err(Delivery::Disconnected));
    }
    inner.announce(generation, ClientState::Closed);
    let mut g = inner.lock();
    if inner.reconnect
        && !g.closed_by_user
        && g.generation == generation
        && let Ok(runtime) = tokio::runtime::Handle::try_current()
    {
        let weak = Arc::downgrade(inner);
        g.retry = Some(runtime.spawn(async move {
            tokio::time::sleep(Duration::from_secs(1)).await;
            if let Some(inner) = weak.upgrade() {
                let _ = connect(&inner, Some(generation)).await;
            }
        }));
    }
}

fn receive(inner: &Inner, generation: u64, raw: &str) {
    let Ok(msg) = serde_json::from_str::<Value>(raw) else {
        return;
    };
    let mut g = inner.lock();
    if g.generation != generation || g.closed_by_user {
        return;
    }
    if let Some(event) = msg.get("event") {
        let data = msg.get("data").unwrap_or(&Value::Null);
        let handlers: Vec<_> = event
            .as_str()
            .and_then(|e| g.handlers.get(e))
            .map(|l| l.iter().map(|(_, h)| h.clone()).collect())
            .unwrap_or_default();
        drop(g);
        for h in handlers {
            h(generation, data);
        }
        return;
    }
    let Some(id) = msg.get("id").and_then(Value::as_u64) else {
        return;
    };
    let Some(p) = g.pending.remove(&id) else {
        return;
    };
    drop(g);
    let reply = match msg.get("error").filter(|e| truthy(e)) {
        Some(e) => Err(Delivery::Rejected(
            e.get("message")
                .and_then(Value::as_str)
                .unwrap_or("RPC rejected")
                .to_string(),
        )),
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
        Ok(u)
            if !u.username().is_empty()
                || u.password().is_some()
                || u.fragment().is_some()
                || !matches!(u.scheme(), "ws" | "wss") =>
        {
            "<invalid websocket URL>".into()
        }
        Ok(mut u) if u.query_pairs().any(|(k, _)| k == "token") => {
            set_param(&mut u, "token", "…");
            u.to_string()
        }
        Ok(u) => u.to_string(),
        Err(_) => "<invalid websocket URL>".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Fake, Reply};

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
    async fn cancellation_releases_pending_calls_and_close_invalidates_the_socket() {
        let fake = Fake::start("tok", |method, _| match method {
            "hang" => Reply::ok(json!(1)).delay(500),
            _ => Reply::ok(json!(2)),
        })
        .await;
        let c = SaturnClient::new(&fake.url(), Some("tok"), false).unwrap();
        c.connect().await.unwrap();
        let first = c.inner.lock().generation;
        assert!(
            tokio::time::timeout(Duration::from_millis(10), c.call("hang", json!({})))
                .await
                .is_err()
        );
        assert!(c.inner.lock().pending.is_empty());
        let (finished, reply) = oneshot::channel();
        c.call_then("hang", json!({}), move |result| {
            let _ = finished.send(result);
        });
        c.close();
        c.connect().await.unwrap();
        assert_eq!(reply.await.unwrap(), Err("connection closed".into()));
        assert!(matches!(
            c.queue(Some(first), "hang", json!({}), Box::new(|_| {})),
            Err((Delivery::Offline, _))
        ));
        let budget = c
            .inner
            .budget
            .clone()
            .acquire_many_owned(MAX_QUEUED_BYTES as u32)
            .await
            .unwrap();
        assert!(matches!(
            c.queue(None, "hang", json!({}), Box::new(|_| {})),
            Err((Delivery::Busy, _))
        ));
        drop(budget);
        assert_eq!(c.call("fresh", json!({})).await.unwrap(), json!(2));
        c.close();
    }

    #[tokio::test]
    async fn a_plain_server_cannot_open_a_secure_socket_or_expose_its_token() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("wss://{}", listener.local_addr().unwrap());
        let client = SaturnClient::new(&url, Some("private"), false).unwrap();
        let server = tokio::spawn(async move {
            let (socket, _) = listener.accept().await.unwrap();
            let mut first = [0; 1];
            socket.readable().await.unwrap();
            assert_eq!(socket.try_read(&mut first).unwrap(), 1);
            assert_eq!(first, [0x16]);
        });
        let error = client.connect().await.unwrap_err();
        assert!(!error.to_string().contains("private"));
        server.await.unwrap();
    }

    #[tokio::test]
    async fn close_aborts_a_half_open_handshake() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let c = SaturnClient::new(&url, Some("tok"), true).unwrap();
        let client = c.clone();
        let handshake = tokio::spawn(async move { client.connect().await });
        let _socket = listener.accept().await.unwrap();
        assert_eq!(c.state(), ClientState::Connecting);
        c.close();
        assert!(
            tokio::time::timeout(Duration::from_secs(1), handshake)
                .await
                .unwrap()
                .unwrap()
                .is_err()
        );
        assert_eq!(c.state(), ClientState::Closed);
        assert!(c.inner.lock().retry.is_none());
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
