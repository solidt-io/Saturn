use super::mcp::Mcp;
use super::*;

#[tokio::test]
async fn orchestrator_requires_a_new_reply_for_single_use_actions_and_loses_access_on_demotion()
-> Result<()> {
    let hub = Daemon::new("hub").await?;
    let desk = Daemon::new("desk").await?;
    hub.hub(true).await?;
    hub.link(&desk).await?;
    let mut profile = json!({"name":"Boss","model":"m","agent":"fake","instructions":"","memory":"","task":"Hi","intervalHours":0,"orchestrator":false,"projectId":""});
    hub.denied("bots.save", profile.clone(), "instructions")
        .await?;
    profile["instructions"] = json!("Help");
    hub.denied("bots.save", profile.clone(), "Select a project")
        .await?;
    profile["instructions"] = json!("");
    profile["orchestrator"] = json!(true);
    profile["projectId"] = hub.project.clone();
    let mut bot = hub.call("bots.save", profile).await?;
    assert_eq!(bot["projectId"], "");
    let thread = hub.call("bots.run", json!({"id":bot["id"]})).await?;
    let root = &thread["id"];
    assert_eq!(thread["projectId"], "orchestrator");
    assert_eq!(
        thread["cwd"],
        json!(hub.home.path().join("data/orchestrator"))
    );
    let projects = hub.call("projects.list", json!({})).await?;
    assert_eq!(rows(&projects).len(), 1);
    assert_eq!(projects[0]["id"], hub.project);
    let plain = hub.chat("hello").await?;
    hub.answer(&plain, "echo: hello").await?;
    let mut ordinary = Mcp::open(&hub, &plain, "2025-06-18").await?;
    let catalog = ordinary.tools(&[]).await?;
    assert!(
        rows(&catalog)
            .iter()
            .all(|tool| tool["name"] != "sessions_overview")
    );
    hub.denied(
        "orchestrator.overview",
        json!({"parent":plain}),
        "Only an orchestrator",
    )
    .await?;
    ordinary.close().await?;
    let mut boss = Mcp::open(&hub, root, "2025-06-18").await?;
    boss.tools(&["sessions_overview", "session_read", "action_confirm"])
        .await?;
    let chat = desk.chat("use a tool").await?;
    let waiting = desk.approval(&chat).await?;
    let seen = boss.value("sessions_overview", json!({})).await?;
    assert!(rows(&seen["unreachable"]).is_empty());
    assert_eq!(rows(&seen["machines"]).len(), 2);
    let local = &seen["machines"][0];
    let remote = &seen["machines"][1];
    assert_eq!(local["machine"], "hub");
    assert_eq!(rows(&local["sessions"]).len(), 1);
    assert_eq!(local["sessions"][0]["session"], plain);
    assert_eq!(remote["machine"], "desk");
    assert_eq!(remote["sessions"][0]["session"], chat);
    assert_eq!(remote["sessions"][0]["status"], "waiting for the user");
    assert_eq!(remote["sessions"][0]["project"], "demo");
    let at = json!({"machine":"desk","session":chat});
    assert_eq!(
        boss.value("session_read", at).await?["waitsFor"][0],
        waiting
    );
    let mut allow =
        json!({"machine":"desk","session":chat,"approval":waiting["id"],"decision":"allow"});
    let pending = boss.value("session_approve", allow.clone()).await?;
    assert_eq!(pending["will"]["machine"], "desk");
    assert_eq!(pending["will"]["detail"], waiting["detail"]);
    let confirm = json!({"action":pending["action"]});
    assert!(
        boss.denied("action_confirm", confirm.clone())
            .await?
            .contains("not replied")
    );
    assert_eq!(desk.approval(&chat).await?, waiting);
    allow["decision"] = json!("always");
    assert!(
        boss.denied("session_approve", allow)
            .await?
            .contains("once")
    );
    hub.send(root, "yes").await?;
    boss.value("action_confirm", confirm.clone()).await?;
    desk.answer(&chat, "ran it").await?;
    assert!(
        boss.denied("action_confirm", confirm)
            .await?
            .contains("already used")
    );

    let send = boss
        .value(
            "session_send",
            json!({"machine":"desk","session":chat,"text":"a question"}),
        )
        .await?;
    let confirm = json!({"action":send["action"]});
    assert!(
        boss.denied("action_confirm", confirm.clone())
            .await?
            .contains("not replied")
    );
    hub.send(root, "yes").await?;
    boss.value("action_confirm", confirm).await?;
    let asked = desk.approval(&chat).await?;
    assert!(
        rows(&asked["questions"])
            .iter()
            .any(|q| q["secret"] == true)
    );
    let answers =
        json!({"machine":"desk","session":chat,"approval":asked["id"],"answers":{"0":["Red"]}});
    assert!(
        boss.denied("session_answer", answers)
            .await?
            .contains("secret")
    );
    let create=boss.value("session_start",json!({"machine":"desk","project":"Demo","agent":"fake","prompt":"build it","worktree":false})).await?;
    hub.send(root, "yes").await?;
    let started = boss
        .value("action_confirm", json!({"action":create["action"]}))
        .await?;
    let new_thread = desk.session(&started["started"]).await?;
    assert_eq!(new_thread["access"], "ask");
    assert_eq!(new_thread["agent"], "fake");
    assert_eq!(new_thread["view"], "chat");
    assert!(
        boss.denied(
            "session_send",
            json!({"machine":"hub","session":root,"text":"yes"})
        )
        .await?
        .contains("orchestrator")
    );
    bot["instructions"] = json!("Help");
    bot["orchestrator"] = json!(false);
    bot["projectId"] = hub.project.clone();
    hub.call("bots.save", bot).await?;
    assert!(boss.call("sessions_overview", json!({})).await.is_err());
    hub.denied(
        "orchestrator.overview",
        json!({"parent":root}),
        "Only an orchestrator",
    )
    .await?;
    boss.close().await?;
    hub.stop().await?;
    desk.stop().await
}
