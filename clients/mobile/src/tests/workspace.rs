use super::*;
use crate::tools::{Kind, Screen};
use std::sync::atomic::{AtomicUsize, Ordering};

async fn server() -> Fake {
    let wire: Value = serde_json::from_str(WIRE).unwrap();
    let review = AtomicUsize::new(0);
    Fake::start("fixture",move|method,p|{
        let task=json!({"ref":"SAT-6","projectId":"p","title":"Ship the app","updatedAt":10,"body":"Existing","status":"ready","labels":["rust"],"priority":"high"});
        let issue=json!({"id":4,"version":3,"title":"Shared ticket","body":"A draft","labels":["design"],"stage":"ready","assignee":"team","priority":"normal"});
        match method{
            "hello"=>Reply::ok(wire["hello"].clone()),
            "sessions.list"=>Reply::ok(wire["sessions"].clone()),
            "projects.list"=>Reply::ok(wire["projects"].clone()),
            "agents.list"=>Reply::ok(json!([{"name":"agent","chat":"claude","installed":true}])),
            "app.get"=>Reply::ok(json!({})),
            "hub.environments" | "chat.statuses"=>Reply::ok(json!([])),
            "hub.settings"=>Reply::ok(json!({"joined":"https://hub.example","enabled":false})),
            "hub.issues"=>{
                assert_eq!(p["expectedHub"],"https://hub.example");
                Reply::ok(match p["action"].as_str().unwrap(){
                    "list"|"save"=>json!({"organization":"Saturn","issues":[issue],"members":["team"]}),
                    "thread"|"comment"=>json!({"comments":[{"author":"A","body":"First comment"}],"activity":[{"summary":"Assigned"}]}),
                    _=>panic!("Unknown Hub method")
                })
            }
            "board.list"=>Reply::ok(json!([task])),
            "board.get"=>{
                let mut changed=task;
                changed["updatedAt"]=json!(11);
                Reply::ok(changed)
            }
            "board.create"=>Reply::ok(task),
            "projects.create"=>Reply::ok(json!({"id":"p","name":"Saturn"})),
            "forge.get"=>Reply::ok(json!({"items":[{"kind":"review","title":"A change","repo":"lab/app","number":8,"forge":"github"}]})),
            "forge.detail"=>Reply::ok(json!({"head":if review.fetch_add(1,Ordering::Relaxed)==0{"rev-one"}else{"rev-two"},"commits":[{"message":"Commit text"}],"comments":[{"author":"user","body":"Please check"}],"reviewers":[]})),
            "forge.patch"=>Reply::ok(json!("diff --git a/lib.rs b/lib.rs\n@@ -8,1 +8,1 @@\n-old\n+new\n")),
            "forge.reviewerCandidates"=>Reply::ok(json!({"candidates":[{"login":"sam","team":false}]})),
            "forge.approve"|"forge.setReviewers"=>Reply::ok(Value::Null),
            "usage.get"=>Reply::ok(json!({"plans":[
               {"label":"Plus","providerSnapshot":true,"windows":[{"used":24,"label":"Weekly"},{"used":98,"label":"old","resetsAt":1}]},
               {"label":"Basic","overageEnabled":true,"windows":[{"label":"Week","used":103}]},
               {"label":"Other","error":"Credentials expired","windows":[]}
            ]})),
            "usage.spend"=>Reply::ok(json!([{"agent":"agent","model":"small","turns":2,"input":40,"output":2,"cacheRead":10,"cost":2.5}])),
            "sessions.search"=>Reply::ok(json!([{"session":{"title":"Completed","projectId":"p","id":"old","branch":"topic","settledAt":1,"summaryPath":"/saved/old.md"}}])),
            "compose.start"=>Reply::ok(wire["sessions"][0].clone()),
            "bots.list"=>Reply::ok(json!([{"name":"Demo","id":"bot","task":"Run tests","projectId":"p","agent":"agent","instructions":"Test"}])),
            "bots.save"|"bots.delete"=>Reply::ok(json!(true)),
            "bots.run"=>Reply::ok(json!({"id":"chat"})),
            "chat.get"=>Reply::ok(wire["answer"]["result"].clone()),
            _=>Reply::err("missing route")
        }
    }).await
}

fn navigate(rt: &mut Runtime<State>, screen: Screen) {
    rt.update(move |s, _| s.navigate(screen));
    frame(rt);
}

async fn loaded(rt: &mut Runtime<State>) {
    wait(rt, "workspace response", |rt| rt.state.tools.job.is_none()).await;
}

#[tokio::test]
async fn phone_boards_keep_conflicts_local_and_bind_shared_edits_to_the_hub() {
    let fake = server().await;
    let mut rt = paired(&fake).await;
    tap(&mut rt, "workspace");
    tap(&mut rt, "go-tasks");
    loaded(&mut rt).await;
    tap(&mut rt, "board-item-0");
    assert!(rt.find("field-title").is_some());
    rt.update(|s, _| {
        s.tools
            .form
            .as_mut()
            .unwrap()
            .set("title", "Changed on phone");
        s.save_form(false);
    });
    loaded(&mut rt).await;
    assert!(rt.state.tools.error.as_ref().unwrap().contains("changed"));
    assert!(!fake.methods().iter().any(|m| m == "board.update"));
    tap(&mut rt, "back");
    tap(&mut rt, "tool-cancel");
    assert_eq!(
        rt.state.tools.form.as_ref().unwrap().get("title"),
        "Changed on phone"
    );
    tap(&mut rt, "back");
    tap(&mut rt, "tool-confirm");
    tap(&mut rt, "board-new");
    rt.update(|s, _| {
        let form = s.tools.form.as_mut().unwrap();
        form.set("title", "Hvad sker der?");
        form.set("labels", " rust, rust, mobile  ");
        form.set("subtasks", "Write code\nTest the UI");
        s.save_form(false);
    });
    loaded(&mut rt).await;
    let params = fake
        .calls()
        .into_iter()
        .find(|(m, _)| m == "board.create")
        .unwrap()
        .1;
    assert_eq!(params["project"], "p");
    assert_eq!(params["labels"], json!(["rust", "mobile"]));
    assert_eq!(params["subtasks"].as_array().unwrap().len(), 2);
    navigate(&mut rt, Screen::Issues);
    loaded(&mut rt).await;
    rt.set_viewport((834., 1112.), 1.);
    frame(&mut rt);
    tap(&mut rt, "board-item-0");
    loaded(&mut rt).await;
    assert!(rt.a11y_json().contains("First comment"));
    rt.update(|s, _| {
        s.tools.form.as_mut().unwrap().set("comment", "Test");
        s.issue_thread(true);
    });
    loaded(&mut rt).await;
    rt.update(|s, _| {
        s.tools.form.as_mut().unwrap().set("title", "Updated");
        s.save_form(false);
    });
    loaded(&mut rt).await;
    assert!(fake.calls().iter().any(|(m, p)| m == "hub.issues"
        && p["action"] == "save"
        && p["issue"]["version"] == 3
        && p["issue"]["title"] == "Updated"));
}

#[tokio::test]
async fn approval_requires_a_current_revision_and_reviewer_changes_need_confirmation() {
    let fake = server().await;
    let mut rt = paired(&fake).await;
    tap(&mut rt, "workspace");
    tap(&mut rt, "go-reviews");
    loaded(&mut rt).await;
    tap(&mut rt, "pull-1");
    loaded(&mut rt).await;
    tap(&mut rt, "review-tab-1");
    assert!(rt.a11y_json().contains("+new"));
    tap(&mut rt, "review-tab-0");
    tap(&mut rt, "pull-approve");
    assert!(!fake.methods().iter().any(|m| m == "forge.approve"));
    tap(&mut rt, "tool-confirm");
    loaded(&mut rt).await;
    assert!(rt.state.tools.error.as_ref().unwrap().contains("changed"));
    assert!(!fake.methods().iter().any(|m| m == "forge.approve"));
    tap(&mut rt, "workspace-reload");
    loaded(&mut rt).await;
    tap(&mut rt, "pull-approve");
    tap(&mut rt, "tool-confirm");
    loaded(&mut rt).await;
    assert_eq!(
        fake.methods()
            .iter()
            .filter(|m| *m == "forge.approve")
            .count(),
        1
    );
    rt.set_viewport((902., 850.), 1.);
    frame(&mut rt);
    tap(&mut rt, "review-tab-4");
    loaded(&mut rt).await;
    tap(&mut rt, "reviewer-1");
    tap(&mut rt, "tool-cancel");
    assert!(!fake.methods().iter().any(|m| m == "forge.setReviewers"));
    tap(&mut rt, "reviewer-1");
    tap(&mut rt, "tool-confirm");
    loaded(&mut rt).await;
    assert!(fake.calls().iter().any(|(m, p)| m == "forge.setReviewers"
        && p["reviewers"][0]["login"] == "sam"
        && p["requested"] == true));
}

#[tokio::test]
async fn settings_usage_bots_and_continue_from_a_summary() {
    let fake = server().await;
    let mut rt = paired(&fake).await;
    tap(&mut rt, "workspace");
    navigate(&mut rt, Screen::Settings);
    tap(&mut rt, "theme-light");
    tap(&mut rt, "language-da");
    assert_eq!(rt.state.saved.preferences.theme, "light");
    assert_eq!(rt.state.saved.preferences.language, "da");
    navigate(&mut rt, Screen::Usage);
    loaded(&mut rt).await;
    let detail = rt.a11y_json();
    for phrase in [
        "52 tokens",
        "Pay-as-you-go unknown",
        "Weekly · 24% used · 76% left",
        "Window expired",
        "Extra usage may be billed",
        "103% used · 0% left",
        "Credentials expired",
    ] {
        assert!(detail.contains(phrase), "{phrase}");
    }
    assert!(!detail.contains("98% used"));
    tap(&mut rt, "period-30");
    loaded(&mut rt).await;
    assert!(
        fake.calls()
            .iter()
            .any(|(m, p)| m == "usage.spend" && p["since"] == crate::tools::sessions::period(30))
    );
    navigate(&mut rt, Screen::Bots);
    loaded(&mut rt).await;
    tap(&mut rt, "bot-edit-0");
    rt.update(|s, _| {
        let form = s.tools.form.as_mut().unwrap();
        assert_eq!(form.kind, Kind::Bot);
        form.set("schedule", "24");
        s.save_form(false);
    });
    loaded(&mut rt).await;
    assert!(
        fake.calls()
            .iter()
            .any(|(m, p)| m == "bots.save" && p["intervalHours"] == 24)
    );
    navigate(&mut rt, Screen::Settled);
    loaded(&mut rt).await;
    tap(&mut rt, "continue-1");
    assert_eq!(rt.state.page, Page::New);
    assert!(rt.a11y_json().contains("Summary attached"));
    rt.update(|s, _| s.create());
    wait(&mut rt, "new chat", |rt| rt.state.page == Page::Chat).await;
    assert!(fake.calls().iter().any(|(m, p)| m == "compose.start"
        && p["attachments"][0]["value"] == "/saved/old.md"
        && p["branch"] == "topic"
        && p["access"] == "ask"));
}

#[tokio::test]
async fn board_events_refresh_only_the_list_and_offline_history_uses_the_direct_hub() {
    let wire: Value = serde_json::from_str(WIRE).unwrap();
    let changes = AtomicUsize::new(0);
    let fake = Fake::start("fixture", move |method, p| match method {
        "hello" => Reply::ok(wire["hello"].clone()),
        "sessions.list" => Reply::ok(wire["sessions"].clone()),
        "projects.list" => Reply::ok(wire["projects"].clone()),
        "agents.list" | "chat.statuses" => Reply::ok(json!([])),
        "hub.environments" => Reply::ok(json!([{"name":"lab","online":false}])),
        "app.get" => Reply::ok(json!({})),
        "board.list" => Reply::ok(json!([{"ref":"SAT-6","projectId":"p","title":format!("Revision {}", changes.load(Ordering::SeqCst)),"updatedAt":10,"body":"Existing","status":"ready","labels":[],"priority":"high"}])),
        "touch" => {
            changes.fetch_add(1, Ordering::SeqCst);
            Reply::ok(Value::Null).event("board.changed",json!({}))
        },
        "hub.history.list" => {
            assert_eq!(p,&json!({"name":"lab","includeExcluded":true}));
            Reply::ok(json!([{"id":"chat","title":"Saved on Hub","at":100}]))
        },
        "hub.history.read" => {
            assert_eq!(p,&json!({"name":"lab","session":"chat"}));
            Reply::ok(json!({"at":100,"items":[{"kind":"assistant","text":"Read only reply"}]}))
        },
        "hub.history.exclude" => Reply::ok(Value::Null),
        _ => Reply::err("missing route"),
    }).await;
    let mut rt = paired(&fake).await;
    let client = rt.state.clients.values().next().unwrap().clone();
    tap(&mut rt, "workspace");
    tap(&mut rt, "go-tasks");
    loaded(&mut rt).await;
    assert!(rt.a11y_json().contains("Revision 0"));
    client
        .request(&client.direct(), "touch", json!({}))
        .await
        .unwrap();
    wait(&mut rt, "visible board update", |rt| {
        rt.a11y_json().contains("Revision 1")
    })
    .await;
    tap(&mut rt, "board-item-0");
    rt.update(|s, _| s.tools.form.as_mut().unwrap().set("title", "Unsaved"));
    let old = rt.state.current().unwrap().board_revision;
    client
        .request(&client.direct(), "touch", json!({}))
        .await
        .unwrap();
    wait(&mut rt, "board invalidation", |rt| {
        rt.state.current().unwrap().board_revision != old
    })
    .await;
    assert_eq!(
        rt.state.tools.form.as_ref().unwrap().get("title"),
        "Unsaved"
    );
    assert_eq!(
        fake.methods().iter().filter(|m| *m == "board.list").count(),
        2
    );

    let remote = client.via("lab");
    rt.update(move |s, _| {
        s.switch(remote);
        s.workspace();
        s.navigate(Screen::History);
    });
    loaded(&mut rt).await;
    assert!(rt.a11y_json().contains("Saved on Hub"));
    tap(&mut rt, "history-1");
    loaded(&mut rt).await;
    assert!(rt.a11y_json().contains("Read only reply"));
    tap(&mut rt, "history-remove");
    assert!(!fake.methods().iter().any(|m| m == "hub.history.exclude"));
    tap(&mut rt, "tool-confirm");
    loaded(&mut rt).await;
    assert!(fake.calls().iter().any(|(m, p)| m == "hub.history.exclude"
        && p == &json!({"name":"lab","session":"chat","excluded":true})));
    assert!(!fake.methods().iter().any(|m| m == "hub.call"));
}
