//! End-to-end tests exercise the same package and run RPCs as the CLI. The
//! private shell fixture speaks enough Claude stream JSON to record one call
//! and finish it. No CLI credentials, desktop or JavaScript runtime are needed.
use anyhow::{Result, bail};
#[path = "support/agent.rs"]
mod agent;
use agent::{Fixture, package};
use saturn_base::token::read_token;
use saturn_cli::client::SaturnClient;
use saturn_daemon::server::{start_daemon, start_daemon_with_options};
use serde_json::{Value, json};
use std::{fs, path::PathBuf, time::Duration};
use tokio::time::{sleep, timeout};

const TEAM: &str = include_str!("../../../examples/rune/extensions/team-lint/workflows.rn");
const MANIFEST: &str = include_str!("../../../examples/rune/extensions/team-lint/plugin.toml");

impl Fixture {
    fn team(&self) -> Result<PathBuf> {
        let dir = self.paths.config.join("extensions/team-lint");
        fs::create_dir_all(&dir)?;
        fs::write(dir.join("plugin.toml"), MANIFEST)?;
        let file = dir.join("workflows.rn");
        fs::write(&file, TEAM)?;
        Ok(file)
    }
}

async fn wait_run(
    c: &SaturnClient,
    id: &Value,
    predicate: impl Fn(&Value) -> bool,
) -> Result<Value> {
    timeout(Duration::from_secs(12), async {
        loop {
            let state = c.call("workflows.get", json!({"runId":id})).await?;
            if predicate(&state) {
                return Ok(state);
            }
            if matches!(
                state["status"].as_str(),
                Some("failed" | "succeeded" | "cancelled" | "paused" | "uncertain")
            ) {
                bail!(
                    "unexpected state {} at {}: {}",
                    state["status"],
                    state["index"],
                    state["error"]
                );
            }
            sleep(Duration::from_millis(25)).await;
        }
    })
    .await?
}

fn order(flow: &Value) -> Vec<&str> {
    flow["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["id"].as_str().unwrap())
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn bundled_run_is_pinned_through_live_edit_and_reconnect() -> Result<()> {
    let fixture = Fixture::new()?;
    let (daemon, c, parent) = fixture.open().await?;
    let catalog = c.call("workflows.list", json!({})).await?;
    let default = ["implement", "test", "review"];
    assert_eq!(order(&catalog["workflows"][0]), default);
    let mut request = json!({"id":"saturn.implement","sessionId":parent["id"],"prompt":"make a change",
        "requestId":"first","revision":catalog["revision"],"worktree":true});
    for method in [
        "workflows.run",
        "workflows.list",
        "workflows.reload",
        "workers.dispatch",
        "workers.lookup",
        "workers.reconcile",
    ] {
        let err = c
            .call(
                "hub.call",
                json!({"method":method,"name":"remote","params":request}),
            )
            .await
            .unwrap_err();
        assert!(
            err.to_string()
                .contains("unavailable through the mobile Hub")
        );
    }
    let preview = c.call("workflows.preview", request.clone()).await?;
    assert_eq!(preview["status"], "preview");
    assert!(preview.get("runId").is_none());
    request["previewId"] = preview["preview"].clone();
    let mut changed = request.clone();
    changed["prompt"] = json!("changed");
    assert!(c.call("workflows.run", changed.clone()).await.is_err());
    assert_eq!(fixture.history(), "");
    fs::write(&fixture.block, "hold")?;
    let first = c.call("workflows.run", request.clone()).await?;
    let id = &first["runId"];
    assert_eq!(
        c.call("workflows.run", request.clone()).await?["runId"],
        *id
    );
    assert!(c.call("workflows.run", changed).await.is_err());
    wait_run(&c, id, |v| v["status"] == "running").await?;
    let file = fixture.team()?;
    package(&c, "install", "team-lint").await?;
    let updated = c.call("workflows.list", json!({})).await?;
    assert_ne!(catalog["revision"], updated["revision"]);
    assert_eq!(
        order(&updated["workflows"][0]),
        ["implement", "review", "team.lint", "test"]
    );
    assert_eq!(
        c.call("workflows.run", request.clone()).await?["runId"],
        *id
    );
    c.close();
    fs::remove_file(&fixture.block)?;
    let next = fixture.connect(daemon.port).await?;
    let finished = wait_run(&next, id, |v| v["status"] == "succeeded").await?;
    assert_eq!(order(&finished["workflow"]), default);
    assert_eq!(fixture.history(), "implement\ntest\nreview\n");
    assert_eq!(fs::read_to_string(fixture.repo.join("tracked"))?, "base\n");
    assert!(
        finished["evidence"]["patch"]
            .as_str()
            .unwrap()
            .contains("+changed")
    );
    assert_eq!(
        finished["steps"][1]["evidence"],
        finished["steps"][2]["evidence"]
    );
    assert_eq!(finished["steps"][2]["target"]["access"], "readonly");
    let list = next
        .call("workflows.runs", json!({"sessionId":parent["id"]}))
        .await?;
    assert_eq!(list[0]["runId"], *id);
    assert!(list[0].get("prompt").is_none());
    request["requestId"] = json!("second");
    assert!(next.call("workflows.run", request.clone()).await.is_err());
    request["revision"] = updated["revision"].clone();
    request["previewId"] = Value::Null;
    let second = next.call("workflows.run", request.clone()).await?;
    wait_run(&next, &second["runId"], |v| v["status"] == "succeeded").await?;
    assert_eq!(
        fixture.history(),
        "implement\ntest\nreview\nimplement\nreview\nlint\ntest\n"
    );

    fs::write(
        &file,
        TEAM.replace("move_before(\"review\"", "move_before(\"missing\""),
    )?;
    let failed = next.call("workflows.reload", json!({})).await?;
    assert_eq!(failed["revision"], updated["revision"]);
    assert!(
        failed["error"]
            .as_str()
            .is_some_and(|e| e.contains("missing"))
    );
    fs::write(&file, TEAM)?;
    let restored = next.call("workflows.reload", json!({})).await?;
    assert!(restored["error"].is_null(), "{}", restored["error"]);
    assert_eq!(restored["revision"], updated["revision"]);
    package(&next, "disable", "team-lint").await?;
    let reverted = next.call("workflows.list", json!({})).await?;
    assert_eq!(order(&reverted["workflows"][0]), default);
    next.close();
    daemon.close().await;

    let recovery = start_daemon_with_options(fixture.paths.clone(), "127.0.0.1", 0, true).await?;
    let last = fixture.connect(recovery.port).await?;
    assert_eq!(
        last.call("workflows.list", json!({})).await?["workflows"],
        json!([])
    );
    assert_eq!(
        last.call("workflows.get", json!({"runId":id})).await?,
        finished
    );
    last.close();
    recovery.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn revocation_pauses_an_undispatched_step_and_cancel_preserves_live_children() -> Result<()> {
    let fixture = Fixture::new()?;
    let (daemon, c, parent) = fixture.open().await?;
    fs::write(&fixture.block, "hold")?;
    let req = json!({"id":"saturn.implement","sessionId":parent["id"],"prompt":"make a change"});
    let first = c.call("workflows.run", req.clone()).await?;
    let id = &first["runId"];
    let live = wait_run(&c, id, |v| v["status"] == "running").await?;
    assert!(
        c.call("workflows.run", req.clone())
            .await
            .unwrap_err()
            .to_string()
            .contains("owns")
    );
    package(&c, "disable", "orchestration").await?;
    assert_eq!(
        c.call("workflows.list", json!({})).await?["workflows"],
        json!([])
    );
    let child = &live["steps"][0]["dispatchId"];
    assert_eq!(
        c.call("tasks.get", json!({"id":child})).await?["id"],
        *child
    );
    fs::remove_file(&fixture.block)?;
    let paused = wait_run(&c, id, |v| v["status"] == "paused").await?;
    assert_eq!(paused["index"], 1);
    assert_eq!(fixture.history(), "implement\n");
    assert!(
        c.call("workflows.resume", json!({"runId":id}))
            .await
            .is_err()
    );
    package(&c, "enable", "orchestration").await?;
    c.call("workflows.resume", json!({"runId":id})).await?;
    wait_run(&c, id, |v| v["status"] == "succeeded").await?;
    assert_eq!(fixture.history(), "implement\ntest\nreview\n");

    fs::write(&fixture.block, "hold")?;
    let second = c.call("workflows.run", req).await?;
    let second_id = &second["runId"];
    let live = wait_run(&c, second_id, |v| v["status"] == "running").await?;
    let cancelled = c
        .call("workflows.cancel", json!({"runId":second_id}))
        .await?;
    assert_eq!(cancelled["status"], "cancelled");
    assert!(
        c.call("workflows.resume", json!({"runId":second_id}))
            .await
            .is_err()
    );
    fs::remove_file(&fixture.block)?;
    let kept = c
        .call(
            "tasks.get",
            json!({"id":live["steps"][0]["dispatchId"],"wait":5}),
        )
        .await?;
    assert_eq!(kept["status"], "done");
    assert_eq!(fixture.history(), "implement\ntest\nreview\nimplement\n");
    c.close();
    daemon.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn restart_marks_a_claim_uncertain_without_repeating_the_prompt() -> Result<()> {
    let fixture = Fixture::new()?;
    let (daemon, c, parent) = fixture.open().await?;
    fs::write(&fixture.block, "hold")?;
    let req = json!({"id":"saturn.implement","sessionId":parent["id"],"prompt":"make a change","requestId":"stable"});
    let first = c.call("workflows.run", req.clone()).await?;
    let id = &first["runId"];
    wait_run(&c, id, |v| v["status"] == "running").await?;
    timeout(Duration::from_secs(8), async {
        while fixture.history().is_empty() {
            sleep(Duration::from_millis(30)).await;
        }
    })
    .await?;
    c.close();
    daemon.close().await;
    fs::remove_file(&fixture.block)?;
    let daemon = start_daemon(fixture.paths.clone(), "127.0.0.1", 0).await?;
    let c = fixture.connect(daemon.port).await?;
    let state = wait_run(&c, id, |v| v["status"] == "uncertain").await?;
    assert_eq!(
        state["steps"][0]["dispatchId"],
        first["steps"][0]["dispatchId"]
    );
    assert_eq!(c.call("workflows.run", req.clone()).await?["runId"], *id);
    assert_eq!(fixture.history(), "implement\n");
    c.call("workflows.cancel", json!({"runId":id})).await?;
    c.close();
    daemon.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn claimed_worker_receipts_survive_a_lost_reply_and_cannot_retarget() -> Result<()> {
    let fixture = Fixture::new()?;
    let (daemon, c, parent) = fixture.open().await?;
    let dispatch = uuid::Uuid::new_v4().to_string();
    let mut args = json!({"dispatchId":dispatch,"projectId":parent["projectId"],"agent":"fake","model":"small",
        "access":"ask","view":"chat","prompt":"remote worker","worktree":true});
    // Simulate a caller that lost its connection after the launch. The new
    // connection knows only the precommitted operation ID.
    let first = c.call("workers.dispatch", args.clone()).await?;
    c.close();
    let c = fixture.connect(daemon.port).await?;
    let receipt = c
        .call("workers.lookup", json!({"dispatchId":dispatch}))
        .await?;
    assert_eq!(receipt["id"], first["id"]);
    let duplicate = c.call("workers.dispatch", args.clone()).await?;
    assert_eq!(duplicate["id"], receipt["id"]);
    args["prompt"] = json!("a new prompt");
    assert!(
        c.call("workers.dispatch", args)
            .await
            .unwrap_err()
            .to_string()
            .contains("different arguments")
    );
    let result = c
        .call("tasks.get", json!({"id":first["id"],"wait":5}))
        .await?;
    assert_eq!(result["status"], "done");
    assert_eq!(fixture.history(), "remote\n");
    c.close();
    daemon.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn selected_failure_preview_pins_local_changes_and_reruns_only_its_suite() -> Result<()> {
    let fixture = Fixture::new()?;
    // Keep an uncommitted config and a new test file. The reviewer must see
    // both in its own checkout and never change either file in the parent.
    fs::create_dir(fixture.repo.join("test"))?;
    fs::write(fixture.repo.join("test/math.test.ts"), "new test\n")?;
    fs::write(
        fixture.repo.join("saturn.toml"),
        format!(
            r#"
[tests.other]
run = 'echo wrong >> {events}'
[tests.focus]
run = '''echo target >> {events}; printf 'FAIL  test/math.test.ts > adds\nAssertionError: expected 1 to be 2\n ❯ test/math.test.ts:7:3\n'; exit 1'''
"#,
            events = fixture.events.display()
        ),
    )?;
    let (daemon, c, parent) = fixture.open().await?;
    let run = c
        .call(
            "tests.run",
            json!({"sessionId":parent["id"],"name":"focus"}),
        )
        .await?;
    timeout(Duration::from_secs(8), async {
        loop {
            let recent = c
                .call("tests.list", json!({"sessionId":parent["id"]}))
                .await?;
            if recent[0]["status"] == "failed" {
                return Ok::<_, anyhow::Error>(());
            }
            sleep(Duration::from_millis(25)).await;
        }
    })
    .await??;
    let file = fixture.team()?;
    fs::write(
        file,
        r#"
pub fn setup() {
    let flow = workflows::extend("saturn.review-failure");
    flow.insert_before("review", "rerun", "tests.selected");
    flow.configure("rerun", "on_failure", "continue");
}
"#,
    )?;
    package(&c, "install", "team-lint").await?;
    let mut args = json!({"id":"saturn.review-failure","sessionId":parent["id"],"testRunId":run["id"],
        "failureIndex":0,"prompt":"Review this failure"});
    let preview = c.call("workflows.preview", args.clone()).await?;
    assert_eq!(preview["worktree"], true);
    assert_eq!(preview["selection"]["suite"], "focus");
    assert_eq!(preview["selection"]["failure"]["line"], 7);
    assert_eq!(preview["selection"]["failure"]["file"], "test/math.test.ts");
    assert_eq!(preview["steps"][0]["target"]["suite"], "focus");
    let mut invalid = args.clone();
    invalid["failureIndex"] = json!(1);
    assert!(c.call("workflows.run", invalid).await.is_err());
    args["previewId"] = preview["preview"].clone();
    fs::write(fixture.repo.join("tracked"), "changed after preview\n")?;
    assert!(
        c.call("workflows.run", args.clone())
            .await
            .unwrap_err()
            .to_string()
            .contains("changed")
    );
    fs::write(fixture.repo.join("tracked"), "base\n")?;
    let review = c.call("workflows.run", args).await?;
    let finished = wait_run(&c, &review["runId"], |v| v["status"] == "succeeded").await?;
    assert_eq!(fixture.history(), "target\ntarget\nreview\n");
    let child = PathBuf::from(finished["checkout"].as_str().unwrap());
    assert_ne!(child, fixture.repo);
    assert_eq!(
        fs::read_to_string(child.join("test/math.test.ts"))?,
        "new test\n"
    );
    assert_eq!(fs::read_to_string(fixture.repo.join("tracked"))?, "base\n");
    assert_eq!(
        finished["evidence"]["digest"],
        preview["evidence"]["digest"]
    );
    assert!(
        finished["steps"][0]["result"]
            .as_str()
            .is_some_and(|s| s.starts_with("failed"))
    );
    c.close();
    daemon.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hub_queue_reconciles_the_original_worker_after_a_lost_acknowledgement() -> Result<()> {
    let host = Fixture::new()?;
    let worker = Fixture::new()?;
    let (a, c, parent) = host.open().await?;
    let (b, remote, peer) = worker.open().await?;
    c.call(
        "hub.configure",
        json!({"enabled":true,"organization":"Demo"}),
    )
    .await?;
    c.call(
        "machines.add",
        json!({
            "name":"one","url":format!("ws://127.0.0.1:{}",b.port),"token":read_token(&worker.paths)
        }),
    )
    .await?;
    timeout(Duration::from_secs(8), async {
        while c.call("hub.environments", json!({})).await?[0]["online"] != true {
            sleep(Duration::from_millis(30)).await;
        }
        Ok::<_, anyhow::Error>(())
    })
    .await??;
    let target =
        json!({"machine":"one","projectId":peer["projectId"],"agent":"fake","model":"small"});
    let grant = |item: &Value| json!({"parent":parent["id"],"targets":[item]});
    c.call("workers.configure", grant(&target)).await?;
    let file = host.team()?;
    fs::write(
        file.parent().unwrap().join("plugin.toml"),
        MANIFEST.replace(
            "\"workflows.extend\", \"tests.run\"",
            "\"workflows.define\", \"agents.delegate\"",
        ),
    )?;
    fs::write(
        file,
        r#"
pub fn setup() {
    let flow = workflows::define("team.remote", "Remote worker");
    flow.step("worker", "workers.enqueue");
    flow.configure("worker", "machine", "one");
}"#,
    )?;
    package(&c, "install", "team-lint").await?;
    let req = json!({"id":"team.remote","sessionId":parent["id"],"prompt":"remote worker","requestId":"remote"});
    let run = c.call("workflows.run", req.clone()).await?;
    wait_run(&c, &run["runId"], |v| v["status"] == "succeeded").await?;
    let job = &run["steps"][0]["dispatchId"];
    let receipt = remote
        .call("workers.lookup", json!({"dispatchId":job}))
        .await?;
    assert_eq!(worker.history(), "remote\n");
    // Discard the Hub's acknowledgement and its in-memory routing information.
    // The target daemon still owns the original worktree and dispatch receipt.
    let db = rusqlite::Connection::open(host.paths.state.join("saturn.db"))?;
    assert_eq!(
        db.execute(
            "update worker_queue set state='check',session=null where job=?1",
            [job.as_str().unwrap()]
        )?,
        1
    );
    drop(db);
    let mut changed = target.clone();
    changed["model"] = json!("larger");
    c.call("workers.configure", grant(&changed)).await?;
    let check = json!({"job":job,"parent":parent["id"]});
    assert!(c.call("workers.reconcile", check.clone()).await.is_err());
    c.call("workers.configure", grant(&target)).await?;
    let restored = c.call("workers.reconcile", check.clone()).await?;
    assert_eq!(restored["session"], receipt["id"]);
    assert_eq!(
        c.call("workers.result", check).await?["task"]["status"],
        "done"
    );
    assert_eq!(c.call("workflows.run", req).await?["runId"], run["runId"]);
    assert_eq!(worker.history(), "remote\n");
    c.close();
    remote.close();
    a.close().await;
    b.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cli_can_start_a_run_and_disabling_packages_leaves_a_pending_approval_intact() -> Result<()>
{
    let fixture = Fixture::new()?;
    let (daemon, c, parent) = fixture.open().await?;
    let context = saturn_cli::cli::Ctx {
        paths: fixture.paths.clone(),
        url: Some(format!("ws://127.0.0.1:{}", daemon.port)),
        token: read_token(&fixture.paths),
        session: None,
        cwd: fixture.repo.to_string_lossy().into(),
    };
    let mut output = Vec::new();
    let code = saturn_cli::cli::run(
        [
            "workflow",
            "run",
            "saturn.implement",
            "--session",
            parent["id"].as_str().unwrap(),
            "--prompt",
            "permission needed",
            "--request-id",
            "cli",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect(),
        &context,
        &mut output,
    )
    .await?;
    assert_eq!(code, 0);
    let req: Value = serde_json::from_slice(&output)?;
    let id = &req["runId"];
    let waiting = wait_run(&c, id, |v| v["status"] == "waiting").await?;
    let child = &waiting["steps"][0]["dispatchId"];
    let approval = c.call("chat.get", json!({"id":child})).await?["approvals"][0].clone();
    assert!(approval["id"].is_string());
    package(&c, "disable", "orchestration").await?;
    c.close();
    let again = fixture.connect(daemon.port).await?;
    let pending = again.call("chat.get", json!({"id":child})).await?;
    assert_eq!(pending["approvals"][0], approval);
    again
        .call(
            "chat.approve",
            json!({"id":child,"approval":approval["id"],"decision":"allow"}),
        )
        .await?;
    wait_run(&again, id, |v| v["status"] == "paused").await?;
    assert_eq!(fixture.history(), "approval\ndecision\n");
    assert_eq!(
        again.call("chat.get", json!({"id":child})).await?["approvals"],
        json!([])
    );
    again.close();
    daemon.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn approved_upgrade_preview_composes_without_activating_or_dropping_an_edit() -> Result<()> {
    let fixture = Fixture::new()?;
    let (daemon, c, _) = fixture.open().await?;
    let dir = fixture.paths.config.join("extensions/team-base");
    fs::create_dir_all(&dir)?;
    let define = |version: &str, tail: &str| -> Result<()> {
        fs::write(
            dir.join("plugin.toml"),
            MANIFEST
                .replace("team-lint", "team-base")
                .replace("1.0.0", version)
                .replace("workflows.extend", "workflows.define"),
        )?;
        fs::write(
            dir.join("workflows.rn"),
            format!(
                r#"
pub fn setup() {{
    let flow = workflows::define("team.base", "Company workflow");
    flow.step("test","checks.unit");
    {tail}
}}"#
            ),
        )?;
        Ok(())
    };
    let review = r#"flow.step("review","checks.unit");"#;
    define("1.0.0", review)?;
    let mut args = json!({"op":"install","id":"team-base"});
    args["approval"] = c.call("packages.preview", args.clone()).await?["approval"].clone();
    c.call("packages.apply", args).await?;
    let local = fixture.team()?;
    fs::write(local, TEAM.replace("saturn.implement", "team.base"))?;
    package(&c, "install", "team-lint").await?;
    let before = c.call("workflows.list", json!({})).await?;
    let flow = |v: &Value| {
        v["workflows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|w| w["id"] == "team.base")
            .unwrap()
            .clone()
    };
    assert_eq!(order(&flow(&before)), ["review", "team.lint", "test"]);

    define(
        "1.1.0",
        &format!(r#"{review} flow.step("verify","checks.unit");"#),
    )?;
    let mut proposed = json!({"op":"upgrade","id":"team-base"});
    assert!(
        c.call("workflows.previewUpgrade", proposed.clone())
            .await
            .is_err()
    );
    proposed["approval"] = c.call("packages.preview", proposed.clone()).await?["approval"].clone();
    let preview = c.call("workflows.previewUpgrade", proposed.clone()).await?;
    assert_eq!(
        preview["changes"][0]["after"],
        json!(["review", "team.lint", "test", "verify"])
    );
    assert_eq!(c.call("workflows.list", json!({})).await?, before);
    c.call("packages.apply", proposed.clone()).await?;
    let after = c.call("workflows.list", json!({})).await?;
    assert_eq!(flow(&preview), flow(&after));
    assert_eq!(preview["revision"], after["revision"]);

    define("1.2.0", r#"flow.step("replacement","checks.unit");"#)?;
    let mut incompatible = json!({"op":"upgrade","id":"team-base"});
    incompatible["approval"] =
        c.call("packages.preview", incompatible.clone()).await?["approval"].clone();
    for method in ["workflows.previewUpgrade", "packages.apply"] {
        let error = c
            .call(method, incompatible.clone())
            .await
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("team-lint") && error.contains("Missing step review"),
            "{error}"
        );
        assert_eq!(c.call("workflows.list", json!({})).await?, after);
    }
    package(&c, "disable", "team-lint").await?;
    package(&c, "upgrade", "team-base").await?;
    let current = c.call("workflows.list", json!({})).await?;
    assert_eq!(order(&flow(&current)), ["test", "replacement"]);
    c.close();
    daemon.close().await;
    Ok(())
}
