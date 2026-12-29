use super::*;

/// Neither an executable command, local plugin nor provider tokens are
/// present here. The selected machine owns discovery and authentication.
async fn server() -> Fake {
    let wire: Value = serde_json::from_str(WIRE).unwrap();
    Fake::start("fixture",move|method,p|match method{
        "hello"=>Reply::ok(wire["hello"].clone()),
        "sessions.list"=>Reply::ok(wire["sessions"].clone()),
        "projects.list"=>Reply::ok(wire["projects"].clone()),
        "app.get"=>Reply::ok(json!({"default_agent":"mistral-vibe","default_model":""})),
        "hub.environments"|"chat.statuses"=>Reply::ok(json!([])),
        "agents.list"=>Reply::ok(json!([
            {"name":"mistral-vibe","chat":"provider","installed":true,
                "models":["default","ds-v4"],"efforts":{"ds-v4":["low","high","persistent"]},
                "provider":{"label":"Mistral Vibe","version":"1.0.0","capabilities":["models","effort","auto","images"],
                "labels":{"default":"Current default","ds-v4":if p["refresh"]==true{"DeepSeek refreshed"}else{"DeepSeek alias"}}}},
            {"name":"locked","chat":"provider","installed":true,"models":[],
                "provider":{"label":"Private model","message":"Sign in on the paired computer","capabilities":["models"]}},
            {"name":"missing","chat":"provider","installed":false,"models":[],
                "provider":{"label":"Missing package","capabilities":[]}},
            {"name":"minimal","chat":"provider","models":["one"],"efforts":{"one":["high"]},
                "provider":{"label":"Ask only","capabilities":[]}},
            {"name":"vibe","chat":"acp","installed":true,"models":["mistral-medium"]},
            {"name":"terminal-only","installed":true,"models":["terminal"]},
        ])),
        "compose.start"=>Reply::ok(wire["sessions"][0].clone()),
        "chat.get"=>Reply::ok(wire["answer"]["result"].clone()),
        _=>Reply::err("missing route"),
    }).await
}

#[tokio::test]
async fn provider_metadata_drives_chat_choices_and_only_valid_values_reach_the_daemon() {
    let fake = server().await;
    let mut rt = paired(&fake).await;
    rt.set_viewport((430., 1700.), 1.);
    wait(&mut rt, "agents", |rt| {
        rt.state.current().unwrap().agents.len() == 6
    })
    .await;
    tap(&mut rt, "new");
    assert_eq!(rt.state.new.model.text, "default");
    assert!(rt.a11y_json().contains("Mistral Vibe"));
    assert!(rt.a11y_json().contains("Sign in on the paired computer"));
    assert!(rt.find("agent-missing").is_none());
    assert!(rt.find("agent-locked").is_none());
    assert!(rt.find("agent-terminal-only").is_none());
    assert!(rt.find("access-full").is_none());
    assert!(rt.find("access-readonly").is_none());
    rt.update(|s, _| s.new.model = TextEdit::new("removed-by-provider"));
    frame(&mut rt);
    assert!(rt.find("start").is_none());
    assert!(rt.a11y_json().contains("no longer offers"));
    tap(&mut rt, "agent-refresh");
    wait(&mut rt, "fresh catalog", |rt| !rt.state.refreshing_agents()).await;
    tap(&mut rt, "model-browse");
    assert!(rt.a11y_json().contains("DeepSeek refreshed"));
    rt.update(|s, _| s.new.filter = TextEdit::new("deepseek"));
    frame(&mut rt);
    assert!(rt.find("model-0").is_none());
    tap(&mut rt, "model-1");
    assert_eq!(rt.state.new.model.text, "ds-v4");
    tap(&mut rt, "effort-high");
    assert_eq!(rt.state.effort(), Some("high"));
    tap(&mut rt, "access-auto");
    tap(&mut rt, "agent-vibe");
    assert!(rt.find("access-auto").is_none());
    assert!(rt.find("access-full").is_some());
    assert!(rt.state.new.access.is_empty());
    assert!(rt.state.effort().is_none());
    tap(&mut rt, "agent-minimal");
    assert!(rt.find("access-full").is_none());
    assert!(rt.find("access-auto").is_none());
    assert!(rt.find("effort-high").is_none());
    rt.update(|s, _| {
        s.new.access = "full".into();
        s.new.prompt = TextEdit::new("Test drive");
        s.create();
    });
    frame(&mut rt);
    assert!(rt.state.message.is_some());
    assert!(!fake.methods().iter().any(|m| m == "compose.start"));
    tap(&mut rt, "dismiss");
    tap(&mut rt, "agent-mistral-vibe");
    tap(&mut rt, "model-browse");
    tap(&mut rt, "model-1");
    tap(&mut rt, "effort-persistent");
    tap(&mut rt, "access-auto");
    tap(&mut rt, "start");
    wait(&mut rt, "started chat", |rt| rt.state.page == Page::Chat).await;
    let calls = fake.calls();
    let mut started = calls.iter().filter(|(method, _)| method == "compose.start");
    let payload = &started.next().unwrap().1;
    assert_eq!(
        payload,
        &json!({"projectId":"p","agent":"mistral-vibe","model":"ds-v4",
        "effort":"persistent","access":"auto","view":"chat","prompt":"Test drive"})
    );
    assert!(started.next().is_none());
}

#[tokio::test]
async fn the_builtin_vibe_acp_agent_can_start_a_chat_without_a_provider_package() {
    let fake = server().await;
    let mut rt = paired(&fake).await;
    rt.set_viewport((430., 1600.), 1.);
    wait(&mut rt, "agents", |rt| {
        rt.state.current().unwrap().agents.len() == 6
    })
    .await;
    tap(&mut rt, "new");
    tap(&mut rt, "agent-vibe");
    tap(&mut rt, "model-browse");
    tap(&mut rt, "model-0");
    rt.update(|s, _| s.new.prompt = TextEdit::new("Vibe ACP"));
    frame(&mut rt);
    tap(&mut rt, "start");
    wait(&mut rt, "Vibe chat", |rt| rt.state.page == Page::Chat).await;
    assert!(fake.calls().iter().any(|(m, p)| m == "compose.start"
        && p["agent"] == "vibe"
        && p["view"] == "chat"
        && p["access"] == "ask"
        && p["model"] == "mistral-medium"
        && p.get("effort").is_none()));
}
