use super::*;

#[tokio::test]
async fn authenticate_pair_and_report_only_scoped_usage() -> Result<()> {
    let d = Daemon::new("desk").await?;
    let bad = SaturnClient::new(&d.url, Some("bad-token"), false)?;
    assert!(timeout(LIMIT, bad.connect()).await?.is_err());
    bad.close();
    assert_eq!(d.call("hello", json!({})).await?["machine"], "desk");
    let pair = d.call("pair.link", json!({})).await?;
    assert_eq!(pair["url"], d.url);
    assert_eq!(pair["localOnly"], true);
    let parsed = url::Url::parse(string(&pair["link"]))?;
    assert_eq!(parsed.scheme(), "saturn");
    assert_eq!(parsed.host_str(), Some("pair"));
    let pairs = parsed.query_pairs().collect::<Vec<_>>();
    assert_eq!(pairs.len(), 2);
    assert!(pairs[0].0 == "url" && pairs[0].1 == d.url);
    assert!(pairs[1].0 == "token" && pairs[1].1 == d.token);
    assert!(string(&pair["svg"]).starts_with("<?xml"));
    let _id = d.shell().await?;
    let usage = d.call("usage.get", json!({"refresh":false})).await?;
    let pressure = &usage["machine"]["pressure"];
    for field in ["memory", "cpu", "io", "disk"] {
        assert!(pressure[field].is_boolean(), "{field}")
    }
    assert!(rows(&pressure["threads"]).len() <= 3);
    for thread in rows(&pressure["threads"]) {
        let mut keys = thread
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>();
        keys.sort();
        assert_eq!(keys, ["cpu", "rss", "sessionId"]);
    }
    d.stop().await
}

#[tokio::test]
async fn update_channel_lookup_is_local_persistent_and_argument_safe() -> Result<()> {
    let mut d = Daemon::new("updates").await?;
    d.home.git(&["tag", "nightly"]).await?;
    let head = d.home.git(&["rev-parse", "HEAD"]).await?;
    let status = d.call("update.status", json!({"check":true})).await?;
    assert_eq!(status["channel"], "nightly");
    assert_eq!(status["latest"]["commit"], head);
    assert!(status["error"].is_null() && status["current"].is_null());
    assert_eq!(status["available"], false);
    assert!(rows(&status["agents"]).is_empty());
    let pr = d.call("update.status", json!({"channel":"pr:7"})).await?;
    assert_eq!(pr["channel"], "pr:7");
    assert!(pr["latest"].is_null());
    assert!(string(&pr["error"]).contains("refs/pull/7/head"));
    d.denied(
        "update.status",
        json!({"channel":"--upload-pack=x"}),
        "Not a branch name",
    )
    .await?;
    d.restart().await?;
    let persisted = d.call("update.status", json!({})).await?;
    assert_eq!(persisted["channel"], "pr:7");
    let main = d.call("update.status", json!({"channel":"main"})).await?;
    assert_eq!(main["latest"]["commit"], head);
    d.stop().await
}

#[tokio::test]
async fn changes_are_read_only_and_editor_saves_are_conditional() -> Result<()> {
    let d = Daemon::new("editor").await?;
    let id = d.shell().await?;
    let path = "src/a.js";
    let extra = "src/new [1].js";
    fs::write(d.home.repo.join(path), "export const x = 2;\n")?;
    fs::write(d.home.repo.join(extra), "new\n")?;
    let changes = d.call("sessions.changes", json!({"id":id})).await?;
    assert_eq!(changes["total"], 2);
    let files = rows(&changes["files"]);
    assert_eq!(files[0]["path"], path);
    assert_eq!(files[0]["added"], 1);
    assert_eq!(files[0]["removed"], 1);
    assert_eq!(files[1]["path"], extra);
    assert_eq!(files[1]["newFile"], true);
    let diff = d
        .call("sessions.changes", json!({"id":id,"path":path}))
        .await?;
    assert!(string(&diff).contains("-export const x = 1;\n+export const x = 2;"));
    assert_eq!(
        d.call("sessions.changes", json!({"id":id,"path":extra}))
            .await?,
        "+new\n"
    );
    assert!(
        d.call("sessions.changes", json!({"id":id,"path":"src/*"}))
            .await
            .is_err()
    );
    d.home.git(&["diff", "--cached", "--exit-code"]).await?;
    let file = d.home.repo.join("editor.txt");
    fs::write(&file, "old")?;
    let mut target = json!({"sessionId":id,"path":"editor.txt"});
    target["revision"] = d.call("editor.read", target.clone()).await?["revision"].clone();
    fs::write(&file, "agent")?;
    for (query, path, text) in [
        ("AGENT", "editor.txt", "agent"),
        ("export const", path, "export const x = 2;"),
    ] {
        let items = d
            .call("editor.search", json!({"sessionId":id,"query":query}))
            .await?;
        assert!(rows(&items).contains(&json!({"path":path,"line":1,"text":text})));
    }
    target["text"] = json!("mine");
    d.denied("editor.save", target.clone(), "changed on disk")
        .await?;
    assert_eq!(fs::read_to_string(&file)?, "agent");
    let outside = d.home.path().join("config/config.toml");
    d.denied(
        "editor.read",
        json!({"sessionId":id,"path":outside}),
        "working directory",
    )
    .await?;
    let link = d.home.repo.join("link.txt");
    std::os::unix::fs::symlink(outside, &link)?;
    d.denied(
        "editor.read",
        json!({"sessionId":id,"path":"link.txt"}),
        "working directory",
    )
    .await?;
    d.stop().await
}

#[tokio::test]
async fn pty_streams_input_and_quotes_agent_prompt() -> Result<()> {
    let d = Daemon::new("pty").await?;
    let id = d.shell().await?;
    assert_eq!(d.session(&id).await?["cwd"], json!(d.home.repo));
    let mut events = d.events("pty.data");
    d.call("pty.attach", json!({"id":id,"cols":80,"rows":24}))
        .await?;
    d.call("pty.input", json!({"id":id,"data":"echo sum=$((40+2))\n"}))
        .await?;
    let mut output = String::new();
    events
        .next(|e| {
            if e["id"] == id {
                output.push_str(string(&e["data"]))
            };
            output.contains("sum=42")
        })
        .await?;
    d.call("sessions.kill", json!({"id":id})).await?;
    let prompt = r#"fix "it"; now"#;
    let agent = d
        .call(
            "compose.start",
            json!({"projectId":d.project,"agent":"echo","model":"","prompt":prompt}),
        )
        .await?;
    assert_eq!(agent["kind"], "agent");
    assert!(string(&agent["title"]).contains("fix"));
    d.scroll(&agent["id"], &format!("agent: {prompt}")).await?;
    d.stop().await
}

#[tokio::test]
async fn failed_checks_stream_diagnostics_and_are_retrievable() -> Result<()> {
    let d = Daemon::new("diagnostics").await?;
    let id = d.shell().await?;
    let mut events = d.events("test.changed");
    let started = d
        .call("tests.run", json!({"sessionId":id,"name":"unit"}))
        .await?;
    assert_eq!(started["status"], "running");
    let done = events
        .next(|r| r["sessionId"] == id && r["status"] != "running")
        .await?;
    assert_eq!(done["id"], started["id"]);
    assert_eq!(done["status"], "failed");
    assert_eq!(done["passed"], 2);
    assert_eq!(done["failed"], 1);
    assert_eq!(done["failures"][0]["file"], "src/a.js");
    assert_eq!(done["failures"][0]["line"], 1);
    let list = d.call("tests.list", json!({"sessionId":id})).await?;
    assert_eq!(list[0]["id"], started["id"]);
    d.stop().await
}

#[tokio::test]
async fn malformed_and_oversize_audio_rejected_before_inference() -> Result<()> {
    let d = Daemon::new("microphone").await?;
    d.denied("voice.transcribe", json!({"data":"AAAA"}), "Invalid 16 kHz")
        .await?;
    d.denied(
        "voice.transcribe",
        json!({"data":"A".repeat(2_560_004)}),
        "one minute",
    )
    .await?;
    d.stop().await
}

impl Daemon {
    pub(super) async fn scroll(&self, id: &Value, contains: &str) -> Result<String> {
        let attached = self
            .wait("pty.attach", json!({"id":id,"cols":80,"rows":24}), |v| {
                v["scrollback"]
                    .as_str()
                    .is_some_and(|s| s.contains(contains))
            })
            .await?;
        Ok(string(&attached["scrollback"]).to_owned())
    }
    pub(super) async fn session(&self, id: &Value) -> Result<Value> {
        let sessions = self.call("sessions.list", json!({})).await?;
        rows(&sessions)
            .iter()
            .find(|s| s["id"] == *id)
            .cloned()
            .context("missing live session")
    }
}
