use super::*;

#[tokio::test]
async fn hub_invitation_grants_shared_issues_and_documents_without_daemon_access() -> Result<()> {
    let admin = Daemon::new("host").await?;
    let member = Daemon::new("guest").await?;
    admin.hub(true).await?;
    let token = admin.call("hub.invite", json!({"name":"Alice"})).await?;
    let denied = SaturnClient::new(&admin.url, Some(string(&token)), false)?;
    assert!(timeout(LIMIT, denied.connect()).await?.is_err());
    denied.close();
    member
        .denied(
            "hub.join",
            json!({"url":"http://example.invalid","token":token}),
            "HTTPS",
        )
        .await?;
    let url = admin.url.replacen("ws://", "http://", 1);
    let joined = member
        .call("hub.join", json!({"url":url,"token":token}))
        .await?;
    assert!(!joined.to_string().contains(string(&token)));
    let issue = issues(&admin, &member).await?;
    documents(&admin, &member, &issue).await?;
    admin.hub(false).await?;
    assert_eq!(admin.call("hub.environments", json!({})).await?, json!([]));
    member
        .denied("hub.issues", json!({"action":"list"}), "401")
        .await?;
    admin.hub(true).await?;
    admin.call("hub.revoke", json!({"name":"Alice"})).await?;
    for method in ["hub.docs", "hub.issues"] {
        member
            .denied(method, json!({"action":"list"}), "401")
            .await?;
    }
    let current = admin
        .call("hub.issues", json!({"action":"thread","issue":issue}))
        .await?;
    assert_eq!(current["issues"][0]["assignee"], "");
    let last = &current["activity"][0];
    assert_eq!(last["version"], 3);
    assert!(last["author"].is_null());
    assert_eq!(last["summary"], "Removed assignee when membership ended");
    assert!(member.call("hub.leave", json!({})).await?["joined"].is_null());
    member.stop().await?;
    admin.stop().await
}

async fn issues(admin: &Daemon, member: &Daemon) -> Result<Value> {
    let created=member.call("hub.issues",json!({"action":"save","issue":{"id":0,"version":0,"title":"Ship it","body":"Details","stage":"ready","labels":["UI"],"assignee":"Alice"}})).await?;
    let issue = &created["issues"][0];
    let id = &issue["id"];
    assert_eq!(created["organization"], "Example");
    assert_eq!(issue["version"], 1);
    let poll = json!({"action":"poll","revision":created["revision"]});
    let fresh = member.call("hub.issues", poll.clone()).await?;
    assert_eq!(fresh["unchanged"], true);
    assert!(rows(&fresh["issues"]).is_empty());
    let note = member
        .call(
            "hub.issues",
            json!({"action":"comment","issue":id,"body":"Ready for review"}),
        )
        .await?;
    assert_eq!(member.call("hub.issues", poll).await?["unchanged"], false);
    assert_eq!(note["comments"][0]["author"], "Alice");
    assert_eq!(note["comments"][0]["body"], "Ready for review");
    admin
        .call(
            "hub.issues",
            json!({"action":"comment","issue":id,"body":"Checking now"}),
        )
        .await?;
    let query = json!({"action":"thread","issue":id});
    let thread = member.call("hub.issues", query.clone()).await?;
    assert_eq!(thread["comments"][0]["author"], "Alice");
    assert!(thread["comments"][1]["author"].is_null());
    assert_eq!(thread["issues"][0]["version"], 1);
    let initial = &thread["activity"][0];
    assert_eq!(initial["summary"], "Created issue");
    assert_eq!(initial["author"], "Alice");
    assert_eq!(initial["version"], 1);
    member
        .denied(
            "hub.issues",
            json!({"action":"comment","issue":id,"body":"  "}),
            "409",
        )
        .await?;
    let mut child = issue.clone();
    child["id"] = json!(0);
    child["version"] = json!(0);
    child["title"] = json!("Child");
    child["parent"] = id.clone();
    child["priority"] = json!("urgent");
    let saved = member
        .call("hub.issues", json!({"action":"save","issue":child}))
        .await?;
    let child = &saved["issues"][0];
    assert_eq!(child["priority"], "urgent");
    for target in [issue, child] {
        let mut cycle = target.clone();
        cycle["parent"] = child["id"].clone();
        admin
            .denied(
                "hub.issues",
                json!({"action":"save","issue":cycle}),
                "Circular",
            )
            .await?;
    }
    let mut updated = issue.clone();
    updated["stage"] = json!("doing");
    admin
        .call("hub.issues", json!({"action":"save","issue":updated}))
        .await?;
    member
        .denied("hub.issues", json!({"action":"save","issue":issue}), "409")
        .await?;
    let refreshed = member.call("hub.issues", query).await?;
    let history = rows(&refreshed["activity"]);
    assert_eq!(history.len(), 2);
    assert_eq!(history[0]["version"], 2);
    assert!(history[0]["author"].is_null());
    assert_eq!(
        history[0]["summary"],
        "Changed status (Ready → In progress)"
    );
    let listing = member.call("hub.issues", json!({"action":"list"})).await?;
    assert!(
        rows(&listing["issues"])
            .iter()
            .any(|entry| entry["id"] == *id && entry["stage"] == "doing")
    );
    Ok(id.clone())
}

async fn documents(admin: &Daemon, member: &Daemon, issue: &Value) -> Result<()> {
    let draft = json!({"id":0,"version":0,"title":"Roadmap","body":"## Deltagerliste","parent":null,"task":issue.to_string()});
    let save = json!({"action":"save","page":draft});
    let local = admin
        .call("board.docs", json!({"project":"alpha","request":save}))
        .await?;
    let beta = admin
        .call(
            "board.docs",
            json!({"project":"beta","request":{"action":"list"}}),
        )
        .await?;
    assert!(rows(&beta["pages"]).is_empty());
    member
        .denied(
            "hub.docs",
            json!({"action":"read","id":local["page"]["id"]}),
            "409",
        )
        .await?;
    assert!(rows(&member.call("hub.docs", json!({"action":"list"})).await?["pages"]).is_empty());
    let shared = member.call("hub.docs", save).await?;
    assert_eq!(shared["history"][0]["author"], "Alice");
    let page = &shared["page"];
    let hits = admin
        .call("hub.docs", json!({"action":"list","query":"deltager"}))
        .await?;
    assert_eq!(hits["pages"][0]["task"], issue.to_string());
    let mut draft = draft;
    draft["parent"] = page["id"].clone();
    let nested = admin
        .call("hub.docs", json!({"action":"save","page":draft}))
        .await?;
    let child = &nested["page"]["id"];
    let mut invalid = page.clone();
    invalid["parent"] = child.clone();
    admin
        .denied("hub.docs", json!({"action":"save","page":invalid}), "nest")
        .await?;
    admin
        .denied(
            "hub.docs",
            json!({"action":"remove","id":page["id"],"version":1}),
            "child",
        )
        .await?;
    invalid["parent"] = local["page"]["id"].clone();
    member
        .denied("hub.docs", json!({"action":"save","page":invalid}), "409")
        .await?;
    let mut updated = page.clone();
    updated["body"] = json!("Next");
    admin
        .call("hub.docs", json!({"action":"save","page":updated}))
        .await?;
    member
        .denied("hub.docs", json!({"action":"save","page":page}), "409")
        .await?;
    let original = member
        .call(
            "hub.docs",
            json!({"action":"read","id":page["id"],"version":1}),
        )
        .await?;
    assert_eq!(rows(&original["history"]).len(), 2);
    assert_eq!(original["page"], *page);
    member
        .call(
            "hub.docs",
            json!({"action":"remove","id":child,"version":1}),
        )
        .await?;
    member
        .denied(
            "hub.docs",
            json!({"action":"read","id":child,"version":1}),
            "409",
        )
        .await?;
    Ok(())
}
