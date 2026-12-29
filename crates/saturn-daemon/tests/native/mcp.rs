use super::*;
use tokio::io::{AsyncWriteExt, DuplexStream, Lines};

/// Run the actual public CLI adapter against a dedicated authenticated
/// connection. This also covers MCP versions used by older Saturn agents.
pub(super) struct Mcp {
    bridge: tokio::task::JoinHandle<Result<()>>,
    reader: Lines<BufReader<DuplexStream>>,
    writer: DuplexStream,
    sequence: u64,
}

impl Drop for Mcp {
    fn drop(&mut self) {
        self.bridge.abort();
    }
}

impl Mcp {
    pub(super) async fn open(d: &Daemon, id: &Value, protocol: &str) -> Result<Self> {
        let adapter = SaturnClient::new(&d.url, Some(&d.token), false)?;
        timeout(LIMIT, adapter.connect()).await??;
        let (writer, input) = tokio::io::duplex(8192);
        let (output, reader) = tokio::io::duplex(8192);
        let reader = BufReader::new(reader).lines();
        let session = string(id).to_owned();
        let bridge = tokio::spawn(async move {
            saturn_cli::mcp::serve_mcp(&adapter, &session, BufReader::new(input), output).await?;
            adapter.close();
            Ok(())
        });
        let mut mcp = Self {
            reader,
            writer,
            bridge,
            sequence: 0,
        };
        let init = mcp
            .rpc("initialize", json!({"protocolVersion":protocol}))
            .await?;
        assert_eq!(init["protocolVersion"], protocol);
        Ok(mcp)
    }

    pub(super) async fn close(mut self) -> Result<()> {
        self.writer.shutdown().await?;
        timeout(LIMIT, &mut self.bridge).await???;
        Ok(())
    }

    pub(super) async fn rpc(&mut self, method: &str, params: Value) -> Result<Value> {
        self.sequence += 1;
        let request = json!({"jsonrpc":"2.0","id":self.sequence,"method":method,"params":params});
        timeout(LIMIT, async {
            self.writer
                .write_all(format!("{request}\n").as_bytes())
                .await?;
            loop {
                let Some(line) = self.reader.next_line().await? else {
                    bail!("MCP stream closed")
                };
                let response: Value = serde_json::from_str(&line)?;
                if response.get("id").is_none() {
                    continue;
                }
                assert_eq!(response["id"], self.sequence);
                assert_eq!(response["jsonrpc"], "2.0");
                ensure!(
                    response["error"].is_null(),
                    "MCP {method}: {}",
                    response["error"]["message"]
                );
                return Ok(response["result"].clone());
            }
        })
        .await
        .with_context(|| format!("timeout waiting for MCP {method}"))?
    }

    pub(super) async fn tools(&mut self, required: &[&str]) -> Result<Value> {
        let result = self.rpc("tools/list", json!({})).await?;
        let tools = &result["tools"];
        for tool in required {
            assert!(
                rows(tools).iter().any(|t| t["name"] == *tool),
                "missing MCP tool {tool}"
            );
        }
        Ok(tools.clone())
    }

    pub(super) async fn tool(&mut self, name: &str, args: Value) -> Result<Value> {
        self.rpc("tools/call", json!({"name":name,"arguments":args}))
            .await
    }

    pub(super) async fn call(&mut self, name: &str, args: Value) -> Result<String> {
        let result = self.tool(name, args).await?;
        let text = string(&result["content"][0]["text"]);
        ensure!(result["isError"] != true, "MCP tool {name}: {text}");
        Ok(text.to_owned())
    }

    pub(super) async fn value(&mut self, name: &str, args: Value) -> Result<Value> {
        Ok(serde_json::from_str(&self.call(name, args).await?)?)
    }

    pub(super) async fn denied(&mut self, name: &str, args: Value) -> Result<String> {
        let result = self.tool(name, args).await?;
        assert_eq!(result["isError"], true, "{name} should reject this request");
        Ok(string(&result["content"][0]["text"]).to_owned())
    }
}

#[tokio::test]
async fn delegated_chat_can_be_stopped_resumed_and_archived_but_not_nested_indefinitely()
-> Result<()> {
    let d = Daemon::new("delegate").await?;
    let parent = d.chat("lead").await?;
    d.answer(&parent, "echo: lead").await?;
    let mut m = Mcp::open(&d, &parent, "2025-03-26").await?;
    let tools = m
        .tools(&["delegate", "wait", "status", "send", "stop"])
        .await?;
    assert!(rows(&tools[0]["inputSchema"]["properties"]["agent"]["enum"]).contains(&json!("fake")));
    assert_eq!(m.call("status", json!({})).await?, "No tasks yet.");
    let started = m
        .call(
            "delegate",
            json!({"agent":"fake","prompt":"do the thing","title":"Thing"}),
        )
        .await?;
    let id = started
        .strip_prefix("Started task ")
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap();
    let task = json!({"task":id,"timeout_seconds":10});
    assert!(
        m.call("wait", task.clone())
            .await?
            .contains("\"Thing\"): done\n\necho: do the thing")
    );
    let child = d.session(&json!(id)).await?;
    assert_eq!(child["parentId"], parent);
    assert_eq!(child["agent"], "fake");
    assert_eq!(child["view"], "chat");
    assert_eq!(child["cwd"], json!(d.home.repo));
    m.call("send", json!({"task":id,"message":"again"})).await?;
    assert!(m.call("wait", task.clone()).await?.contains("echo: again"));
    let tasks = d.call("tasks.list", json!({"parent":parent})).await?;
    assert_eq!(rows(&tasks).len(), 1);
    assert_eq!(tasks[0]["status"], "done");
    let grand = d
        .call(
            "tasks.start",
            json!({"parent":id,"agent":"fake","prompt":"deeper"}),
        )
        .await?;
    d.denied(
        "tasks.start",
        json!({"parent":grand["id"],"agent":"fake","prompt":"too deep"}),
        "two levels",
    )
    .await?;
    m.denied("delegate", json!({"agent":"echo","prompt":"x"}))
        .await?;
    assert!(
        m.call("stop", json!({"task":id}))
            .await?
            .contains("stopped")
    );
    m.call("send", json!({"task":id,"message":"back"})).await?;
    assert!(m.call("wait", task).await?.contains("echo: back"));
    d.call("sessions.archive", json!({"id":parent,"archived":true}))
        .await?;
    assert!(
        m.call("status", json!({"task":id}))
            .await?
            .contains("stopped")
    );
    assert_eq!(
        d.call("tasks.get", json!({"id":grand["id"]})).await?["status"],
        "stopped"
    );
    m.close().await?;
    d.stop().await
}
