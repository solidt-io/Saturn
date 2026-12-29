use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use crate::{
    testing::{Fake, Reply},
    *,
};
use serde_json::{Value, json};
use tokio::time::{sleep, timeout};

fn fixture() -> Value {
    serde_json::from_str(include_str!("../fixtures/protocol-v1.json")).unwrap()
}

fn base(f: &Value, method: &str) -> Reply {
    match method {
        "hello" => Reply::ok(f["hello"].clone()),
        "sessions.list" => Reply::ok(f["sessions"].clone()),
        "projects.list" => Reply::ok(f["projects"].clone()),
        "hub.environments" | "chat.statuses" | "agents.list" => Reply::ok(json!([])),
        "app.get" => Reply::ok(json!({})),
        "chat.get" => Reply::ok(f["answer"]["result"].clone()),
        "pty.attach" => Reply::ok(f["terminal"].clone()),
        "pty.input" | "pty.resize" | "pty.detach" | "chat.send" => Reply::ok(Value::Null),
        _ => Reply::err("unsupported method"),
    }
}

fn client(fake: &Fake, reconnect: bool) -> Workspace {
    Workspace::new("saved machine", &fake.url(), Some("secret"), reconnect).unwrap()
}

async fn wait(client: &Workspace, until: impl Fn() -> bool) {
    let mut watch = client.subscribe();
    timeout(Duration::from_secs(5), async {
        while !until() {
            watch.changed().await.unwrap();
        }
    })
    .await
    .expect("timed out waiting for workspace state");
}

fn stream(mut reply: Reply, f: &Value, remote: bool) -> Reply {
    for frame in f["stream"].as_array().unwrap() {
        reply = if remote {
            reply.event(
                "hub.event",
                json!({"name":"remote","event":frame["event"],"data":frame["data"]}),
            )
        } else {
            reply.event(frame["event"].as_str().unwrap(), frame["data"].clone())
        };
    }
    reply
}

#[tokio::test]
async fn visible_board_and_project_revisions_are_per_machine() {
    let f = fixture();
    let fake = Fake::start("secret", move |method, params| match method {
        "hub.environments" => Reply::ok(json!([f["environment"]])),
        "hub.call" => base(&f, params["method"].as_str().unwrap()),
        "changed" => Reply::ok(Value::Null)
            .event(
                "hub.event",
                json!({"name":"remote","event":"board.changed","data":{"projectId":"p"}}),
            )
            .event("project.changed", json!({"id":"p","name":"Edited"})),
        _ => base(&f, method),
    })
    .await;
    let ui = client(&fake, false);
    ui.connect().await.unwrap();
    let local = ui.direct();
    let remote = ui.via("remote");
    ui.wait_ready(&remote).await.unwrap();
    let revisions = |machine| {
        let state = ui.state(machine).unwrap();
        (state.project_revision, state.board_revision)
    };
    let (here, there) = (revisions(&local), revisions(&remote));
    ui.request(&local, "changed", json!({})).await.unwrap();
    wait(&ui, || {
        revisions(&local).0 != here.0 && revisions(&remote).1 != there.1
    })
    .await;
    assert_eq!(revisions(&local).1, here.1);
    assert_eq!(revisions(&remote).0, there.0);
    ui.close();
}

#[tokio::test]
async fn fixture_replays_two_identically_named_sessions_and_approval_only_once() {
    let f = fixture();
    let fake = Fake::start("secret", move |method, params| {
        if method == "hub.environments" {
            return Reply::ok(json!([f["environment"]]));
        }
        let remote = method == "hub.call";
        let action = if remote {
            params["method"].as_str().unwrap()
        } else {
            method
        };
        match action {
            "chat.get" => stream(base(&f, action), &f, remote),
            "different" => Reply::ok(Value::Null).event("hub.event", f["relay"]["data"].clone()),
            "chat.approve" if remote => Reply::ok(Value::Null).delay(30).event(
                "hub.event",
                json!({"name":"remote","event":"chat.status","data":f["approved"]}),
            ),
            "machines.list" if remote => {
                Reply::err(f["error"]["error"]["message"].as_str().unwrap())
            }
            _ => base(&f, action),
        }
    })
    .await;
    let ui = client(&fake, false);
    ui.connect().await.unwrap();
    let here = ui.direct().session("chat");
    let there = ui.via("remote").session("chat");
    ui.wait_ready(&there.machine).await.unwrap();
    assert_eq!(ui.snapshot().len(), 2);
    assert_ne!(here, there);
    assert!(
        ui.state(&here.machine)
            .unwrap()
            .hello
            .unwrap()
            .supports("future", 2)
    );
    ui.open_chat(&here).await.unwrap();
    ui.open_chat(&there).await.unwrap();
    wait(&ui, || {
        ui.pending(&here).len() == 1 && ui.pending(&there).len() == 1
    })
    .await;
    assert_eq!(ui.chat(&here), ui.chat(&there));
    assert_eq!(ui.chat(&here).unwrap().items[2].content(), "passed");
    ui.request(&here.machine, "different", json!({}))
        .await
        .unwrap();
    wait(&ui, || {
        ui.chat(&there).unwrap().items[1]
            .content()
            .ends_with("maskine")
    })
    .await;
    assert_eq!(
        ui.chat(&here).unwrap().items[1].content(),
        "Ændrer filen 🪐"
    );
    let pending = ui.pending(&there).pop().unwrap();
    let (a, b) = tokio::join!(
        ui.approve(&pending, Decision::Allow),
        ui.approve(&pending, Decision::Allow)
    );
    assert!(matches!(
        (a, b),
        (Ok(()), Err(ClientError::Busy)) | (Err(ClientError::Busy), Ok(()))
    ));
    wait(&ui, || !ui.chat(&there).unwrap().busy).await;
    assert_eq!(
        ui.approve(&pending, Decision::Deny).await,
        Err(ClientError::Stale)
    );
    assert_eq!(ui.pending(&here).len(), 1);
    let delivered: Vec<_> = fake
        .calls()
        .into_iter()
        .filter(|(m, p)| m == "hub.call" && p["method"] == "chat.approve")
        .collect();
    assert_eq!(delivered.len(), 1);
    assert_eq!(
        delivered[0].1,
        json!({"name":"remote","method":"chat.approve","params":{"id":"chat","approval":"a","decision":"allow"}})
    );
    assert!(matches!(
        ui.request(&there.machine, "machines.list", json!({})).await,
        Err(ClientError::Rejected(_))
    ));
    assert!(!fake.methods().iter().any(|m| m == "machines.list"));
    assert!(
        !serde_json::to_string(&ui.snapshot())
            .unwrap()
            .contains("secret")
    );
    ui.close();
}

#[tokio::test]
async fn legacy_peer_missing_optional_apis_and_wrong_versions() {
    let f = fixture();
    let fake = Fake::start("secret", move |m, _| match m {
        "hello" => Reply::ok(f["legacy"].clone()),
        "chat.statuses" | "hub.environments" | "agents.list" | "app.get" => {
            Reply::err("unknown method")
        }
        _ => base(&f, m),
    })
    .await;
    let ui = client(&fake, false);
    ui.connect().await.unwrap();
    let state = ui.state(&ui.direct()).unwrap();
    let hello = state.hello.unwrap();
    assert!(hello.supports("sessions", 1));
    assert!(!hello.supports("packages", 1));
    assert_eq!(
        ui.open_chat(&ui.direct().session("chat"))
            .await
            .unwrap()
            .items[0]
            .content(),
        "Hvad sker der?"
    );
    ui.close();
    let fake = Fake::start("secret", |_, _| {
        Reply::ok(json!({"machine":"old","version":"b","protocol":42}))
    })
    .await;
    let ui = client(&fake, false);
    assert_eq!(ui.connect().await, Err(ClientError::Protocol(42)));
    assert_eq!(fake.methods(), vec!["hello"]);
    assert_eq!(
        ui.state(&ui.direct()).unwrap().connection,
        Connection::Failed
    );
    assert!(
        ui.send(&ui.direct().session("chat"), "wrong protocol")
            .await
            .is_err()
    );
    ui.close();
}

#[tokio::test]
async fn reconnect_rebuilds_subscriptions_without_replaying_writes() {
    let f = fixture();
    let fake = Fake::start("secret", move |m, _| match m {
        "chat.get" => stream(base(&f, m), &f, false),
        "chat.send" => Reply::ok(Value::Null).drop_connection(),
        _ => base(&f, m),
    })
    .await;
    let ui = client(&fake, true);
    ui.connect().await.unwrap();
    let chat = ui.direct().session("chat");
    let shell = ui.direct().session("shell");
    ui.open_chat(&chat).await.unwrap();
    ui.attach(&shell, 80, 24).await.unwrap();
    ui.input(&shell, "printf hello\n").await.unwrap();
    wait(&ui, || !ui.pending(&chat).is_empty()).await;
    let stale = ui.pending(&chat).pop().unwrap();
    ui.set_draft(&chat, "ikke to gange").unwrap();
    assert_eq!(ui.send_draft(&chat).await, Err(ClientError::Uncertain));
    wait(&ui, || {
        !ui.pending(&chat).is_empty()
            && ui.terminal(&shell).is_some_and(|t| t.attached)
            && fake.methods().iter().filter(|m| *m == "hello").count() == 2
    })
    .await;
    assert_eq!(
        ui.approve(&stale, Decision::Allow).await,
        Err(ClientError::Stale)
    );
    assert_eq!(
        ui.drafts(),
        vec![Draft {
            target: chat,
            text: "ikke to gange".into()
        }]
    );
    assert_eq!(ui.terminal(&shell).unwrap().scrollback, "ready\r\n");
    let recovery = &fixture()["recovery"];
    let disconnected = &recovery["disconnectAfter"];
    assert!(
        fake.calls()
            .iter()
            .any(|(method, params)| method == &disconnected["method"]
                && params == &disconnected["params"])
    );
    for (name, count) in recovery["totalRequestsAfterReattach"].as_object().unwrap() {
        assert_eq!(
            fake.methods().iter().filter(|m| *m == name).count() as u64,
            count.as_u64().unwrap(),
            "{name}"
        );
    }
    ui.close();
}

#[tokio::test]
async fn early_terminal_bytes_are_ordered_and_scoped_until_detach() {
    let f = fixture();
    let fake = Fake::start("secret", move |m, p| match m {
        "hub.environments" => Reply::ok(json!([f["environment"]])),
        "hub.call" => base(&f, p["method"].as_str().unwrap()),
        "hub.pty" => match p["method"].as_str().unwrap() {
            "pty.attach" => base(&f, "pty.attach")
                .before(
                    "hub.pty.data",
                    json!({"name":"remote","id":"shell","data":"before "}),
                )
                .event(
                    "hub.pty.data",
                    json!({"name":"remote","id":"shell","data":"after"}),
                ),
            "pty.detach" => Reply::ok(Value::Null).event(
                "hub.pty.data",
                json!({"name":"remote","id":"shell","data":"ignored"}),
            ),
            _ => Reply::ok(Value::Null),
        },
        "pty.attach" => base(&f, m).event("pty.data", f["output"]["data"].clone()),
        _ => base(&f, m),
    })
    .await;
    let ui = client(&fake, false);
    ui.connect().await.unwrap();
    let direct = ui.direct().session("shell");
    let remote = ui.via("remote").session("shell");
    ui.wait_ready(&remote.machine).await.unwrap();
    assert_eq!(ui.input(&remote, "wrong").await, Err(ClientError::Stale));
    ui.attach(&direct, 80, 24).await.unwrap();
    ui.attach(&remote, 90, 27).await.unwrap();
    wait(&ui, || {
        ui.terminal(&remote).unwrap().scrollback.ends_with("after")
    })
    .await;
    assert_eq!(
        ui.terminal(&direct).unwrap().scrollback,
        "ready\r\nlinje æøå\r\n"
    );
    assert_eq!(
        ui.terminal(&remote).unwrap().scrollback,
        "ready\r\nbefore after"
    );
    ui.resize(&remote, 100, 35).await.unwrap();
    ui.input(&remote, "abc").await.unwrap();
    assert_eq!(ui.terminal(&remote).unwrap().cols, 100);
    ui.detach(&remote).await.unwrap();
    assert_eq!(ui.terminal(&remote), None);
    assert!(ui.terminal(&direct).unwrap().attached);
    assert!(fake.calls().iter().any(|(m,p)|m=="hub.pty" &&
        p==&json!({"name":"remote","method":"pty.input","params":{"id":"shell","data":"abc"}})));
    let mut t = Terminal::default();
    t.append(&"æø🌙".repeat(300_000));
    assert!(t.truncated && t.scrollback.len() <= 2 * 1024 * 1024 && t.scrollback.ends_with("æø🌙"));
    ui.close();
}

#[tokio::test]
async fn live_snapshots_win_over_older_replies_and_identical_ids_are_fresh() {
    let f = fixture();
    let fake = Fake::start("secret", move |m, _| match m {
        "sessions.list" => base(&f, m).before("session.removed", json!({"id":"shell"})),
        "projects.list" => base(&f, m).before("project.changed", json!({"id":"p","name":"Edited"})),
        "chat.statuses" => base(&f, m).before("chat.status", f["stream"][5]["data"].clone()),
        "replace" => Reply::ok(Value::Null)
            .event("chat.status", f["approved"].clone())
            .event("chat.status", f["stream"][5]["data"].clone()),
        "questions" => Reply::ok(Value::Null).event(
            "chat.status",
            json!({"sessionId":"chat","busy":true,
            "approvals":[{"id":"q","title":"Choose","detail":"input","questions":[
                {"id":"value","header":"Value","question":"Private answer","secret":true}]}]}),
        ),
        "chat.answer" => Reply::ok(Value::Null).event("chat.status", f["approved"].clone()),
        _ => base(&f, m),
    })
    .await;
    let ui = client(&fake, false);
    ui.connect().await.unwrap();
    let chat = ui.direct().session("chat");
    assert_eq!(
        ui.state(&chat.machine).unwrap().projects["p"].name,
        "Edited"
    );
    assert!(
        !ui.state(&chat.machine)
            .unwrap()
            .sessions
            .contains_key("shell")
    );
    let pending = ui.pending(&chat).pop().unwrap();
    ui.request(&chat.machine, "replace", json!({}))
        .await
        .unwrap();
    wait(&ui, || {
        ui.pending(&chat).first().is_some_and(|p| p != &pending)
    })
    .await;
    assert_eq!(
        ui.approve(&pending, Decision::Allow).await,
        Err(ClientError::Stale)
    );
    ui.request(&chat.machine, "questions", json!({}))
        .await
        .unwrap();
    wait(&ui, || {
        ui.pending(&chat)
            .first()
            .is_some_and(|p| p.approval().id == "q")
    })
    .await;
    let q = ui.pending(&chat).pop().unwrap();
    assert!(ui.approve(&q, Decision::Allow).await.is_err());
    ui.answer(&q, &[("value".into(), vec!["private-input".into()])].into())
        .await
        .unwrap();
    assert!(
        fake.calls()
            .iter()
            .any(|(m, p)| m == "chat.answer" && p["secret"] == json!(["value"]))
    );
    assert!(
        !serde_json::to_string(&ui.snapshot())
            .unwrap()
            .contains("private-input")
    );
    ui.close();
}

#[tokio::test]
async fn replaced_environment_rejects_an_old_reply_without_direct_fallback() {
    let f = fixture();
    let fake = Fake::start("secret", move |m, p| match m {
        "hub.environments" => Reply::ok(json!([f["environment"]])),
        "hub.call" if p["method"] == "chat.get" => base(&f, "chat.get").delay(300),
        "hub.call" => base(&f, p["method"].as_str().unwrap()),
        "offline" => {
            Reply::ok(Value::Null).event("hub.connection", json!({"name":"remote","online":false}))
        }
        "remove" => Reply::ok(Value::Null).event("hub.environments", json!([])),
        _ => base(&f, m),
    })
    .await;
    let ui = client(&fake, false);
    ui.connect().await.unwrap();
    let remote = ui.via("remote").session("chat");
    ui.wait_ready(&remote.machine).await.unwrap();
    let request = ui.open_chat(&remote);
    let change = async {
        timeout(Duration::from_secs(2), async {
            while !fake
                .calls()
                .iter()
                .any(|(m, p)| m == "hub.call" && p["method"] == "chat.get")
            {
                sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        ui.request(&ui.direct(), "offline", json!({}))
            .await
            .unwrap();
        wait(&ui, || {
            ui.state(&remote.machine).unwrap().connection == Connection::Offline
        })
        .await;
        assert_eq!(ui.send(&remote, "hello").await, Err(ClientError::Offline));
        ui.request(&ui.direct(), "remove", json!({})).await.unwrap();
        wait(&ui, || ui.state(&remote.machine).is_none()).await;
    };
    let (reply, _) = tokio::join!(request, change);
    assert_eq!(reply, Err(ClientError::Stale));
    assert_eq!(ui.chat(&remote), None);
    assert!(!fake.methods().iter().any(|m| m == "chat.send"));
    ui.close();
}

#[tokio::test]
async fn changed_draft_survives_late_ack_and_stream_race_refreshes_without_duplicate_text() {
    let f = fixture();
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    let fake = Fake::start("secret", move |m, _| match m {
        "chat.get" if count.fetch_add(1, Ordering::Relaxed) == 0 => base(&f, m).before(
            "chat.delta",
            json!({"sessionId":"chat","itemId":"u1","text":"?"}),
        ),
        "chat.get" => Reply::ok(
            json!({"sessionId":"chat","ready":true,"busy":false,"approvals":[],
            "items":[{"kind":"user","id":"u1","text":"Hvad sker der??"}]}),
        ),
        "chat.send" => Reply::ok(Value::Null).delay(150),
        _ => base(&f, m),
    })
    .await;
    let ui = client(&fake, false);
    ui.connect().await.unwrap();
    let chat = ui.direct().session("chat");
    ui.open_chat(&chat).await.unwrap();
    wait(&ui, || {
        ui.chat(&chat).unwrap().items[0].content() == "Hvad sker der??"
    })
    .await;
    assert_eq!(calls.load(Ordering::Relaxed), 2);
    ui.set_draft(&chat, "first").unwrap();
    let edit = async {
        sleep(Duration::from_millis(15)).await;
        ui.set_draft(&chat, "second").unwrap();
        assert_eq!(ui.send_draft(&chat).await, Err(ClientError::Busy));
    };
    let (sent, _) = tokio::join!(ui.send_draft(&chat), edit);
    sent.unwrap();
    assert_eq!(ui.drafts()[0].text, "second");
    ui.close_chat(&chat);
    assert!(ui.chat(&chat).is_none());
    ui.close();
}

#[tokio::test]
async fn shared_history_read_and_live_settings_survive_reordered_snapshots() {
    let f = fixture();
    let fake = Fake::start("secret", move |m, _| match m {
        "app.get" => Reply::ok(json!({"label":"old"}))
            .before("app.changed", json!({"label":"new"}))
            .delay(15),
        "chat.get" => base(&f, m).delay(70),
        _ => base(&f, m),
    })
    .await;
    let ui = client(&fake, false);
    ui.connect().await.unwrap();
    let target = ui.direct().session("chat");
    let (a, b) = tokio::join!(ui.open_chat(&target), ui.open_chat(&target));
    assert_eq!(a.unwrap(), b.unwrap());
    assert_eq!(
        fake.methods().iter().filter(|m| *m == "chat.get").count(),
        1
    );
    assert_eq!(ui.state(&ui.direct()).unwrap().app["label"], "new");
    assert_eq!(
        ui.attach(&target, 80, 20).await,
        Err(ClientError::Unsupported("session is in chat view"))
    );
    ui.close();
}

#[tokio::test]
async fn queued_send_requires_the_same_open_idle_chat_without_approvals() {
    let wire = fixture();
    let fake = Fake::start("secret", move |method, _| match method {
        "busy" => Reply::ok(Value::Null).before("chat.status", json!({"sessionId":"chat","busy":true,"approvals":[]})),
        "approval" => Reply::ok(Value::Null).before("chat.status", json!({"sessionId":"chat","busy":false,"approvals":[{"id":"a","title":"Write file","detail":"demo.txt"}]})),
        "idle" => Reply::ok(Value::Null).before("chat.status", wire["approved"].clone()),
        _ => base(&wire,method)
    }).await;
    let ui = client(&fake, false);
    ui.connect().await.unwrap();
    let route = ui.direct();
    let target = route.session("chat");
    let revision = ui.state(&route).unwrap().project_revision;
    assert_eq!(
        ui.send_if_idle(&target, "closed", revision).await,
        Err(ClientError::Stale)
    );
    ui.open_chat(&target).await.unwrap();
    for state in ["busy", "approval"] {
        ui.request(&route, state, json!({})).await.unwrap();
        assert_eq!(
            ui.send_if_idle(&target, "waiting", revision).await,
            Err(ClientError::Busy)
        );
    }
    ui.request(&route, "idle", json!({})).await.unwrap();
    assert!(fake.methods().iter().all(|m| m != "chat.send"));
    ui.send_if_idle(&target, "now", revision).await.unwrap();
    ui.close();
    ui.connect().await.unwrap();
    wait(&ui, || ui.chat(&target).is_some()).await;
    assert_ne!(ui.state(&route).unwrap().project_revision, revision);
    assert_eq!(
        ui.send_if_idle(&target, "replayed", revision).await,
        Err(ClientError::Stale)
    );
    assert_eq!(
        fake.methods().iter().filter(|m| *m == "chat.send").count(),
        1
    );
    ui.close();
}

#[tokio::test]
async fn explicit_provider_refresh_stays_scoped_to_the_selected_hub_machine() {
    let wire = fixture();
    let fake=Fake::start("secret",move|method,params|{
        if method=="hub.environments" {return Reply::ok(json!([wire["environment"]]))}
        let remote=method=="hub.call";
        let action=if remote{params["method"].as_str().unwrap()}else{method};
        if action=="agents.list"{
            if remote && params["params"]["refresh"]==true{
                return Reply::ok(json!([{"name":"mistral-vibe","chat":"provider","provider":{"label":"Mistral Vibe"}}]));
            }
            return Reply::ok(json!([{"name":"original"}]));
        }
        base(&wire,action)
    }).await;
    let ui = client(&fake, false);
    ui.connect().await.unwrap();
    let (here, there) = (ui.direct(), ui.via("remote"));
    ui.wait_ready(&there).await.unwrap();
    ui.refresh_agents(&there).await.unwrap();
    wait(&ui, || !ui.state(&here).unwrap().agents.is_empty()).await;
    assert_eq!(ui.state(&here).unwrap().agents[0]["name"], "original");
    assert_eq!(
        ui.state(&there).unwrap().agents[0]["provider"]["label"],
        "Mistral Vibe"
    );
    ui.close();
}
