//! Exercise production scheduler ticks across real process boundaries. Only
//! the deadline in the private, stopped fixture is advanced. Normal daemon
//! polling, provider selection, prompts, launch and persistence run unchanged.
use super::push::Phone;
use super::*;
use saturn_daemon::util::now;

fn profile(project: &Value, name: &str) -> Value {
    json!({"name":name,"agent":"fake","model":"small","projectId":project,
        "instructions":"Write a short report","memory":"Only use project notes",
        "task":format!("Daily report {name}"),"intervalHours":1})
}

fn bot<'a>(list: &'a Value, id: &Value) -> &'a Value {
    rows(list)
        .iter()
        .find(|row| row["id"] == *id)
        .expect("saved bot")
}

/// Set only the due time. Never edit a live DB, inject a test clock into
/// production, or launch any agent from the test process.
fn due(d: &mut Daemon, ids: &[&Value]) -> Result<()> {
    ensure!(
        d.child.try_wait()?.is_some(),
        "Stop the isolated scheduler first"
    );
    let mut conn = rusqlite::Connection::open_with_flags(
        d.home.path().join("state/saturn.db"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE,
    )?;
    let tx = conn.transaction()?;
    for id in ids {
        let key = format!("bot:{}", string(id));
        let changed=tx.execute(
            "UPDATE kv SET value=json_set(value,'$.nextRun',?1) WHERE key=?2 AND json_extract(value,'$.intervalHours')=1",
            rusqlite::params![now()-60_000,key],
        )?;
        ensure!(changed == 1, "missing scheduled fixture");
    }
    tx.commit()?;
    Ok(())
}

async fn until(d: &Daemon, method: &str, ready: impl Fn(&Value) -> bool) -> Result<Value> {
    timeout(Duration::from_secs(72), async {
        loop {
            let result = d.call(method, json!({})).await?;
            if ready(&result) {
                return Ok(result);
            }
            sleep(Duration::from_millis(250)).await;
        }
    })
    .await
    .with_context(|| format!("Waiting for the daemon scheduler to update {method}"))?
}

async fn package(d: &Daemon, op: &str) -> Result<()> {
    let mut request = json!({"id":"bots","op":op});
    let review = d.call("packages.preview", request.clone()).await?;
    ensure!(review["approval"].is_string());
    request["approval"] = review["approval"].clone();
    d.call("packages.apply", request).await?;
    Ok(())
}

#[tokio::test]
async fn validation_and_manual_run_do_not_advance_the_next_automatic_occurrence() -> Result<()> {
    let d = Daemon::new("desk").await?;
    let mut p = profile(&d.project, "calendar");
    p["intervalHours"] = json!(2);
    d.denied("bots.save", p.clone(), "Invalid schedule").await?;
    p["intervalHours"] = json!(1);
    p["task"] = json!("   ");
    d.denied("bots.save", p.clone(), "schedule needs a task")
        .await?;
    assert_eq!(d.call("bots.list", json!({})).await?, json!([]));
    p["task"] = json!("default");
    let mut saved = d.call("bots.save", p).await?;
    let id = saved["id"].clone();
    let next = saved["nextRun"].clone();
    let session = d
        .call("bots.run", json!({"id":id,"task":"manual only"}))
        .await?;
    d.answer(&session["id"], "manual only").await?;
    let list = d.call("bots.list", json!({})).await?;
    assert_eq!(bot(&list, &id)["nextRun"], next);
    assert_eq!(bot(&list, &id)["task"], "default");
    saved["name"] = json!("Renamed");
    saved = d.call("bots.save", saved).await?;
    assert_eq!(saved["nextRun"], next);
    assert_eq!(saved["threads"], json!([session["id"]]));
    saved["intervalHours"] = json!(0);
    saved = d.call("bots.save", saved).await?;
    assert_eq!(saved["nextRun"], Value::Null);
    d.stop().await
}

#[tokio::test]
async fn scheduled_runs_survive_restarts_and_isolate_offline_peers_expired_phones_and_missing_memory()
-> Result<()> {
    let mut desk = Daemon::new("desk").await?;
    let peer = Daemon::new("peer").await?;
    let wiki = desk.home.path().join("wiki");
    desk.call("wiki.setup", json!({"path":wiki})).await?;
    let link = json!({"path":"handbook.md","text":"old reference","updatedAt":0});
    desk.call("wiki.write", link).await?;
    let first = desk
        .call("bots.save", profile(&desk.project, "alpha"))
        .await?["id"]
        .clone();
    let mut p = profile(&desk.project, "beta");
    p["wikiPage"] = json!("handbook.md");
    let second = desk.call("bots.save", p).await?["id"].clone();
    desk.call("wiki.remove", json!({"path":"handbook.md"}))
        .await?;
    desk.shutdown().await?;
    due(&mut desk, &[&first, &second])?;
    desk.reopen().await?;

    desk.hub(true).await?;
    desk.link(&peer).await?;
    peer.stop().await?;
    desk.wait("hub.environments", json!({}), |items| {
        rows(items)
            .iter()
            .any(|e| e["name"] == "peer" && e["online"] == false)
    })
    .await?;
    // Forwarding to a lost machine cannot fall back to executing locally.
    let send = json!({"name":"peer","method":"compose.start","params":{
        "projectId":desk.project,"agent":"fake","model":"small","prompt":"never execute locally","view":"chat","access":"ask"}});
    assert!(desk.call("hub.call", send).await.is_err());
    assert!(rows(&desk.call("sessions.list", json!({})).await?).is_empty());
    let mut phone = Phone::new(&desk).await?;
    let gone = phone.registration("gone");
    desk.call("push.register", gone.clone()).await?;
    desk.call("push.register", phone.registration("healthy"))
        .await?;

    // Tick one starts only the healthy profile. A missing wiki page records
    // an error, consumes this occurrence and cannot poison other schedules.
    let list = until(&desk, "bots.list", |list| {
        bot(list, &first)["threads"][0].is_string() && bot(list, &second)["lastError"].is_string()
    })
    .await?;
    let a = bot(&list, &first);
    let b = bot(&list, &second);
    ensure!(string(&b["lastError"]).contains("handbook.md"));
    assert!(rows(&b["threads"]).is_empty() && b["lastRun"].is_null());
    let sid = a["threads"][0].clone();
    let next = a["nextRun"].clone();
    for row in [a, b] {
        ensure!(row["nextRun"].as_i64().unwrap() > now() + 3_000_000);
    }
    desk.answer(&sid, "Daily report alpha").await?;
    assert_eq!(phone.next("healthy", "done").await?["session"], sid);
    assert_eq!(rows(&desk.call("sessions.list", json!({})).await?).len(), 1);
    desk.call(
        "wiki.write",
        json!({"path":"handbook.md","text":"restored reference","updatedAt":0}),
    )
    .await?;

    // Tick two is witnessed by a local wiki sync while the bot package is
    // disabled. A pending occurrence must remain dormant across restart.
    let at = (chrono::Local::now() - chrono::Duration::minutes(2))
        .format("%H:%M")
        .to_string();
    desk.call("wiki.setup", json!({"path":wiki,"syncAt":at}))
        .await?;
    package(&desk, "disable").await?;
    desk.shutdown().await?;
    due(&mut desk, &[&second])?;
    desk.reopen().await?;
    assert!(desk.call("bots.list", json!({})).await.is_err());
    let status = until(&desk, "wiki.status", |v| v["sync"]["lastRun"].is_number()).await?;
    assert!(string(&status["sync"]["lastResult"]).contains("committed"));
    assert_eq!(rows(&desk.call("sessions.list", json!({})).await?).len(), 1);
    desk.denied(
        "push.test",
        json!({"endpoint":gone["endpoint"]}),
        "not registered",
    )
    .await?;
    package(&desk, "enable").await?;
    let list = desk.call("bots.list", json!({})).await?;
    assert!(bot(&list, &second)["nextRun"].as_i64().unwrap() < now());
    assert_eq!(bot(&list, &first)["nextRun"], next);
    desk.restart().await?;

    // Tick three picks up exactly the outstanding occurrence with restored
    // memory, clearing the error. The previously claimed slot is not replayed.
    let list = until(&desk, "bots.list", |list| {
        bot(list, &second)["threads"][0].is_string()
    })
    .await?;
    let b = bot(&list, &second);
    ensure!(b["lastError"].is_null());
    ensure!(b["nextRun"].as_i64().unwrap() > now() + 3_000_000);
    let another = b["threads"][0].clone();
    assert_ne!(sid, another);
    let transcript = desk.answer(&another, "restored reference").await?;
    assert_eq!(
        rows(&transcript["items"])
            .iter()
            .filter(|m| m["kind"] == "user")
            .count(),
        1
    );
    assert_eq!(phone.next("healthy", "done").await?["session"], another);
    assert_eq!(bot(&list, &first)["threads"], json!([sid]));
    assert_eq!(bot(&list, &first)["nextRun"], next);
    assert_eq!(rows(&desk.call("sessions.list", json!({})).await?).len(), 2);
    assert_eq!(
        desk.call("wiki.status", json!({})).await?["sync"]["lastRun"],
        status["sync"]["lastRun"]
    );
    desk.stop().await
}
