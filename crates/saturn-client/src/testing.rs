//! A small stand-in for saturnd's websocket server, for tests: it answers each method with what the test's function
//! returns and records every request.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::{Message, http};

pub struct Reply {
    result: Result<Value, String>,
    before: Vec<(String, Value)>,
    events: Vec<(String, Value)>,
    delay: Duration,
    drop: bool,
}

impl Reply {
    pub fn ok(v: Value) -> Self {
        Self {
            result: Ok(v),
            before: vec![],
            events: vec![],
            delay: Duration::ZERO,
            drop: false,
        }
    }

    pub fn err(m: impl Into<String>) -> Self {
        Self {
            result: Err(m.into()),
            ..Self::ok(Value::Null)
        }
    }

    /// Sends this event right after the answer.
    pub fn event(mut self, name: &str, data: Value) -> Self {
        self.events.push((name.into(), data));
        self
    }

    /// Simulate a live event racing a snapshot taken before its delivery.
    pub fn before(mut self, name: &str, data: Value) -> Self {
        self.before.push((name.into(), data));
        self
    }

    pub fn delay(mut self, ms: u64) -> Self {
        self.delay = Duration::from_millis(ms);
        self
    }

    /// Closes the connection instead of answering.
    pub fn drop_connection(mut self) -> Self {
        self.drop = true;
        self
    }
}

type Answer = Arc<dyn Fn(&str, &Value) -> Reply + Send + Sync>;

pub struct Fake {
    port: u16,
    log: Arc<Mutex<Vec<(String, Value)>>>,
}

enum Out {
    Text(String),
    Close,
}

impl Fake {
    // The handshake callback's error type is tungstenite's, not ours.
    #[allow(clippy::result_large_err)]
    pub async fn start(
        token: &str,
        answer: impl Fn(&str, &Value) -> Reply + Send + Sync + 'static,
    ) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let log: Arc<Mutex<Vec<(String, Value)>>> = Arc::default();
        let answer: Answer = Arc::new(answer);
        let token = token.to_string();
        let l = log.clone();
        tokio::spawn(async move {
            while let Ok((tcp, _)) = listener.accept().await {
                let token = token.clone();
                let check =
                    move |req: &Request, res: Response| -> Result<Response, ErrorResponse> {
                        let ok = req.uri().query().is_some_and(|q| {
                            url::form_urlencoded::parse(q.as_bytes())
                                .any(|(k, v)| k == "token" && v == token.as_str())
                        });
                        if ok {
                            Ok(res)
                        } else {
                            Err(http::Response::builder().status(401).body(None).unwrap())
                        }
                    };
                let Ok(ws) = tokio_tungstenite::accept_hdr_async(tcp, check).await else {
                    continue;
                };
                tokio::spawn(serve(ws, answer.clone(), l.clone()));
            }
        });
        Self { port, log }
    }

    pub fn url(&self) -> String {
        format!("ws://127.0.0.1:{}", self.port)
    }

    pub fn calls(&self) -> Vec<(String, Value)> {
        self.log.lock().unwrap().clone()
    }

    pub fn methods(&self) -> Vec<String> {
        self.calls().into_iter().map(|(m, _)| m).collect()
    }
}

async fn serve(
    ws: tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>,
    answer: Answer,
    log: Arc<Mutex<Vec<(String, Value)>>>,
) {
    let (mut sink, mut stream) = ws.split();
    let (tx, mut rx) = mpsc::unbounded_channel::<Out>();
    tokio::spawn(async move {
        while let Some(o) = rx.recv().await {
            match o {
                Out::Text(t) => {
                    if sink.send(Message::text(t)).await.is_err() {
                        break;
                    }
                }
                Out::Close => {
                    let _ = sink.close().await;
                    break;
                }
            }
        }
    });
    while let Some(Ok(msg)) = stream.next().await {
        let Message::Text(t) = msg else { continue };
        let Ok(req) = serde_json::from_str::<Value>(t.as_str()) else {
            continue;
        };
        let method = req["method"].as_str().unwrap_or("").to_string();
        let params = req.get("params").cloned().unwrap_or(Value::Null);
        log.lock().unwrap().push((method.clone(), params.clone()));
        let reply = answer(&method, &params);
        let id = req["id"].clone();
        let tx = tx.clone();
        tokio::spawn(async move {
            for (event, data) in reply.before {
                let _ = tx.send(Out::Text(
                    json!({ "event": event, "data": data }).to_string(),
                ));
            }
            tokio::time::sleep(reply.delay).await;
            if reply.drop {
                let _ = tx.send(Out::Close);
                return;
            }
            let body = match reply.result {
                Ok(v) => json!({ "id": id, "result": v }),
                Err(m) => json!({ "id": id, "error": { "message": m } }),
            };
            let _ = tx.send(Out::Text(body.to_string()));
            for (event, data) in reply.events {
                let _ = tx.send(Out::Text(
                    json!({ "event": event, "data": data }).to_string(),
                ));
            }
        });
    }
}
