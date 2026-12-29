use super::*;

pub(super) fn texts(reply: &Value) -> Vec<String> {
    rows(&reply["items"])
        .iter()
        .map(|item| {
            item["text"].as_str().map(str::to_owned).unwrap_or_else(|| {
                format!(
                    "{}:{}",
                    string(&item["kind"]),
                    item["status"].as_str().unwrap_or_default()
                )
            })
        })
        .collect()
}

impl Daemon {
    pub(super) async fn send(&self, id: &Value, prompt: &str) -> Result<()> {
        self.call("chat.send", json!({"id":id,"text":prompt}))
            .await?;
        Ok(())
    }
    pub(super) async fn approve(&self, id: &Value, decision: &str) -> Result<()> {
        let approval = self.approval(id).await?;
        self.call(
            "chat.approve",
            json!({"id":id,"approval":approval["id"],"decision":decision}),
        )
        .await?;
        Ok(())
    }
    pub(super) async fn state(&self, id: &Value) -> Result<Value> {
        self.call("chat.get", json!({"id":id})).await
    }
    pub(super) async fn terminal(&self, id: &Value) -> Result<()> {
        let reference = self.session(id).await?["ref"].clone();
        uuid::Uuid::parse_str(string(&reference))?;
        let terminal = self
            .call("sessions.view", json!({"id":id,"view":"terminal"}))
            .await?;
        assert!(args(&terminal).contains(&format!("--resume {}", string(&reference))));
        self.scroll(
            id,
            &format!("fake cli on {} resumed=true", string(&reference)),
        )
        .await?;
        self.denied("chat.send", json!({"id":id,"text":"not sent"}), "terminal")
            .await?;
        self.call("sessions.view", json!({"id":id,"view":"chat"}))
            .await?;
        Ok(())
    }
}

fn args(session: &Value) -> String {
    rows(&session["command"])
        .iter()
        .map(string)
        .collect::<Vec<_>>()
        .join(" ")
}

#[tokio::test]
async fn stream_approve_and_round_trip_between_chat_and_terminal() -> Result<()> {
    let d = Daemon::new("tools").await?;
    let mut deltas = d.events("chat.delta");
    let session=d.call("compose.start",json!({"projectId":d.project,"agent":"fake","model":"m","prompt":"hello","view":"chat","access":"ask"})).await?;
    assert_eq!(session["status"], "running");
    let id = session["id"].clone();
    let state = d.answer(&id, "echo: hello").await?;
    assert_eq!(texts(&state), ["hello", "echo: hello"]);
    let mut streamed = String::new();
    deltas
        .next(|e| {
            if e["sessionId"] == id {
                streamed.push_str(string(&e["text"]))
            }
            streamed.len() >= "echo: hello".len()
        })
        .await?;
    assert_eq!(streamed, "echo: hello");
    let session = d.session(&id).await?;
    for (field, expected) in [
        ("view", "chat"),
        ("driver", "claude"),
        ("status", "idle"),
        ("model", "m"),
        ("modelLabel", "Opus 5.5 · medium effort"),
    ] {
        assert_eq!(session[field], expected, "{field}");
    }
    let mut events = d.events("chat.status");
    d.send(&id, "use a tool").await?;
    let event = events
        .next(|e| e["sessionId"] == id && e["approvals"][0]["id"].is_string())
        .await?;
    let status = d.call("chat.statuses", json!({})).await?;
    let pending = rows(&status).iter().find(|s| s["sessionId"] == id).unwrap();
    assert_eq!(pending["busy"], true);
    assert_eq!(pending["approvals"][0]["id"], event["approvals"][0]["id"]);
    d.approve(&id, "allow").await?;
    d.answer(&id, "ran it").await?;
    assert!(
        rows(&d.call("chat.statuses", json!({})).await?)
            .iter()
            .all(|s| s["sessionId"] != id)
    );
    d.terminal(&id).await?;
    assert_eq!(
        texts(&d.answer(&id, "ran it").await?),
        ["hello", "echo: hello", "use a tool", "ran it"]
    );
    d.stop().await
}

#[tokio::test]
async fn user_answers_marked_secret_are_hidden_in_tool_and_assistant_output() -> Result<()> {
    let d = Daemon::new("questions").await?;
    let id = d.chat("ask me a question").await?;
    let a = d.approval(&id).await?;
    assert_eq!(a["title"], "Which color?");
    assert_eq!(
        a["questions"],
        json!([
            {"id":"0","header":"Color","question":"Which color?","options":[{"label":"Red","description":"warm"},{"label":"Blue","description":"cold"}],"multi":false,"other":true,"secret":false},
            {"id":"1","header":"Token","question":"Your GitHub token?","options":[],"multi":false,"other":true,"secret":true}
        ])
    );
    let dummy = "dummy-secret-answer";
    d.call(
        "chat.answer",
        json!({"id":id,"approval":a["id"],"answers":{"0":["Blue"],"1":[dummy]},"secret":["1"]}),
    )
    .await?;
    let state = d.answer(&id, "answered").await?;
    assert!(rows(&state["approvals"]).is_empty());
    assert!(!state.to_string().contains(dummy));
    let expected = r#""Your GitHub token?"="••••••""#;
    let last = texts(&state).pop().unwrap();
    assert!(last.contains(expected) && last.contains(r#""Which color?"="Blue""#));
    let tool = rows(&state["items"])
        .iter()
        .find(|v| v["kind"] == "tool")
        .unwrap();
    assert_eq!(tool["name"], "AskUserQuestion");
    assert!(string(&tool["output"]).contains(expected));
    d.send(&id, "another question").await?;
    d.approve(&id, "deny").await?;
    d.answer(&id, "skipped").await?;
    d.stop().await
}

#[tokio::test]
async fn acp_authenticated_model_selection_permission_and_session_replay() -> Result<()> {
    let d = Daemon::new("acp").await?;
    let id = d
        .start(json!({"agent":"acpfake","model":"m2","prompt":"hello"}))
        .await?;
    let state = d.answer(&id, "echo: hello (m2)").await?;
    assert_eq!(texts(&state), ["hello", "echo: hello (m2)"]);
    assert_eq!(d.session(&id).await?["driver"], "acp");
    d.send(&id, "use a tool").await?;
    assert_eq!(d.approval(&id).await?["title"], "Shell: touch x");
    d.approve(&id, "always").await?;
    d.answer(&id, "ran it (always)").await?;
    d.send(&id, "which mcp").await?;
    let all = [
        "hello",
        "echo: hello (m2)",
        "use a tool",
        "tool:done",
        "ran it (always)",
        "which mcp",
        "mcp: saturn",
    ];
    assert_eq!(texts(&d.answer(&id, "mcp: saturn").await?), all);
    d.terminal(&id).await?;
    assert_eq!(texts(&d.answer(&id, "mcp: saturn").await?), all);
    d.send(&id, "again").await?;
    d.answer(&id, "echo: again (m2)").await?;
    d.stop().await
}

#[tokio::test]
async fn provider_switch_passes_context_once_and_keeps_each_native_reference() -> Result<()> {
    let d = Daemon::new("switch").await?;
    let id = d.start(json!({"prompt":"hello","effort":"high"})).await?;
    let before = texts(&d.answer(&id, "echo: hello").await?);
    let first = d.session(&id).await?["ref"].clone();
    uuid::Uuid::parse_str(string(&first))?;
    let switched = d
        .call("chat.switch", json!({"id":id,"agent":"acpfake"}))
        .await?;
    assert_eq!(switched["agent"], "acpfake");
    assert_eq!(switched["driver"], "acp");
    for key in ["ref", "model", "effort"] {
        assert!(switched[key].is_null(), "{key}")
    }
    assert_eq!(switched["refs"]["fake"], first);
    let between = d.state(&id).await?;
    assert_eq!(texts(&between), before);
    assert_eq!(between["busy"], false);
    d.send(&id, "what next?").await?;
    let after = texts(&d.answer(&id, "what next? (m1)").await?);
    assert_eq!(&after[..before.len()], before);
    assert_eq!(after[before.len()], "what next?");
    assert!(after.last().unwrap().contains("echo: hello"));
    let second = d.session(&id).await?["ref"].clone();
    uuid::Uuid::parse_str(string(&second))?;
    assert_ne!(first, second);
    let back = d
        .call("chat.switch", json!({"id":id,"agent":"fake","model":"m"}))
        .await?;
    assert_eq!(back["driver"], "claude");
    assert_eq!(back["ref"], first);
    assert_eq!(back["refs"]["acpfake"], second);
    assert_eq!(texts(&d.state(&id).await?), after);
    d.send(&id, "and more").await?;
    let resumed = texts(&d.answer(&id, "and more").await?);
    assert_eq!(&resumed[..after.len()], after);
    assert_eq!(resumed[after.len()], "and more");
    assert!(resumed.last().unwrap().contains("> what next?"));
    d.send(&id, "again").await?;
    let all = texts(&d.answer(&id, "echo: again").await?);
    assert_eq!(all.last().unwrap(), "echo: again");
    for archived in [true, false] {
        d.call("sessions.archive", json!({"id":id,"archived":archived}))
            .await?;
    }
    assert_eq!(texts(&d.state(&id).await?), all);
    d.denied(
        "chat.switch",
        json!({"id":id,"agent":"echo"}),
        "no chat view",
    )
    .await?;
    d.stop().await
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn discover_agent_launched_in_shell_then_settle_imported_transcript() -> Result<()> {
    let d = Daemon::new("import").await?;
    let id = d.shell().await?;
    d.call("pty.input", json!({"id":id,"data":"\"$HOME/fixture\"\n"}))
        .await?;
    let list = d
        .wait("sessions.list", json!({}), |items| {
            rows(items)
                .iter()
                .any(|s| s["id"] == id && s["ref"].is_string())
        })
        .await?;
    let found = rows(&list).iter().find(|s| s["id"] == id).unwrap();
    assert_eq!(found["view"], "terminal");
    assert_eq!(found["driver"], "claude");
    assert_eq!(found["access"], "ask");
    uuid::Uuid::parse_str(string(&found["ref"]))?;
    let chat = d
        .call("sessions.view", json!({"id":id,"view":"chat"}))
        .await?;
    assert_eq!(chat["kind"], "agent");
    assert_eq!(chat["agent"], "claude");
    assert_eq!(
        texts(&d.state(&id).await?),
        ["hello from the cli", "hi there"]
    );
    let saved = d
        .call("sessions.settle", json!({"id":id,"notes":"x"}))
        .await?;
    assert!(
        fs::read_to_string(string(&saved["path"]))?.contains("> hello from the cli\n\nhi there")
    );
    d.stop().await
}

#[tokio::test]
async fn terminal_agents_resume_on_restart_while_shell_environment_starts_fresh() -> Result<()> {
    let mut d = Daemon::new("restore").await?;
    let request =
        json!({"projectId":d.project,"agent":"fake","model":"m","prompt":"hi","view":"terminal"});
    let agent = d.call("compose.start", request.clone()).await?;
    let id = &agent["id"];
    let reference = string(&agent["ref"]);
    uuid::Uuid::parse_str(reference)?;
    assert_eq!(agent["access"], "auto");
    assert!(args(&agent).contains(&format!(
        "--session-id {reference} --permission-mode auto --model m hi"
    )));
    d.scroll(id, "resumed=false").await?;
    let mut explicit = request;
    explicit["access"] = json!("full");
    let full = d.call("compose.start", explicit).await?;
    assert!(args(&full).contains(&format!(
        "--session-id {} --dangerously-skip-permissions --model m hi",
        string(&full["ref"])
    )));
    d.call("sessions.kill", json!({"id":full["id"]})).await?;
    let shell = d.shell().await?;
    d.call(
        "pty.input",
        json!({"id":shell,"data":"export EXAMPLE_PRIVATE=42; echo before=$EXAMPLE_PRIVATE\n"}),
    )
    .await?;
    d.scroll(&shell, "before=42").await?;
    d.restart().await?;
    assert_eq!(d.session(id).await?["status"], "running");
    assert_eq!(d.session(id).await?["ref"], reference);
    assert_eq!(d.session(&shell).await?["status"], "running");
    let output = d
        .scroll(id, &format!("fake cli on {reference} resumed=true"))
        .await?;
    assert!(output.contains("restarted"));
    d.call(
        "pty.input",
        json!({"id":shell,"data":"test -z \"$EXAMPLE_PRIVATE\" && echo fresh-$((41+1))\n"}),
    )
    .await?;
    d.scroll(&shell, "fresh-42").await?;
    d.stop().await
}
