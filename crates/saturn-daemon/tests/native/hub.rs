use super::push::Phone;
use super::*;

impl Daemon {
    pub(super) async fn hub(&self, enabled: bool) -> Result<()> {
        self.call(
            "hub.configure",
            json!({"enabled":enabled,"organization":"Example"}),
        )
        .await?;
        Ok(())
    }

    pub(super) async fn link(&self, daemon: &Daemon) -> Result<()> {
        self.link_as(daemon, &daemon.home.name).await
    }

    pub(super) async fn link_as(&self, daemon: &Daemon, alias: &str) -> Result<()> {
        self.call(
            "machines.add",
            json!({"name":alias,"url":daemon.url,"token":daemon.token}),
        )
        .await?;
        self.online(alias).await
    }

    pub(super) async fn online(&self, name: &str) -> Result<()> {
        self.wait("hub.environments", json!({}), |list| {
            rows(list)
                .iter()
                .any(|e| e["name"] == name && e["online"] == true)
        })
        .await?;
        Ok(())
    }

    async fn via(&self, method: &str, params: Value) -> Result<Value> {
        self.call(
            "hub.call",
            json!({"name":"desk","method":method,"params":params}),
        )
        .await
        .with_context(|| format!("Hub call to {method}"))
    }

    async fn unavailable(&self, method: &str, params: Value) -> Result<()> {
        self.denied(
            "hub.call",
            json!({"name":"desk","method":method,"params":params}),
            "unavailable",
        )
        .await
    }
}

#[tokio::test]
async fn phone_routes_scope_tasks_design_usage_and_settings_to_the_selected_machine() -> Result<()>
{
    let host = Daemon::new("host").await?;
    let worker = Daemon::new("desk").await?;
    assert_eq!(
        host.call("hub.settings", json!({})).await?["enabled"],
        false
    );
    host.hub(true).await?;
    assert_eq!(host.call("hub.environments", json!({})).await?, json!([]));
    host.link(&worker).await?;
    assert_eq!(
        host.call("hub.environments", json!({})).await?,
        json!([{"name":"desk","online":true}])
    );
    assert_eq!(
        host.via("hello", json!({})).await?,
        worker.call("hello", json!({})).await?
    );
    let task = host
        .via(
            "board.create",
            json!({"project":worker.project,"title":"Phone","module":"UI"}),
        )
        .await?;
    let updated = host
        .via("board.update", json!({"ref":task["ref"],"status":"doing"}))
        .await?;
    assert_eq!(updated["module"], "UI");
    assert_eq!(updated["status"], "doing");
    assert_eq!(
        host.via("board.list", json!({})).await?[0]["ref"],
        task["ref"]
    );
    assert!(rows(&host.call("board.list", json!({})).await?).is_empty());
    host.unavailable("board.remove", json!({"ref":task["ref"]}))
        .await?;
    for method in [
        "forge.workspace",
        "machines.list",
        "hub.call",
        "push.missed",
        "chat.cached",
    ] {
        host.unavailable(method, json!({})).await?;
    }
    let mut changes = host.events("hub.event");
    worker
        .call("app.set", json!({"patch":{"chat_width":"wide"}}))
        .await?;
    changes
        .next(|e| e["name"] == "desk" && e["event"] == "app.changed")
        .await?;
    assert_eq!(host.via("app.get", json!({})).await?["chat_width"], "wide");
    assert!(
        host.via("usage.spend", json!({"since":0}))
            .await?
            .is_array()
    );
    assert!(host.via("usage.get", json!({"refresh":false})).await?["plans"].is_array());
    let board=host.call("hub.issues",json!({"action":"save","issue":{"id":0,"version":0,"title":"Phone ticket","body":"","stage":"ready","labels":["mobile"],"assignee":"","priority":"high"}})).await?;
    let mut issue = board["issues"][0].clone();
    host.call(
        "hub.issues",
        json!({"action":"comment","issue":issue["id"],"body":"Reviewed from mobile"}),
    )
    .await?;
    issue["stage"] = json!("doing");
    let board = host
        .call("hub.issues", json!({"action":"save","issue":issue}))
        .await?;
    assert_eq!(board["issues"][0]["stage"], "doing");
    let target = json!({"projectId":worker.project});
    let strokes = json!([[[80, 50], [150, 70]]]);
    host.via(
        "design.save",
        json!({"projectId":worker.project,"version":0,"strokes":strokes}),
    )
    .await?;
    assert_eq!(
        worker.call("design.read", target.clone()).await?["strokes"],
        strokes
    );
    host.hub(false).await?;
    host.unavailable("hello", json!({})).await?;
    host.hub(true).await?;
    host.online("desk").await?;
    let thread = host
        .call("hub.issues", json!({"action":"thread","issue":issue["id"]}))
        .await?;
    assert_eq!(thread["comments"][0]["body"], "Reviewed from mobile");
    assert_eq!(host.via("design.read", target.clone()).await?["version"], 1);
    let changed =
        json!({"projectId":worker.project,"version":1,"purposes":{"submit":"Save changes"}});
    let note = host.via("design.save", changed.clone()).await?;
    assert_eq!(note["strokes"], strokes);
    assert_eq!(note["version"], 2);
    assert!(
        host.via(
            "design.read",
            json!({"projectId":worker.project,"version":2})
        )
        .await?
        .is_null()
    );
    let stale = host.via("design.save", changed).await.unwrap_err();
    assert!(format!("{stale:#}").contains("changed"));
    assert_eq!(
        host.via("design.read", target.clone()).await?["purposes"]["submit"],
        "Save changes"
    );
    assert_eq!(
        host.via("design.history", target.clone()).await?,
        json!([1])
    );
    assert_eq!(
        host.via(
            "design.read",
            json!({"projectId":worker.project,"revision":1})
        )
        .await?["strokes"],
        strokes
    );
    let session = worker.chat("review design").await?;
    let css = "button { color: red }";
    let proposal = worker
        .call(
            "design.propose",
            json!({"session":session,"version":2,"css":css}),
        )
        .await?;
    let selection = json!({"projectId":worker.project,"proposal":proposal});
    assert_eq!(
        host.via("design.proposals", target).await?,
        json!([{"id":proposal,"session":session,"version":2}])
    );
    assert_eq!(
        host.via("design.preview", selection.clone()).await?["css"],
        css
    );
    assert_eq!(host.via("design.dismiss", selection).await?, true);
    host.unavailable(
        "design.propose",
        json!({"session":session,"version":2,"css":"no"}),
    )
    .await?;
    host.stop().await?;
    worker.stop().await
}

async fn relayed(phone: &mut Phone, id: &Value, kind: &str) -> Result<Value> {
    let note = phone.next("phone", kind).await?;
    assert_eq!(note["environment"], "desk");
    assert_eq!(note["session"], *id);
    Ok(note)
}

#[tokio::test]
async fn notifications_replay_once_history_is_opt_in_and_disabling_it_forgets_transcripts()
-> Result<()> {
    let host = Daemon::new("host").await?;
    let mut worker = Daemon::new("desk").await?;
    host.hub(true).await?;
    let mut phone = Phone::new(&host).await?;
    let mut relay = phone.registration("phone");
    relay["relay"] = json!(true);
    host.call("push.register", relay).await?;
    host.call("push.register", phone.registration("legacy"))
        .await?;
    host.link(&worker).await?;
    assert_eq!(host.call("hub.historySetting", json!({})).await?, false);
    host.call("hub.historySetting", json!({"enabled":true}))
        .await?;
    let chat=host.via("compose.start",json!({"projectId":worker.project,"agent":"fake","model":"m","prompt":"check the build","view":"chat","access":"ask"})).await?;
    let id = &chat["id"];
    let key = json!({"name":"desk","session":id});
    host.wait("hub.history.list", json!({"name":"desk"}), |list| {
        !rows(list).is_empty()
    })
    .await?;
    assert_eq!(
        relayed(&mut phone, id, "done").await?["body"],
        "echo: check the build"
    );
    assert_eq!(
        host.via("chat.get", json!({"id":id})).await?["suggestions"],
        false
    );
    assert_eq!(
        host.via("chat.suggestions", json!({"id":id,"enabled":true}))
            .await?,
        true
    );
    host.via("chat.send", json!({"id":id,"text":"use a tool"}))
        .await?;
    relayed(&mut phone, id, "approval").await?;
    let approval = worker.approval(id).await?;
    host.via(
        "chat.approve",
        json!({"id":id,"approval":approval["id"],"decision":"allow"}),
    )
    .await?;
    relayed(&mut phone, id, "dismiss").await?;
    assert_eq!(relayed(&mut phone, id, "done").await?["body"], "ran it");
    host.wait("hub.history.read", key.clone(), |record| {
        rows(&record["items"]).len() >= 4
    })
    .await?;
    worker
        .wait("chat.get", json!({"id":id}), |state| {
            state["suggestion"].is_string()
        })
        .await?;
    let suggestions = host.via("chat.get", json!({"id":id})).await?;
    assert_eq!(suggestions["suggestions"], true);
    assert_eq!(suggestions["suggestion"], "Run the tests");
    assert_eq!(
        host.via("chat.suggestions", json!({"id":id,"enabled":false}))
            .await?,
        false
    );
    phone.quiet().await?;
    host.hub(false).await?;
    worker.send(id, "while disconnected").await?;
    worker.answer(id, "echo: while disconnected").await?;
    host.hub(true).await?;
    host.wait("hub.history.read", key.clone(), |record| {
        rows(&record["items"]).len() >= 6
    })
    .await?;
    let missed = relayed(&mut phone, id, "done").await?;
    assert_eq!(missed["title"], "Saturn");
    assert_eq!(missed["body"], "A chat finished a turn.");
    host.hub(false).await?;
    host.hub(true).await?;
    host.online("desk").await?;
    phone.quiet().await?;
    worker.shutdown().await?;
    let saved = host.call("hub.history.read", key.clone()).await?;
    assert_eq!(
        chat::texts(&saved),
        [
            "check the build",
            "echo: check the build",
            "use a tool",
            "ran it",
            "while disconnected",
            "echo: while disconnected"
        ]
    );
    host.call(
        "hub.history.exclude",
        json!({"name":"desk","session":id,"excluded":true}),
    )
    .await?;
    host.denied("hub.history.read", key.clone(), "No saved transcript")
        .await?;
    assert_eq!(
        host.call("hub.history.list", json!({"name":"desk"}))
            .await?,
        json!([])
    );
    assert_eq!(
        host.call(
            "hub.history.list",
            json!({"name":"desk","includeExcluded":true})
        )
        .await?,
        json!([{"id":id,"title":"","at":0,"excluded":true}])
    );
    host.call("hub.historySetting", json!({"enabled":false}))
        .await?;
    assert_eq!(
        host.call("hub.history.list", json!({"name":"desk"}))
            .await?,
        json!([])
    );

    // Reconnect as a new environment without opening the chat. The saved
    // provider transcript is now the sole source of any history.
    worker.reopen().await?;
    host.link_as(&worker, "cold").await?;
    host.denied(
        "hub.historySaved",
        json!({"enabled":true}),
        "Enable private history",
    )
    .await?;
    host.call("hub.historySetting", json!({"enabled":true}))
        .await?;
    assert_eq!(host.call("hub.historySaved", json!({})).await?, false);
    host.unavailable("chat.cached", json!({"id":id,"includeSaved":true}))
        .await?;
    let cold = json!({"name":"cold"});
    assert_eq!(
        host.call("hub.history.list", cold.clone()).await?,
        json!([])
    );
    host.call("hub.historySaved", json!({"enabled":true}))
        .await?;
    host.wait("hub.history.list", cold.clone(), |list| {
        !rows(list).is_empty()
    })
    .await?;
    let record = host
        .call("hub.history.read", json!({"name":"cold","session":id}))
        .await?;
    assert_eq!(
        chat::texts(&record).last().unwrap(),
        "echo: while disconnected"
    );
    assert!(
        rows(&record["items"])
            .iter()
            .all(|i| i["kind"] == "user" || i["kind"] == "assistant")
    );
    assert_eq!(worker.call("chat.statuses", json!({})).await?, json!([]));
    host.call("hub.historySetting", json!({"enabled":false}))
        .await?;
    assert_eq!(host.call("hub.historySaved", json!({})).await?, false);
    assert_eq!(host.call("hub.history.list", cold).await?, json!([]));
    host.stop().await?;
    worker.stop().await
}
