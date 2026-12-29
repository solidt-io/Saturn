use saturn_rune::{Action, Host, Invocation, Test};
use std::fs;

const EXAMPLE: &str = include_str!("../../../examples/rune/init.rn");

fn test(status: &str) -> Test {
    Test {
        id: "run".into(),
        name: "suite".into(),
        session_id: "s".into(),
        status: status.into(),
    }
}

async fn retry(host: &Host) -> anyhow::Result<Action> {
    host.run(
        "user.retry".into(),
        None,
        Invocation {
            session_id: "s".into(),
            tests: vec![test("passed"), test("failed")],
        },
    )
    .await
}

#[tokio::test]
async fn edit_and_recover() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("init.rn");
    fs::write(&path, EXAMPLE)?;
    let host = Host::start(path.clone(), |_| {})?;
    let status = host.status().await?;
    assert!(status.error.is_none(), "{status:?}");
    assert_eq!(status.commands[0].keys.as_deref(), Some("Alt+Shift+R"));
    assert_eq!(retry(&host).await?, Action::RunTest("suite".into()));
    let duplicate = EXAMPLE.replace(
        "saturn::map(",
        "saturn::command(\"user.retry\", \"Duplicate\", retry); saturn::map(",
    );
    for code in [
        &duplicate,
        "pub fn setup( {",
        "pub fn setup(){ loop {} }",
        "pub fn setup(){saturn::map(\"a\",\"absent\");}",
        &"a".repeat(65537),
    ] {
        fs::write(&path, code)?;
        let failed = host.reload().await?;
        assert!(failed.error.as_deref().unwrap().contains("init.rn"));
        assert_eq!(failed.revision, status.revision);
        assert_eq!(retry(&host).await?, Action::RunTest("suite".into()));
    }
    fs::write(&path, EXAMPLE.replace("== \"failed\"", "== \"error\""))?;
    assert!(host.reload().await?.error.is_none());
    assert_eq!(
        retry(&host).await?,
        Action::Message("No failed test in recent history".into())
    );
    Ok(())
}

#[tokio::test]
async fn hooks_are_replaced_and_cannot_start_tests() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("init.rn");
    let host = Host::start(path.clone(), |_| {})?;
    assert!(host.status().await?.commands.is_empty());
    fs::write(&path, EXAMPLE)?;
    for _ in 0..10 {
        assert!(host.reload().await?.error.is_none());
    }
    host.finished(test("passed"));
    host.finished(test("failed"));
    assert_eq!(host.status().await?.messages, ["Failed: suite"]);
    fs::write(
        &path,
        EXAMPLE.replace(
            "saturn::message(`Failed: ${event.name}`)",
            "saturn::tests::run(event.name)",
        ),
    )?;
    assert!(host.reload().await?.error.is_none());
    host.finished(test("failed"));
    assert!(
        host.status()
            .await?
            .messages
            .back()
            .unwrap()
            .contains("only return a message")
    );
    Ok(())
}

#[tokio::test]
async fn bad_callbacks_are_bounded_and_isolated() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("init.rn");
    fs::write(
        &path,
        r#"
        pub fn setup() {
            saturn::command("user.loop", "Loop", spinning);
            saturn::command("user.throw", "Fail", fail);
            saturn::command("user.ok", "OK", ok);
        }
        fn spinning(ctx) { loop {} }
        fn fail(ctx) { panic!("deliberate failure") }
        fn ok(ctx) { saturn::message(ctx.session_id) }
    "#,
    )?;
    let host = Host::start(path.clone(), |_| {})?;
    let status = host.status().await?;
    assert!(status.error.is_none(), "{status:?}");
    let call = |id: &str| {
        host.run(
            id.into(),
            Some(status.revision),
            Invocation {
                session_id: "active".into(),
                tests: vec![],
            },
        )
    };
    let looping = call("user.loop").await.unwrap_err().to_string();
    assert!(looping.contains("limited"), "{looping}");
    let thrown = call("user.throw").await.unwrap_err().to_string();
    assert!(
        thrown.contains("deliberate failure") && thrown.contains("init.rn:"),
        "{thrown}"
    );
    assert_eq!(call("user.ok").await?, Action::Message("active".into()));
    host.reload().await?;
    assert!(
        call("user.ok")
            .await
            .unwrap_err()
            .to_string()
            .contains("changed")
    );
    Ok(())
}

#[tokio::test]
async fn overload_drops_events_without_blocking_and_bounds_history() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("init.rn");
    fs::write(&path, EXAMPLE)?;
    // Hold the worker at its first change notification while producers fill the queue.
    let (release, wait) = std::sync::mpsc::channel();
    let (ready, mut signals) = tokio::sync::mpsc::unbounded_channel();
    let hold = std::sync::Mutex::new(Some(wait));
    let host = Host::start(path, move |_| {
        let _ = ready.send(());
        if let Some(wait) = hold.lock().unwrap().take() {
            let _ = wait.recv_timeout(std::time::Duration::from_secs(5));
        }
    })?;
    signals.recv().await.unwrap();
    for _ in 0..33 {
        host.finished(test("failed"));
    }
    assert!(host.status().await.is_err());
    release.send(())?;
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        for _ in 0..32 {
            signals.recv().await.unwrap();
        }
    })
    .await?;
    let mut last = test("failed");
    last.name = "last".into();
    host.finished(last);
    let status = host.status().await?;
    assert_eq!(status.dropped_events, 1);
    assert_eq!(status.messages.len(), 32);
    assert_eq!(status.messages.back().unwrap(), "Failed: last");
    Ok(())
}

#[tokio::test]
async fn explicit_modules_reload_as_one_generation_and_never_follow_links() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("init.rn");
    let modules=dir.path().join("rune");
    fs::create_dir(&modules)?;
    fs::write(&path, "mod keys; pub fn setup() { keys::defaults(); }")?;
    let host=Host::start(path, |_|{})?;
    let broken=host.status().await?;
    assert!(broken.error.as_deref().is_some_and(|s|s.contains("rune/keys.rn")), "{broken:?}");
    let file=modules.join("keys.rn");
    let code=r#"
    pub fn defaults() {
        saturn::opt("keys.leader", "Alt+Space");
        saturn::opt("chat.width", 900);
        saturn::opt_for("session:blue", "chat.width", 800);
        saturn::opt_for("pane:blue:chat", "chat.width", 700);
        saturn::map("<leader>tr", "test.first");
        saturn::map_for("editor", "Alt+R", "editor.runQuery");
        saturn::command("user.retry", "Show result", report);
    }
    pub fn report(ctx) { saturn::message("green") }
    "#;
    fs::write(&file,code)?;
    let ready=tokio::time::timeout(std::time::Duration::from_secs(5),async {
        loop {
            let state=host.status().await.unwrap();
            if state.revision>0 {break state;}
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    }).await;
    assert!(ready.is_ok(),"{:?}",host.status().await?);
    let status=ready.unwrap();
    assert_eq!(status.modules, ["rune/keys.rn"]);
    assert_eq!(status.mappings.len(),2);
    assert_eq!(status.commands[0].source, "rune/keys.rn:9");
    let width=|sid,pane| saturn_rune::options::resolve(&status.options,"chat.width",sid,pane).unwrap().value.as_i64().unwrap();
    assert_eq!((width("blue","chat"),width("blue",""),width("red","chat")),(700,800,900));
    fs::write(&file,code.replace("green","blue"))?;
    let checked=host.check().await?;
    assert_eq!(checked.commands.len(),1);
    assert_eq!(host.status().await?.revision,status.revision);
    assert_eq!(retry(&host).await?,Action::Message("green".to_owned()));
    let updated=host.reload().await?;
    assert_eq!(retry(&host).await?,Action::Message("blue".to_owned()));
    for bad in [code.replace("900","false"),code.replace("chat.width","grants"),code.replace("test.first","made.up"), code.replace("green","green\" ?") ] {
        fs::write(&file,bad)?;
        let failed=host.reload().await?;
        assert!(failed.error.as_deref().is_some_and(|e|e.contains("rune/keys.rn")),"{failed:?}");
        assert_eq!(failed.revision,updated.revision);
        assert_eq!(retry(&host).await?,Action::Message("blue".to_owned()));
    }
    #[cfg(unix)] {
        let outside=dir.path().join("other.rn");
        fs::write(&outside, code)?;
        fs::remove_file(&file)?;
        std::os::unix::fs::symlink(outside, &file)?;
        assert!(host.check().await.is_err());
        assert_eq!(host.reload().await?.revision,updated.revision);
    }
    Ok(())
}

#[tokio::test]
async fn sequences_validate_context_recursion_and_effects_before_dispatch() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("init.rn");
    fs::write(&path,r#"
        pub fn setup() {
            saturn::command("user.show","Show suite",show);
            saturn::command("user.loop","Recursive",again);
        }
        fn show(ctx) {
            saturn::sequence([saturn::message(ctx.session.id),saturn::action("test.first"),saturn::action("test.results")])
        }
        fn again(ctx) { saturn::action("user.loop") }
    "#)?;
    let host=Host::start(path.clone(), |_|{})?;
    let run=|id:&str,desktop|host.invoke(id.to_owned(),None,Invocation{session_id:"a".into(),tests:vec![]},
        saturn_rune::Context{desktop,suites:vec!["unit".into(),"system".into()],..Default::default()});
    assert_eq!(run("test.first",false).await?,Action::RunTest("unit".to_string()));
    assert!(run("user.loop",true).await.unwrap_err().to_string().contains("Recursive"));
    assert!(run("user.show",false).await.unwrap_err().to_string().contains("desktop"));
    assert_eq!(run("user.show",true).await?,Action::Sequence(vec![
        Action::Message("a".to_string()),Action::RunTest("unit".to_string()),Action::ShowResults
    ]));
    fs::write(&path,r#"pub fn setup(){saturn::replace("test.first", last);} fn last(ctx){saturn::tests::run(ctx.suites[1])}"#)?;
    assert_eq!(host.reload().await?.overrides,["test.first"]);
    assert_eq!(run("test.first",false).await?,Action::RunTest("system".to_string()));
    Ok(())
}

#[tokio::test]
async fn editor_shortcuts_are_local_and_require_code_focus() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("init.rn");
    let script = r#"pub fn setup() {
        saturn::opt("keys.leader", "Alt+Space");
        saturn::map("<leader>qm", "editor.command.demo.mark");
        saturn::map_for("editor", "Alt+Q", "editor.command.sql.run");
    }"#;
    fs::write(&path, script)?;
    let host = Host::start(path.clone(), |_| {})?;
    let status = host.status().await?;
    assert!(status.error.is_none(), "{status:?}");
    assert!(status.commands.is_empty());
    assert_eq!(status.mappings.len(), 2);
    assert!(status.mappings.iter().all(|m| m.scope == "editor"));
    for invalid in [
        script.replace("\"editor\",", "\"chat\","),
        script.replace("demo.mark", ""),
        script.replace("sql.run", "sql bad"),
    ] {
        fs::write(&path, invalid)?;
        let failed = host.reload().await?;
        assert!(failed.error.is_some());
        assert_eq!(failed.mappings, status.mappings);
    }
    Ok(())
}
