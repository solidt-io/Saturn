use super::*;

async fn working() -> (Runtime<State>, Fake, Workspace) {
    let wire: Value = serde_json::from_str(WIRE).unwrap();
    let fake = Fake::start("fixture", move |method, p| {
        let status = json!({"sessionId":"chat","busy":true,"approvals":[]});
        match method {
            "hello" => Reply::ok(wire["hello"].clone()),
            "sessions.list" => Reply::ok(wire["sessions"].clone()),
            "projects.list" => Reply::ok(wire["projects"].clone()),
            "agents.list" | "hub.environments" | "chat.statuses" => Reply::ok(json!([])),
            "app.get" => Reply::ok(json!({"while_busy":"queue"})),
            "chat.get" => {
                let mut chat = wire["answer"]["result"].clone();
                chat["busy"] = json!(true);
                Reply::ok(chat)
            }
            "chat.interrupt" | "finish" => {
                Reply::ok(Value::Null).before("chat.status", wire["approved"].clone())
            }
            "chat.send" if p["text"] == "lost" => Reply::ok(Value::Null).drop_connection(),
            "chat.send" => Reply::ok(Value::Null).before("chat.status", status),
            _ => Reply::err("missing route"),
        }
    })
    .await;
    let mut rt = paired(&fake).await;
    let client = rt.state.clients.values().next().unwrap().clone();
    tap(&mut rt, "thread-chat");
    wait(&mut rt, "agent working", |rt| {
        rt.find("interrupt").is_some()
    })
    .await;
    (rt, fake, client)
}

fn queue(rt: &mut Runtime<State>, message: &'static str) {
    rt.update(move |s, _| s.composer = TextEdit::new(message));
    frame(rt);
    tap(rt, "queue-add");
    assert!(rt.state.composer.text.is_empty());
}

fn sent(fake: &Fake) -> Vec<String> {
    fake.calls()
        .into_iter()
        .filter(|(method, _)| method == "chat.send")
        .map(|(_, p)| p["text"].as_str().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn queue_is_ordered_waits_for_each_turn_and_steer_only_interrupts_by_choice() {
    let (mut rt, fake, client) = working().await;
    queue(&mut rt, "Først");
    queue(&mut rt, "Anden");
    assert_eq!(rt.state.waiting().count(), 2);
    tap(&mut rt, "queue-toggle");
    tap(&mut rt, "queue-earlier-1");
    assert_eq!(rt.state.waiting().next().unwrap().text, "Anden");
    assert!(!rt.state.outbox.running());
    tap(&mut rt, "queue-resume");
    assert!(rt.state.outbox.running());
    assert!(sent(&fake).is_empty());
    assert!(!fake.methods().iter().any(|m| m == "chat.interrupt"));
    client
        .request(&client.direct(), "finish", json!({}))
        .await
        .unwrap();
    wait(&mut rt, "second text sent first", |rt| {
        rt.state.waiting().count() == 1 && rt.state.sending.is_empty()
    })
    .await;
    assert_eq!(sent(&fake), ["Anden"]);
    assert_eq!(rt.state.waiting().next().unwrap().text, "Først");
    client
        .request(&client.direct(), "finish", json!({}))
        .await
        .unwrap();
    wait(&mut rt, "queue empty", |rt| {
        rt.state.waiting().next().is_none()
    })
    .await;
    assert_eq!(sent(&fake), ["Anden", "Først"]);
    rt.update(|s, _| s.saved.preferences.steer = Some(true));
    queue(&mut rt, "Steer");
    wait(&mut rt, "queued after stop", |rt| {
        rt.state.waiting().next().is_none()
    })
    .await;
    assert_eq!(sent(&fake), ["Anden", "Først", "Steer"]);
    assert_eq!(
        fake.methods()
            .iter()
            .filter(|m| *m == "chat.interrupt")
            .count(),
        1
    );
}

#[tokio::test]
async fn restoring_or_reconnecting_never_replays_even_an_unacknowledged_send() {
    let (mut rt, fake, client) = working().await;
    queue(&mut rt, "lost");
    let store = Credentials::memory();
    rt.state.saved.write(&store).unwrap();
    let mut restored = Saved::load(&store).unwrap();
    assert_eq!(restored.queue[0].text, "lost");
    restored.forget(&client.direct().pairing);
    assert!(restored.queue.is_empty());
    rt.update(|s, _| s.connectivity(true, false));
    frame(&mut rt);
    rt.update(|s, _| s.connectivity(false, false));
    wait(&mut rt, "reconnect", |rt| rt.find("interrupt").is_some()).await;
    client
        .request(&client.direct(), "finish", json!({}))
        .await
        .unwrap();
    wait(&mut rt, "idle paused", |rt| rt.find("interrupt").is_none()).await;
    assert!(sent(&fake).is_empty());
    tap(&mut rt, "queue-resume");
    wait(&mut rt, "uncertain send", |rt| {
        rt.state.sending.is_empty() && rt.state.waiting().any(|q| q.uncertain)
    })
    .await;
    wait(&mut rt, "online again", |rt| rt.find("interrupt").is_some()).await;
    client
        .request(&client.direct(), "finish", json!({}))
        .await
        .unwrap();
    wait(&mut rt, "paused after network loss", |rt| {
        rt.find("interrupt").is_none()
    })
    .await;
    assert_eq!(sent(&fake), ["lost"]);
    assert!(!rt.state.outbox.running());
    assert!(rt.find("queue-resume").is_none());
    tap(&mut rt, "queue-edit-0");
    assert_eq!(rt.state.composer.text, "lost");
    assert!(rt.state.waiting().next().is_none());
    assert_eq!(sent(&fake), ["lost"]);
}
