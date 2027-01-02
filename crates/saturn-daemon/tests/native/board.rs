use super::mcp::Mcp;
use super::*;
use std::io::Write;

async fn wiki(d: &Daemon) -> Result<PathBuf> {
    let dir = d.home.path().join("wiki");
    let status=d.call("wiki.setup",json!({"path":dir,"syncAt":"03:30","maintainerRun":"echo {prompt}","maintainerAt":"03:00"})).await?;
    assert_eq!(status["path"], json!(dir));
    assert_eq!(status["exists"], true);
    assert_eq!(status["sync"]["at"], "03:30");
    assert_eq!(status["maintainer"]["prAuto"], false);
    assert_eq!(status["maintainer"]["run"], "echo {prompt}");
    assert_eq!(status["maintainer"]["at"], "03:00");
    assert!(dir.join(".git").exists());
    Ok(dir)
}

#[tokio::test]
async fn initialize_sync_and_search_settled_transcripts_in_project_wiki() -> Result<()> {
    let d = Daemon::new("knowledge").await?;
    let dir = wiki(&d).await?;
    let sync = d.call("wiki.sync", json!({})).await?;
    assert_eq!(sync["sync"]["lastResult"], "committed");
    assert!(
        rows(&d.call("projects.list", json!({})).await?)
            .iter()
            .any(|p| p["id"] == "wiki")
    );
    let cfg = fs::read_to_string(d.home.path().join("config/config.toml"))?;
    assert!(cfg.contains("03:30") && cfg.contains("[agents.echo]"));
    let s=d.call("compose.start",json!({"projectId":d.project,"agent":"echo","model":"","prompt":"tune the zebra cache"})).await?;
    let id = &s["id"];
    d.scroll(id, "agent: tune the zebra cache").await?;
    let dry = d
        .call("sessions.settle", json!({"id":id,"dryRun":true}))
        .await?;
    let path = Path::new(string(&dry["path"]));
    assert_eq!(
        path.parent(),
        Some(dir.join("projects/demo/sessions").as_path())
    );
    assert!(path.to_string_lossy().ends_with("-tune-the-zebra-cache.md"));
    assert_eq!(dry["summarizer"], "head -c 33");
    assert!(!path.exists());
    let mut settled = d.events("session.settled");
    let result = d
        .call("sessions.settle", json!({"id":id,"notes":"Picked LRU."}))
        .await?;
    assert_eq!(result["session"]["archived"], true);
    assert_eq!(result["session"]["summaryPath"], dry["path"]);
    assert!(result["session"]["settledAt"].as_i64().unwrap() > 0);
    assert_eq!(settled.next(|e| e["id"] == *id).await?["summarized"], true);
    let note = fs::read_to_string(path)?;
    assert!(note.contains("Picked LRU.\n\nYou are closing a finished coding"));
    assert!(note.contains("agent: tune the zebra cache"));
    for query in ["zebra", "closing finished"] {
        let hits = d.call("sessions.search", json!({"query":query})).await?;
        assert_eq!(rows(&hits).len(), 1);
        assert_eq!(hits[0]["session"]["id"], *id);
    }
    d.stop().await
}

#[tokio::test]
async fn markdown_metadata_round_trips_and_history_preserves_notes() -> Result<()> {
    let d = Daemon::new("metadata").await?;
    wiki(&d).await?;
    let task=d.call("board.create",json!({"project":"demo","title":"Metadata","module":"App","labels":["UX","API","ux"],"priority":"high","workType":"feature","due":"2028-02-29","body":"My notes"})).await?;
    let key = &task["ref"];
    assert!(fs::read_to_string(string(&task["path"]))?.contains("labels: [UX, API]"));
    let loaded = d.call("board.get", json!({"ref":key})).await?;
    for (field, expected) in [
        ("module", "App"),
        ("due", "2028-02-29"),
        ("priority", "high"),
        ("workType", "feature"),
    ] {
        assert_eq!(loaded[field], expected)
    }
    assert_eq!(loaded["labels"], json!(["UX", "API"]));
    d.denied(
        "board.update",
        json!({"ref":key,"due":"2027-02-29"}),
        "due date",
    )
    .await?;
    d.denied(
        "board.update",
        json!({"ref":key,"module":"bad\nstatus: done"}),
        "name",
    )
    .await?;
    let edited = d
        .call(
            "board.update",
            json!({"ref":key,"priority":"","status":"doing","module":"","labels":[],"due":""}),
        )
        .await?;
    assert_eq!(edited["body"], "My notes");
    assert!(rows(&edited["labels"]).is_empty());
    for key in ["priority", "module", "due"] {
        assert!(edited[key].is_null())
    }
    let history = d.call("board.history", json!({"ref":key})).await?;
    assert_eq!(rows(&history).len(), 2);
    assert!(history[0]["changes"].to_string().contains("high → None"));
    assert_eq!(history[1]["changes"], json!(["Created task"]));
    d.stop().await
}

#[tokio::test]
async fn markdown_tasks_reflect_hand_edits_dependencies_agent_review_and_human_completion()
-> Result<()> {
    let d = Daemon::new("tasks").await?;
    let tasks = wiki(&d).await?.join("projects/demo/tasks");
    let main=d.call("board.create",json!({"project":"demo","title":"Terminal provider","body":"Why it matters.","blockedBy":["dinero-access"],"subtasks":["PTY adapter","Tests"]})).await?;
    let key = &main["ref"];
    assert_eq!(key, "demo/terminal-provider");
    assert_eq!(main["status"], "backlog");
    assert_eq!(main["column"], "blocked");
    assert_eq!(main["waitingOn"], json!(["demo/dinero-access"]));
    let dep = d
        .call(
            "board.create",
            json!({"project":d.project,"title":"Dinero access","status":"ready"}),
        )
        .await?;
    assert_eq!(dep["ref"], "demo/dinero-access");
    d.call("board.update", json!({"ref":dep["ref"],"status":"done"}))
        .await?;
    let get = json!({"ref":key});
    assert_eq!(d.call("board.get", get.clone()).await?["column"], "backlog");
    let file = tasks.join("terminal-provider.md");
    assert!(fs::read_to_string(&file)?.contains("## Subtasks\n\n- [ ] PTY adapter\n- [ ] Tests\n"));
    writeln!(
        fs::OpenOptions::new().append(true).open(&file)?,
        "- [ ] Written by hand"
    )?;
    let read = d.call("board.get", get.clone()).await?;
    assert_eq!(
        rows(&read["subtasks"])
            .iter()
            .map(|s| string(&s["text"]))
            .collect::<Vec<_>>(),
        ["PTY adapter", "Tests", "Written by hand"]
    );
    let send = json!({"ref":key,"index":0,"agent":"fake","model":"m"});
    let sent = d.call("board.send", send.clone()).await?;
    let id = &sent["session"]["id"];
    assert_eq!(sent["task"]["status"], "doing");
    assert_eq!(sent["task"]["subtasks"][0]["sessionId"], *id);
    assert!(string(&sent["session"]["prompt"]).contains("Subtask: PTY adapter"));
    d.denied("board.send", send, "already has").await?;
    let mut m = Mcp::open(&d, id, "2025-06-18").await?;
    m.tools(&[
        "tasks_list",
        "task_read",
        "task_create",
        "task_update",
        "task_review",
    ])
    .await?;
    assert!(
        m.call("task_read", json!({}))
            .await?
            .contains("0. PTY adapter (sent to an agent)")
    );
    m.denied("task_update", json!({"status":"done"})).await?;
    let created = m
        .call(
            "task_create",
            json!({"title":"Dinero webhook","subtasks":"a, b"}),
        )
        .await?;
    assert!(created.contains("demo/dinero-webhook"));
    assert!(
        m.call("tasks_list", json!({}))
            .await?
            .contains("demo/dinero-webhook \"Dinero webhook\": backlog")
    );
    assert!(
        m.call("task_review", json!({"note":"adapter in src/pty.rs"}))
            .await?
            .contains("Marked for review")
    );
    m.close().await?;
    let reviewed = d.call("board.get", get).await?;
    assert_eq!(reviewed["subtasks"][0]["review"], true);
    assert_eq!(reviewed["subtasks"][0]["done"], false);
    assert!(fs::read_to_string(&file)?.contains("  > fake: adapter in src/pty.rs"));
    let ticked = d
        .call("board.subtask", json!({"ref":key,"index":0,"done":true}))
        .await?;
    assert_eq!(ticked["subtasks"][0]["review"], false);
    assert_eq!(ticked["subtasks"][0]["done"], true);
    let tasks_list = d.call("board.list", json!({"project":"demo"})).await?;
    assert_eq!(
        rows(&tasks_list)
            .iter()
            .map(|t| string(&t["id"]))
            .collect::<Vec<_>>(),
        ["dinero-access", "dinero-webhook", "terminal-provider"]
    );
    d.call("board.remove", json!({"ref":"demo/dinero-webhook"}))
        .await?;
    assert!(!tasks.join("dinero-webhook.md").exists());
    d.stop().await
}

#[tokio::test]
async fn design_proposals_and_history_reject_stale_writes_and_preserve_strokes() -> Result<()> {
    let d = Daemon::new("design").await?;
    let id = d.chat("review design").await?;
    d.answer(&id, "echo: review design").await?;
    let mut m = Mcp::open(&d, &id, "2025-06-18").await?;
    let target = json!({"projectId":d.project});
    assert_eq!(d.call("design.read", target.clone()).await?["version"], 0);
    assert!(
        d.call("design.read", json!({"projectId":d.project,"version":0}))
            .await?
            .is_null()
    );
    let components = json!([{"id":"submit","kind":"button","text":"Ship","x":80,"y":50,"w":240,"h":64}]);
    let draft = d
        .call(
            "design.save",
            json!({"projectId":d.project,"version":0,"strokes":[[[5,10],[35,80]]],"components":components}),
        )
        .await?;
    assert_eq!(draft["components"], components);
    assert_eq!(m.value("design_read", json!({})).await?, draft);
    let response=m.call("design_update",json!({"version":1,"html":"<button id=\"submit\">Ship</button>","purposes":{"submit":"Save form"}})).await?;
    assert!(response.contains("version 2"));
    m.denied("design_update", json!({"version":1,"html":"lost update"}))
        .await?;
    let updated = d.call("design.read", target.clone()).await?;
    assert_eq!(updated["strokes"], draft["strokes"]);
    assert_eq!(updated["components"], components);
    assert_eq!(updated["purposes"]["submit"], "Save form");
    let css = "button {color:red}";
    let proposed_components = json!([{"id":"submit","kind":"button","text":"Send","x":80,"y":50,"w":240,"h":64}]);
    assert!(
        m.call("design_propose", json!({"version":2,"css":css,"components":proposed_components}))
            .await?
            .contains("for review")
    );
    m.denied("design_propose", json!({"version":1,"css":"stale"}))
        .await?;
    let proposals = d.call("design.proposals", target.clone()).await?;
    assert_eq!(proposals[0]["session"], id);
    let selection = json!({"projectId":d.project,"proposal":proposals[0]["id"]});
    let mut proposed = updated.clone();
    proposed["css"] = json!(css);
    proposed["components"] = proposed_components;
    assert_eq!(d.call("design.preview", selection.clone()).await?, proposed);
    assert_eq!(d.call("design.dismiss", selection).await?, true);
    assert!(rows(&d.call("design.proposals", target.clone()).await?).is_empty());
    assert_eq!(m.value("design_history", json!({})).await?, json!([1]));
    assert_eq!(m.value("design_read", json!({"revision":1})).await?, draft);
    m.denied("design_read", json!({"revision":99})).await?;
    assert_eq!(d.call("design.read", target).await?, updated);
    d.denied(
        "design.save",
        json!({"projectId":d.project,"version":2,"strokes":[[[1201,0]]]}),
        "Invalid sketch",
    )
    .await?;
    m.close().await?;
    d.stop().await
}
