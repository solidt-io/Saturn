use saturn_base::{
    paths::{Paths, ensure_dirs},
    token::read_token,
};
use saturn_cli::client::SaturnClient;
use saturn_daemon::server::{start_daemon, start_daemon_with_options};
use serde_json::{Value, json};
use std::{fs, time::Duration};

const EXAMPLE: &str = include_str!("../../../examples/rune/init.rn");

fn fixture() -> anyhow::Result<(tempfile::TempDir, Paths)> {
    let dir = tempfile::tempdir()?;
    let paths = Paths {
        config: dir.path().join("config"),
        state: dir.path().join("state"),
        data: dir.path().join("data"),
    };
    ensure_dirs(&paths)?;
    fs::write(
        paths.config.join("config.toml"),
        "[daemon]\nshell='/bin/sh'\n[rune]\nenabled=true\n",
    )?;
    Ok((dir, paths))
}

async fn wait_for(
    client: &SaturnClient,
    predicate: impl Fn(&Value) -> bool,
) -> anyhow::Result<Value> {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let status = client.call("rune.status", json!({})).await?;
            if predicate(&status) {
                return Ok(status);
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await?
}

#[tokio::test]
async fn recovery_switch_suppresses_config() -> anyhow::Result<()> {
    let (_dir, paths) = fixture()?;
    fs::write(paths.config.join("init.rn"), EXAMPLE)?;
    let daemon = start_daemon_with_options(paths, "127.0.0.1", 0, true).await?;
    let call = |method| daemon.core.clone().handle(method, json!({}));
    assert!(call("hello").await?.get("rune").is_none());
    assert_eq!(call("rune.status").await?["enabled"], false);
    assert!(call("rune.reload").await.is_err());
    daemon.close().await;
    Ok(())
}

#[tokio::test]
async fn live_daemon_retries_only_the_selected_sessions_suite() -> anyhow::Result<()> {
    let (dir, paths) = fixture()?;
    let init = paths.config.join("init.rn");
    fs::write(&init, "pub fn setup( {")?;
    let repo = dir.path().join("demo");
    fs::create_dir(&repo)?;
    let config = repo.join("saturn.toml");
    fs::write(&config, "[tests.unit]\nrun='exit 1'\n")?;
    let daemon = start_daemon(paths.clone(), "127.0.0.1", 0).await?;
    let connect = || {
        SaturnClient::new(
            &format!("ws://127.0.0.1:{}", daemon.port),
            read_token(&paths).as_deref(),
            false,
        )
    };
    let c = connect()?;
    c.connect().await?;
    assert_eq!(c.call("hello", json!({})).await?["rune"], 1);
    for method in ["rune.run", "rune.reload", "rune.check", "rune.help", "rune.status", "rune.commands"] {
        let err = c
            .call(
                "hub.call",
                json!({"method": method, "name":"demo", "params":{}}),
            )
            .await
            .unwrap_err();
        assert!(
            err.to_string()
                .contains("unavailable through the mobile Hub")
        );
    }
    let initial = c.call("rune.status", json!({})).await?;
    assert!(initial["error"].as_str().unwrap().contains("init.rn:1:"));
    assert_eq!(initial["commands"], json!([]));
    let project = c
        .call("projects.add", json!({"paths":[repo], "name":"demo"}))
        .await?;
    let create = || {
        c.call(
            "sessions.create",
            json!({"projectId":project["id"], "kind":"shell"}),
        )
    };
    let first = create().await?;
    let second = create().await?;
    let cmd = |s: &Value| json!({"sessionId":s["id"],"id":"user.retry"});
    fs::write(init.with_extension("tmp"), EXAMPLE)?;
    fs::rename(init.with_extension("tmp"), &init)?;
    let ready = wait_for(&c, |s| s["error"].is_null()).await?;
    assert_eq!(ready["commands"][0]["id"], "user.retry");
    assert!(
        c.call("rune.reload", json!({"source": EXAMPLE}))
            .await
            .is_err()
    );
    assert!(
        c.call("rune.run", cmd(&json!({"id":"missing"})))
            .await
            .is_err()
    );
    // Dispatch without a UI. Wait for the result to be saved before reconnecting.
    c.close();
    let run = daemon
        .core
        .run_tests(first["id"].as_str().unwrap(), "unit")?;
    tokio::time::timeout(Duration::from_secs(5), async {
        while daemon.core.store.runs(&run.session_id)[0].status
            == saturn_base::protocol::TestStatus::Running
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await?;
    let next = connect()?;
    next.connect().await?;
    wait_for(&next, |s| s["messages"] == json!(["Failed: unit"])).await?;
    assert_eq!(
        next.call("rune.commands", json!({})).await?,
        ready["commands"]
    );
    assert_eq!(
        next.call("rune.run", cmd(&second)).await?["message"],
        "No failed test in recent history"
    );
    fs::write(&init, "pub fn setup(){ loop {} }")?;
    let bad = next.call("rune.reload", json!({})).await?;
    assert!(bad["error"].is_string());
    let retried = next.call("rune.run", cmd(&first)).await?;
    assert_eq!(retried["name"], "unit");
    assert_ne!(retried["runId"], run.id);
    wait_for(&next, |s| {
        s["messages"] == json!(["Failed: unit", "Failed: unit"])
    })
    .await?;
    let second_window=connect()?;
    second_window.connect().await?;
    let code=EXAMPLE.replace("saturn::map(", "saturn::command(\"user.suite\", \"Run & inspect\", inspect); saturn::map(")+
        "\npub fn inspect(ctx){ saturn::sequence([saturn::action(\"test.first\"), saturn::action(\"test.results\")]) }";
    fs::write(&init, code)?;
    let help=next.call("rune.help",json!({})).await?;
    let components=help["components"].as_array().unwrap();
    assert!(components.iter().any(|c|c["id"]=="view.tasks" && c["fallback"]=="native"));
    assert!(components.iter().any(|c|c["id"]=="root" && c["optional"]==false));
    let checked=next.call("rune.check",json!({})).await?;
    assert_eq!(checked["commands"][1]["id"],"user.suite");
    let registered=next.call("rune.reload",json!({})).await?;
    assert_eq!(second_window.call("rune.status",json!({})).await?["revision"],registered["revision"]);
    let mut args=json!({"id":"user.suite","sessionId":first["id"]});
    assert!(next.call("rune.run",args.clone()).await.unwrap_err().to_string().contains("desktop"));
    assert_eq!(daemon.core.store.runs(&run.session_id).len(),2);
    args["desktop"]=json!(true);
    let shown=next.call("rune.run",args).await?;
    assert_eq!(shown["open"],"test.results");
    assert_eq!(shown["name"],"unit");
    let observed=wait_for(&second_window,|s|s["messages"].as_array().is_some_and(|v|v.len()>=3)).await?;
    assert_eq!(observed["messages"],json!(["Failed: unit","Failed: unit","Failed: unit"]));
    assert_eq!(observed["messages"],next.call("rune.status",json!({})).await?["messages"]);
    assert_eq!(daemon.core.store.runs(&run.session_id).len(),3);
    second_window.close();
    fs::write(&config, "")?;
    assert!(
        next.call("rune.run", cmd(&first))
            .await
            .unwrap_err()
            .to_string()
            .contains("no test called unit")
    );
    fs::remove_file(init)?;
    wait_for(&next, |s| s["commands"] == json!([])).await?;
    next.close();
    daemon.close().await;
    Ok(())
}
