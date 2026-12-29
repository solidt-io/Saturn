use super::*;
use std::sync::{Arc, Mutex};
use tokio::io::{BufReader, DuplexStream};
use tokio::sync::Notify;

#[derive(Default)]
struct Fixture {
    calls: Mutex<Vec<(String, Value)>>,
    release: Notify,
    cancelled: Notify,
    waiting: Notify,
    changed: Mutex<Option<mpsc::Sender<()>>>,
    update: Mutex<bool>,
}

impl Rpc for Fixture {
    fn watch(&self, signal: mpsc::Sender<()>) -> Box<dyn FnOnce() + Send> {
        *self.changed.lock().unwrap() = Some(signal);
        Box::new(|| {})
    }
    async fn call(&self, method: &str, params: Value) -> anyhow::Result<Value> {
        self.calls
            .lock()
            .unwrap()
            .push((method.into(), params.clone()));
        Ok(match method {
            "mcp.open" => {
                json!({"connectionId":"private","capabilities":{"tools":{"listChanged":true}},"instructions":"Only this role."})
            }
            "mcp.request" => {
                if params["params"]["name"] == "slow" {
                    self.waiting.notify_one();
                    self.release.notified().await;
                }
                json!({"result":{"echo":params["params"]}})
            }
            "mcp.changes" if std::mem::take(&mut *self.update.lock().unwrap()) => {
                json!({"notifications":["notifications/tools/list_changed"]})
            }
            "mcp.changes" | "mcp.close" => json!({}),
            "mcp.cancel" => {
                self.cancelled.notify_one();
                json!({})
            }
            _ => panic!("Unexpected daemon RPC {method}"),
        })
    }
}

struct Client {
    stub: Arc<Fixture>,
    writer: DuplexStream,
    reader: BufReader<DuplexStream>,
    server: tokio::task::JoinHandle<io::Result<()>>,
}

impl Client {
    fn new() -> Self {
        let stub = Arc::<Fixture>::default();
        let server_stub = stub.clone();
        let (writer, input) = tokio::io::duplex(8192);
        let (output, reader) = tokio::io::duplex(8192);
        let server = tokio::spawn(async move {
            serve_mcp(server_stub.as_ref(), "s", BufReader::new(input), output).await
        });
        Self {
            stub,
            writer,
            reader: BufReader::new(reader),
            server,
        }
    }
    async fn frame(&mut self, mut frame: Value) {
        frame["jsonrpc"] = json!("2.0");
        self.writer
            .write_all(format!("{frame}\n").as_bytes())
            .await
            .unwrap();
    }
    async fn read(&mut self) -> Value {
        let mut line = String::new();
        tokio::time::timeout(Duration::from_secs(2), self.reader.read_line(&mut line))
            .await
            .unwrap()
            .unwrap();
        let message: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(message["jsonrpc"], "2.0");
        message
    }
    async fn request(&mut self, id: i64, method: &str, params: Value) -> Value {
        self.frame(json!({"id":id,"method":method,"params":params}))
            .await;
        self.read().await
    }
    async fn finish(mut self) {
        self.writer.shutdown().await.unwrap();
        tokio::time::timeout(Duration::from_secs(2), self.server)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(
            self.stub.calls.lock().unwrap().last().unwrap().0,
            "mcp.close"
        );
    }
}

#[tokio::test]
async fn negotiates_lifecycle_and_advertises_only_daemon_metadata() {
    let mut c = Client::new();
    let init=c.request(1,"initialize",json!({"protocolVersion":"unknown","capabilities":{},"clientInfo":{"name":"client","version":"0"}})).await;
    assert_eq!(init["result"]["protocolVersion"], VERSIONS[0]);
    assert_eq!(init["result"]["instructions"], "Only this role.");
    assert_eq!(init["result"]["capabilities"]["tools"]["listChanged"], true);
    assert_eq!(
        c.request(2, "tools/list", json!({})).await["error"]["code"],
        -32002
    );
    c.frame(json!({"method":"notifications/initialized"})).await;
    assert_eq!(
        c.request(3, "tools/list", json!({})).await["result"]["echo"],
        json!({})
    );
    assert_eq!(
        c.request(4, "mcp.configure", json!({})).await["error"]["code"],
        -32601
    );
    assert_eq!(
        c.request(5, "initialize", json!({})).await["error"]["code"],
        -32600
    );
    *c.stub.update.lock().unwrap() = true;
    c.stub
        .changed
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .try_send(())
        .unwrap();
    let notification = c.read().await;
    assert_eq!(notification["method"], "notifications/tools/list_changed");
    assert!(notification.get("id").is_none());
    c.finish().await;
}

#[tokio::test]
async fn supports_legacy_clients_and_reports_invalid_frames() {
    let mut c = Client::new();
    c.writer.write_all(b"\n{bad\n").await.unwrap();
    assert_eq!(c.read().await["error"]["code"], -32700);
    let init = c
        .request(1, "initialize", json!({"protocolVersion":"2025-03-26"}))
        .await;
    assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
    assert_eq!(
        c.request(2, "tools/list", json!({})).await["result"]["echo"],
        json!({})
    );
    assert_eq!(
        c.request(3, "prompts/get", json!({"name":"p"})).await["result"]["echo"]["name"],
        "p"
    );
    assert_eq!(
        c.request(3, "tools/list", json!({})).await["error"]["code"],
        -32600
    );
    assert_eq!(
        c.request(4, "tools/list", json!([])).await["error"]["code"],
        -32602
    );
    c.finish().await;
}

#[tokio::test]
async fn cancellation_drops_the_reply_and_eof_never_waits_for_a_tool() {
    let mut c = Client::new();
    c.request(1, "tools/list", json!({})).await;
    c.frame(json!({"id":"hold","method":"tools/call","params":{"name":"slow"}}))
        .await;
    tokio::time::timeout(Duration::from_secs(2), c.stub.waiting.notified())
        .await
        .unwrap();
    assert_eq!(c.request(2, "ping", json!({})).await["id"], 2);
    c.frame(json!({"method":"notifications/cancelled","params":{"requestId":"hold"}}))
        .await;
    tokio::time::timeout(Duration::from_secs(2), c.stub.cancelled.notified())
        .await
        .unwrap();
    c.stub.release.notify_one();
    assert_eq!(c.request(3, "ping", json!({})).await["id"], 3);
    c.frame(json!({"id":4,"method":"tools/call","params":{"name":"slow"}}))
        .await;
    tokio::time::timeout(Duration::from_secs(2), c.stub.waiting.notified())
        .await
        .unwrap();
    c.finish().await;
}

#[tokio::test]
async fn bounds_frames_without_a_newline() {
    let mut c = Client::new();
    c.writer
        .write_all(&vec![b'a'; MAX_FRAME + 1])
        .await
        .unwrap();
    assert_eq!(c.read().await["error"]["code"], -32600);
    c.finish().await;
}
