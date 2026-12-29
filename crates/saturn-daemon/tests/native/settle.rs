//! Exercise the real asynchronous archive flow. These commands are private
//! shell fixtures with no network, agent credentials or ambient configuration.
use super::*;
use rusqlite::Connection;
use saturn_tools::settle::PENDING;

async fn setup(script: &str, with_argument: bool) -> Result<Daemon> {
    let home = Home::new("closing").await?;
    let command = home.path().join("summarize");
    fs::write(
        &command,
        format!("#!/bin/sh\nset -eu\n[ \"$SATURN_SETTLE\" = 1 ]\n{script}\n"),
    )?;
    fs::set_permissions(&command, fs::Permissions::from_mode(0o700))?;
    let arg = if with_argument { " {prompt}" } else { "" };
    let config = home.path().join("config/config.toml");
    let text = fs::read_to_string(&config)?
        .replace("head -c 33", &format!("{}{}", command.display(), arg));
    fs::write(config, text)?;
    home.open().await
}

async fn wait_for(file: &Path) -> Result<()> {
    timeout(LIMIT, async {
        while !file.exists() {
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .context("The summary command did not start")
}

#[tokio::test]
async fn literal_prompt_saved_branch_and_concurrent_submit_survive_restart() -> Result<()> {
    let mut d = setup(
        r#"
[ "$#" = 1 ]
printf '%s' "$1" > "$SATURN_HOME/received"
printf 'called\n' >> "$SATURN_HOME/calls"
printf '### Decisions\n\nDenmarkfruit\n'
"#,
        true,
    )
    .await?;
    let prompt = r#"Danish ø ' $HOME $(touch hidden-file) `touch hidden-file` " // _Summarizing…_"#;
    let original = d.chat(prompt).await?;
    let reply = d.answer(&original, "echo: Danish").await?;
    let message = rows(&reply["items"]).last().unwrap()["id"].clone();
    let fork = d
        .call(
            "chat.branch",
            json!({"id":original,"message":message,"before":false}),
        )
        .await?;
    let id = fork["id"].clone();
    assert!(fork["ref"].is_null());
    let preview = d
        .call("sessions.settle", json!({"id":id,"dryRun":true}))
        .await?;
    let path = Path::new(string(&preview["path"]));
    assert!(!path.exists() && !d.home.path().join("calls").exists());
    assert_eq!(d.session(&id).await?["archived"], false);
    let mut events = d.events("session.settled");
    let note = format!("Manual note contains {PENDING} and a literal $1.");
    let input = json!({"id":id, "notes":note});
    let (a, b) = tokio::join!(
        d.call("sessions.settle", input.clone()),
        d.call("sessions.settle", input)
    );
    let (result, error) = if a.is_ok() {
        (a?, b.unwrap_err())
    } else {
        (b?, a.unwrap_err())
    };
    assert!(error.to_string().contains("already settled"), "{error}");
    assert_eq!(result["path"], preview["path"]);
    assert_eq!(result["session"]["archived"], true);
    assert_eq!(result["session"]["summaryPath"], result["path"]);
    assert!(result["session"]["settledAt"].is_number());
    let complete = events.next(|e| e["id"] == id).await?;
    assert_eq!(complete["summarized"], true, "{complete}");
    assert!(complete["error"].is_null());
    let md = fs::read_to_string(path)?;
    assert!(md.contains(&format!(
        "## Summary\n\n{note}\n\n### Decisions\n\nDenmarkfruit"
    )));
    assert!(md.contains(&format!("> {prompt}\n\necho: {prompt}")));
    assert!(fs::read_to_string(d.home.path().join("received"))?.contains(prompt));
    assert_eq!(fs::read_to_string(d.home.path().join("calls"))?, "called\n");
    assert!(!d.home.repo.join("hidden-file").exists());
    d.restart().await?;
    let hits = d
        .call(
            "sessions.search",
            json!({"query":"Denmarkfruit","settledOnly":true}),
        )
        .await?;
    assert_eq!(rows(&hits).len(), 1);
    assert_eq!(hits[0]["session"]["id"], id);
    assert_eq!(hits[0]["session"]["summaryPath"], preview["path"]);
    let restored = d.call("sessions.restart", json!({"id":id})).await?;
    assert_eq!(restored["archived"], false);
    assert_eq!(restored["summaryPath"], preview["path"]);
    assert_eq!(restored["settledAt"], result["session"]["settledAt"]);
    assert_eq!(d.state(&id).await?["items"][0]["text"], prompt);
    assert_eq!(fs::read_to_string(path)?, md);
    d.stop().await
}

const DELAYED: &str = r#"
[ "$#" = 0 ]
cat > "$SATURN_HOME/received"
if mkdir "$SATURN_HOME/first" 2>/dev/null; then
    n=0
    while [ ! -e "$SATURN_HOME/release" ] && [ "$n" -lt 200 ]; do
        sleep 0.05
        n=$((n+1))
    done
    printf 'Oldcranberry\n'
else
    printf 'Newkiwifruit\n'
fi
"#;

#[tokio::test]
async fn reopened_session_gets_an_independent_note_when_old_job_finishes_late() -> Result<()> {
    let d = setup(DELAYED, false).await?;
    let id = d.chat("first history").await?;
    d.answer(&id, "first history").await?;
    let mut events = d.events("session.settled");
    let first = d
        .call(
            "sessions.settle",
            json!({"id":id, "notes":"Keep the first note"}),
        )
        .await?;
    wait_for(&d.home.path().join("first")).await?;
    assert!(fs::read_to_string(d.home.path().join("received"))?.contains("first history"));
    let old = Path::new(string(&first["path"]));
    assert!(fs::read_to_string(old)?.contains(PENDING));
    let restored = d
        .call("sessions.archive", json!({"id":id,"archived":false}))
        .await?;
    assert_eq!(restored["archived"], false);
    let second = d
        .call("sessions.settle", json!({"id":id,"notes":"The new note"}))
        .await?;
    let current = Path::new(string(&second["path"]));
    assert_ne!(old, current);
    let completed = events.next(|e| e["path"] == second["path"]).await?;
    assert_eq!(completed["summarized"], true, "{completed}");
    fs::write(d.home.path().join("release"), "")?;
    let late = events.next(|e| e["path"] == first["path"]).await?;
    assert_eq!(late["summarized"], true, "{late}");
    assert!(fs::read_to_string(old)?.contains("Keep the first note\n\nOldcranberry"));
    assert!(fs::read_to_string(current)?.contains("The new note\n\nNewkiwifruit"));
    let new = d
        .call(
            "sessions.search",
            json!({"query":"Newkiwifruit","settledOnly":true}),
        )
        .await?;
    assert_eq!(new[0]["session"]["summaryPath"], second["path"]);
    let stale = d
        .call("sessions.search", json!({"query":"Oldcranberry"}))
        .await?;
    assert_eq!(stale, json!([]));
    d.stop().await
}

#[tokio::test]
async fn editing_the_wiki_during_a_live_summary_preserves_user_changes() -> Result<()> {
    let d = setup(DELAYED, false).await?;
    let id = d.chat("my notes").await?;
    d.answer(&id, "my notes").await?;
    let mut events = d.events("session.settled");
    let first = d.call("sessions.settle", json!({"id":id})).await?;
    wait_for(&d.home.path().join("first")).await?;
    let path = Path::new(string(&first["path"]));
    let user_edit = format!("Manually finished, with a personal marker {PENDING}");
    fs::write(path, &user_edit)?;
    fs::write(d.home.path().join("release"), "")?;
    let failed = events.next(|e| e["id"] == id).await?;
    assert_eq!(failed["summarized"], false);
    assert!(
        string(&failed["error"]).contains("draft changed"),
        "{failed}"
    );
    assert_eq!(fs::read_to_string(path)?, user_edit);
    d.stop().await
}

#[tokio::test]
async fn aborted_archive_keeps_chat_alive_and_a_failed_command_reports_a_searchable_error()
-> Result<()> {
    let d = setup("printf 'first line\\nApricotfailure\\n' >&2\nexit 3", false).await?;
    let id = d.chat("try again").await?;
    d.answer(&id, "try again").await?;
    let params = json!({"id":id,"notes":"Save even without the agent."});
    let preview = d
        .call("sessions.settle", json!({"id":id,"dryRun":true}))
        .await?;
    let path = Path::new(string(&preview["path"]));
    let db = d.home.path().join("state/saturn.db");
    Connection::open(&db)?.execute_batch(
        "create trigger inject_failure before update on sessions when new.archived=1
         begin select raise(abort,'simulated archive failure'); end;",
    )?;
    d.denied(
        "sessions.settle",
        params.clone(),
        "simulated archive failure",
    )
    .await?;
    assert!(!path.exists());
    assert_eq!(d.session(&id).await?["archived"], false);
    Connection::open(&db)?.execute_batch("drop trigger inject_failure")?;
    d.send(&id, "still alive").await?;
    d.answer(&id, "still alive").await?;
    let mut events = d.events("session.settled");
    let result = d.call("sessions.settle", params).await?;
    let failed = events.next(|e| e["id"] == id).await?;
    assert_eq!(failed["summarized"], false);
    assert_eq!(failed["error"], "Apricotfailure");
    let text = fs::read_to_string(string(&result["path"]))?;
    assert!(text.contains("Save even without the agent.\n\n_Summarizer failed: Apricotfailure_"));
    assert!(text.contains("echo: still alive"));
    let hits = d
        .call(
            "sessions.search",
            json!({"query":"Apricotfailure","settledOnly":true}),
        )
        .await?;
    assert_eq!(hits[0]["session"]["id"], id);
    d.stop().await
}

#[tokio::test]
async fn manual_only_settlement_revokes_workers_and_archives_child_chats() -> Result<()> {
    let home = Home::new("offline").await?;
    let config = home.path().join("config/config.toml");
    let text = fs::read_to_string(&config)?.replace("run = 'head -c 33'", "");
    fs::write(config, text)?;
    let host = home.open().await?;
    let peer = Daemon::new("helper").await?;
    host.hub(true).await?;
    host.link(&peer).await?;
    let id = host.chat("finish local work").await?;
    host.answer(&id, "finish local work").await?;
    let target = json!({"machine":peer.home.name,"projectId":peer.project,"agent":"fake","model":"m","limit":1,"followups":true});
    host.call("workers.configure", json!({"parent":id,"targets":[target]}))
        .await?;
    let child = host
        .call(
            "tasks.start",
            json!({"parent":id,"agent":"fake","prompt":"delegated"}),
        )
        .await?;
    host.answer(&child["id"], "delegated").await?;
    let grandchild = host
        .call(
            "tasks.start",
            json!({"parent":child["id"],"agent":"fake","prompt":"deeper"}),
        )
        .await?;
    host.answer(&grandchild["id"], "deeper").await?;
    let preview = host
        .call("sessions.settle", json!({"id":id,"dryRun":true}))
        .await?;
    assert!(preview["summarizer"].is_null());
    assert_eq!(
        rows(&host.call("workers.list", json!({"parent":id})).await?).len(),
        1
    );
    let mut settled = host.events("session.settled");
    let written = host
        .call(
            "sessions.settle",
            json!({"id":id,"notes":"Handwritten only"}),
        )
        .await?;
    let event = settled.next(|e| e["id"] == id).await?;
    assert_eq!(event["summarized"], false);
    assert!(event["error"].is_null());
    let text = fs::read_to_string(string(&written["path"]))?;
    assert!(text.contains("Handwritten only") && !text.contains(PENDING));
    for sub in [&child, &grandchild] {
        assert_eq!(
            host.call("tasks.get", json!({"id":sub["id"]})).await?["status"],
            "stopped"
        );
        host.denied(
            "tasks.send",
            json!({"id":sub["id"],"text":"not sent"}),
            "archived",
        )
        .await?;
    }
    host.call("sessions.archive", json!({"id":id, "archived":false}))
        .await?;
    assert_eq!(
        host.call("workers.list", json!({"parent":id})).await?,
        json!([])
    );
    host.send(&id, "working again").await?;
    host.answer(&id, "working again").await?;
    host.stop().await?;
    peer.stop().await
}
