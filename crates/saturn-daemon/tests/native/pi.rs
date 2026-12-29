//! Pi launcher coverage and optional real integration. The model is a loopback SSE endpoint.
//! SATURN_TEST_PI must be an absolute executable usable with a blank HOME.
use super::http::Server;
use super::*;
use axum::{Json, Router, extract::State};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};
use tokio::sync::Notify;

#[derive(Default)]
struct Model {
    seq: AtomicUsize,
    waiting: Notify,
    release: Notify,
    steered: AtomicBool,
    compacting: AtomicBool,
}

async fn complete(
    State(model): State<Arc<Model>>,
    Json(payload): Json<Value>,
) -> ([(&'static str, &'static str); 1], String) {
    let last = rows(&payload["messages"]).last().unwrap();
    let input = last.to_string();
    if !model.compacting.load(Ordering::SeqCst) && input.contains("hold the current turn") {
        model.waiting.notify_one();
        let _ = timeout(LIMIT, model.release.notified()).await;
    }
    if input.contains("steer this turn") {
        model.steered.store(true, Ordering::SeqCst)
    }
    let done = last["role"] == "tool"
        || model.compacting.load(Ordering::SeqCst)
        || model.steered.load(Ordering::SeqCst);
    let seq = model.seq.fetch_add(1, Ordering::SeqCst);
    let delta = if done {
        json!({"role":"assistant","content":"done"})
    } else {
        let (tool, args) = if input.contains("probe shell") {
            (
                "bash",
                json!({"command":"printf approved > pi-shell-result"}),
            )
        } else {
            ("write", json!({"path":"hello.txt","content":"hello"}))
        };
        json!({"role":"assistant","tool_calls":[{"index":0,"id":format!("call_{seq}"),"type":"function","function":{"name":tool,"arguments":args.to_string()}}]})
    };
    let chunk = |delta: Value, finish: Option<&str>| {
        let mut frame = json!({"id":format!("chatcmpl-{seq}"),"object":"chat.completion.chunk","created":1,"model":"demo","choices":[{"index":0,"delta":delta,"finish_reason":finish}]});
        if finish.is_some() {
            frame["usage"] = json!({"prompt_tokens":700,"completion_tokens":10,"total_tokens":710})
        }
        format!("data: {frame}\n\n")
    };
    let body = chunk(delta, None)
        + &chunk(json!({}), Some(if done { "stop" } else { "tool_calls" }))
        + "data: [DONE]\n\n";
    ([("content-type", "text/event-stream")], body)
}

async fn setup(url: &str) -> Result<Daemon> {
    let program = PathBuf::from(
        env::var_os("SATURN_TEST_PI")
            .context("provide an absolute Pi executable in SATURN_TEST_PI")?,
    );
    ensure!(
        program.is_absolute() && program.is_file(),
        "SATURN_TEST_PI is not an absolute executable"
    );
    let home = Home::new("pi").await?;
    let pi = home.path().join("pi-cli");
    std::os::unix::fs::symlink(program, &pi)?;
    home.append_config(&format!(
        "[agents.pi]\nrun='{} --model {{model}} {{prompt}}'\nchat='pi'",
        pi.display()
    ))?;
    let model = json!({"baseUrl":format!("{url}/v1"),"api":"openai-completions","apiKey":"dummy","models":[{"id":"demo","contextWindow":64000}]});
    fs::write(
        home.path().join("pi/models.json"),
        json!({"providers":{"localtest":model}}).to_string(),
    )?;
    fs::write(
        home.path().join("pi/settings.json"),
        json!({"compaction":{"keepRecentTokens":12}}).to_string(),
    )?;
    let state = home.path().join("state");
    fs::create_dir_all(&state)?;
    fs::write(state.join("pi-saturn.ts"), "// old extension")?;
    std::os::unix::fs::symlink("pi-saturn.ts", state.join("pi-saturn.js"))?;
    home.open().await
}

async fn start(d: &Daemon, prompt: &str, access: &str) -> Result<Value> {
    d.start(json!({"agent":"pi","model":"localtest/demo","prompt":prompt,"access":access}))
        .await
}

async fn turn(d: &Daemon, id: &Value, users: usize) -> Result<Value> {
    d.wait("chat.get", json!({"id":id}), |state| {
        let items = rows(&state["items"]);
        state["ready"] == true
            && state["busy"] == false
            && items
                .last()
                .is_some_and(|last| last["kind"] == "assistant" && last["text"] == "done")
            && items.iter().filter(|item| item["kind"] == "user").count() == users
    })
    .await
    .with_context(|| format!("waiting for Pi to finish {users} user messages"))
}

#[tokio::test]
#[ignore = "set SATURN_TEST_PI to an absolute Pi executable, no account needed"]
async fn real_pi_access_restore_steering_restart_branch_and_compaction() -> Result<()> {
    let model = Arc::new(Model::default());
    let server = Server::serve(Router::new().fallback(complete).with_state(model.clone())).await?;
    let mut d = setup(&server.url).await?;
    let file = d.home.repo.join("hello.txt");
    let id = start(&d, "test", "auto").await?;
    for (n, access) in ["auto", "ask", "full", "plan"].into_iter().enumerate() {
        match access {
            "auto" => {}
            "plan" => {
                d.call("chat.plan", json!({"id":id,"text":"test plan"}))
                    .await?;
            }
            _ => {
                d.call("chat.access", json!({"id":id,"access":access}))
                    .await?;
                d.send(&id, &format!("test {access}")).await?;
            }
        }
        if access == "ask" {
            d.approval(&id).await.context("Pi Ask approval")?;
            assert!(!file.exists());
            d.approve(&id, "deny").await?;
        }
        turn(&d, &id, n + 1).await?;
        let modified = matches!(access, "auto" | "full");
        assert_eq!(file.exists(), modified, "{access}");
        let records = d.call("chat.turns", json!({"id":id})).await?;
        let last = rows(&records).last().unwrap();
        assert_eq!(last["plan"], access == "plan");
        let files = rows(&last["changes"]["files"]);
        assert_eq!(files.len(), usize::from(modified));
        if modified {
            assert_eq!(files[0]["path"], "hello.txt");
        }
        if access == "auto" {
            let state = d.home.path().join("state");
            assert_eq!(
                fs::read_to_string(state.join("pi-saturn.ts"))?,
                "// old extension"
            );
            assert!(!state.join("pi-saturn.js").is_symlink());
            assert_eq!(
                fs::read(state.join("pi-saturn.js"))?,
                include_bytes!("../../../saturn-chat/src/pi-extension.js")
            );
            for redo in [false, true] {
                d.call(
                    "chat.restoreFile",
                    json!({"id":id,"message":last["id"],"path":"hello.txt","redo":redo}),
                )
                .await?;
                assert_eq!(file.exists(), redo);
            }
            assert_eq!(fs::read_to_string(&file)?, "hello");
        }
        if modified {
            fs::remove_file(&file)?;
        }
    }
    d.send(&id, "hold the current turn").await?;
    timeout(LIMIT, model.waiting.notified()).await?;
    d.send(&id, "steer this turn").await?;
    model.release.notify_one();
    let source = turn(&d, &id, 6).await?;
    assert!(model.steered.swap(false, Ordering::SeqCst));
    let records = d.call("chat.turns", json!({"id":id})).await?;
    assert_eq!(rows(&records).len(), 5);
    assert_reply_ids(&source, &records);
    let users = rows(&source["items"])
        .iter()
        .filter(|v| v["kind"] == "user")
        .map(|v| string(&v["text"]))
        .collect::<Vec<_>>();
    assert_eq!(users[4..], ["hold the current turn", "steer this turn"]);
    assert_eq!(
        d.call("chat.context", json!({"id":id})).await?,
        json!({"used":710,"limit":64000})
    );
    let first = rows(&source["items"])
        .iter()
        .find(|item| item["kind"] == "assistant")
        .unwrap();
    let fork = d
        .call(
            "chat.branch",
            json!({"id":id,"message":first["id"],"before":false}),
        )
        .await?;
    assert!(fork["ref"].is_null());
    assert_eq!(fork["access"], "full");
    let branch = &fork["id"];
    let initial = d.state(branch).await?;
    assert_eq!(rows(&initial["items"]).len(), 2);
    assert_eq!(initial["items"][0]["kind"], "user");
    assert_eq!(initial["items"][1]["kind"], "assistant");
    d.send(branch, "independent turn").await?;
    turn(&d, branch, 2).await?;
    assert_eq!(d.state(&id).await?["items"], source["items"]);

    d.restart().await?;
    let saved = turn(&d, branch, 2).await?;
    assert_eq!(&rows(&saved["items"])[..2], rows(&initial["items"]));
    assert_eq!(d.call("chat.turns", json!({"id":id})).await?, records);
    let reopened = d
        .wait("chat.get", json!({"id":id}), |state| state["ready"] == true)
        .await?;
    assert_reply_ids(&reopened, &records);

    fs::remove_file(&file)?;
    let readonly = start(&d, "side chat", "readonly").await?;
    turn(&d, &readonly, 1).await?;
    assert!(!file.exists());
    assert!(
        d.call("chat.access", json!({"id":readonly,"access":"full"}))
            .await
            .is_err()
    );
    let shell = start(&d, "probe shell deny", "auto").await?;
    let marker = d.home.repo.join("pi-shell-result");
    for (n, decision) in ["deny", "allow"].into_iter().enumerate() {
        if n > 0 {
            d.send(&shell, "probe shell allow").await?;
        }
        d.approval(&shell).await.context("Pi shell approval")?;
        assert!(!marker.exists());
        d.approve(&shell, decision).await?;
        turn(&d, &shell, n + 1).await?;
        assert_eq!(marker.exists(), decision == "allow");
    }
    assert_eq!(fs::read_to_string(marker)?, "approved");
    model.compacting.store(true, Ordering::SeqCst);
    d.call("chat.compact", json!({"id":id})).await?;
    d.wait("chat.get", json!({"id":id}), |state| {
        state["busy"] == false
            && rows(&state["items"])
                .iter()
                .any(|i| i["kind"] == "notice" && i["text"] == "Context compacted")
    })
    .await
    .context("Pi compaction")?;
    assert!(d.call("chat.context", json!({"id":id})).await?["used"].is_null());
    d.stop().await
}

fn assert_reply_ids(state: &Value, records: &Value) {
    for record in rows(records) {
        assert!(
            rows(&state["items"])
                .iter()
                .any(|item| item["kind"] == "assistant" && item["id"] == record["id"])
        );
    }
}

#[tokio::test]
async fn terminal_installs_js_adapter_atomically_without_overwriting_legacy_extension() -> Result<()>
{
    let home = Home::new("pi-launch").await?;
    home.append_config(&format!(
        "[agents.pi]\nrun='{} --model {{model}} {{prompt}}'\nchat='pi'",
        home.path().join("fixture").display()
    ))?;
    let state = home.path().join("state");
    let adapter = state.join("pi-saturn.js");
    let legacy = state.join("pi-saturn.ts");
    fs::create_dir_all(&state)?;
    fs::write(&legacy, "// rollback extension")?;
    std::os::unix::fs::symlink(&legacy, &adapter)?;
    let d = home.open().await?;
    for mode in ["ask", "full", "auto"] {
        let session=d.call("compose.start",json!({"projectId":d.project,"agent":"pi","model":"localtest/demo","prompt":"terminal","view":"terminal","access":mode})).await?;
        d.scroll(&session["id"], "Pi terminal started").await?;
        let command: Vec<String> =
            serde_json::from_slice(&fs::read(d.home.path().join("state/pi-argv.json"))?)?;
        let flag = command.iter().position(|arg| arg == "-e").unwrap();
        assert_eq!(Path::new(&command[flag + 1]), adapter);
        assert_eq!(command[flag + 2], "--saturn-access");
        assert_eq!(command[flag + 3], mode);
        assert!(command.iter().all(|arg| !arg.ends_with(".ts")));
        assert!(!adapter.is_symlink());
        assert_eq!(fs::read_to_string(&legacy)?, "// rollback extension");
        assert_eq!(
            fs::read(&adapter)?,
            include_bytes!("../../../saturn-chat/src/pi-extension.js")
        );
        d.call("sessions.kill", json!({"id":session["id"]})).await?;
        if mode == "ask" {
            let previous = fs::read(&adapter)?;
            fs::write(&adapter, vec![b' '; previous.len()])?;
        }
    }
    d.stop().await
}
