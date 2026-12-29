use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};

fn event(rt: &mut Runtime<State>, message: Value) {
    rt.update(move |s, _| s.platform_event(&message.to_string()));
    frame(rt);
}

fn command(kind: &str) -> Value {
    host::recording()
        .into_iter()
        .find(|r| r["kind"] == kind)
        .unwrap_or_else(|| panic!("missing {kind}"))
}

#[tokio::test]
async fn camera_frames_stay_local_require_one_live_ticket_and_stop_before_pairing() {
    host::recording();
    let mut rt = app().headless_runtime((390., 900.), Env::new(true, 1.));
    wait(&mut rt, "camera", |rt| rt.find("camera-open").is_some()).await;
    tap(&mut rt, "camera-open");
    let id = command("scan")["id"].clone();
    assert!(rt.find("camera-close").is_some());
    let code =
        qrcode::QrCode::new("saturn://pair?url=ws%3A%2F%2Foffice%3A7317&token=secret").unwrap();
    let size = (code.width() + 8) * 6;
    let mut data = vec![255; size * size];
    for y in 0..size {
        for x in 0..size {
            let (u, v) = (x / 6, y / 6);
            if u >= 4
                && v >= 4
                && u < code.width() + 4
                && v < code.width() + 4
                && code[(u - 4, v - 4)] == qrcode::Color::Dark
            {
                data[y * size + x] = 0;
            }
        }
    }
    let mut message = json!({"kind":"scanFrame","id":"stale","width":size,"height":size,"data":STANDARD.encode(data)});
    event(&mut rt, message.clone());
    assert!(rt.state.offer.is_none());
    message["id"] = id.clone();
    event(&mut rt, message);
    wait(&mut rt, "code parsed", |rt| rt.state.offer.is_some()).await;
    assert_eq!(command("cancelCapture")["id"], id);
    assert!(rt.state.capture.scanner.is_none());
    assert!(rt.state.clients.is_empty());
    assert!(rt.a11y_json().contains("office"));
    assert!(!rt.a11y_json().contains("secret"));
}

async fn speech_server() -> Fake {
    let wire: Value = serde_json::from_str(WIRE).unwrap();
    Fake::start("fixture",move|method,_|match method{
        "hello"=>Reply::ok(wire["hello"].clone()),
        "sessions.list"=>Reply::ok(wire["sessions"].clone()),
        "projects.list"=>Reply::ok(wire["projects"].clone()),
        "agents.list"|"hub.environments"|"chat.statuses"=>Reply::ok(json!([])),
        "app.get"=>Reply::ok(json!({})),
        "chat.get"=>Reply::ok(wire["answer"]["result"].clone()),
        "voice.transcribe"=>Reply::ok(json!("En besked")),
        "bots.list"=>Reply::ok(json!([{"id":"bot","name":"Saturn","task":"Default","orchestrator":true,"threads":["chat"]}])),
        "bots.run"=>Reply::ok(json!({"id":"chat"})),
        "chat.send"=>Reply::ok(Value::Null)
            .event("chat.item",json!({"sessionId":"chat","item":{"id":"spoken","kind":"user","text":"En besked"}}))
            .event("chat.item",json!({"sessionId":"chat","item":{"id":"reply","kind":"assistant","text":"Goddag."}})),
        _=>Reply::err("missing route"),
    }).await
}

fn clip(id: &Value) -> Value {
    // Bounded synthetic ISO BMFF header. This test server does not decode audio.
    let mut bytes = [0u8; 64];
    bytes[4..8].copy_from_slice(b"ftyp");
    json!({"kind":"recorded","id":id,"data":STANDARD.encode(bytes)})
}

#[tokio::test]
async fn recorded_dictation_is_a_draft_and_hands_free_turns_wait_for_the_reply() {
    let fake = speech_server().await;
    let mut rt = paired(&fake).await;
    host::recording();
    tap(&mut rt, "thread-chat");
    wait(&mut rt, "chat", |rt| rt.state.loading.is_none()).await;
    rt.state.saved.preferences.language = "da".into();
    tap(&mut rt, "voice-offer");
    assert!(host::recording().is_empty());
    tap(&mut rt, "dictate-daemon");
    let command0 = command("beginRecording");
    assert_eq!(command0["handsFree"], false);
    let id = &command0["id"];
    event(&mut rt, json!({"kind":"listening","id":id}));
    tap(&mut rt, "end-voice");
    assert_eq!(command("endRecording")["id"], *id);
    event(&mut rt, clip(id));
    wait(&mut rt, "draft only", |rt| {
        rt.state.composer.text == "En besked"
    })
    .await;
    assert_eq!(
        fake.methods().iter().filter(|m| *m == "chat.send").count(),
        0
    );
    assert!(
        fake.calls()
            .iter()
            .any(|(m, p)| m == "voice.transcribe" && p["m4a"] == true && p["language"] == "da")
    );
    tap(&mut rt, "voice-offer");
    tap(&mut rt, "start-voice");
    let request = command("beginRecording");
    assert_eq!(request["handsFree"], true);
    event(&mut rt, json!({"kind":"listening","id":request["id"]}));
    event(&mut rt, clip(id));
    event(&mut rt, clip(&request["id"]));
    wait(&mut rt, "spoken answer", |rt| {
        rt.state.native.speaking.is_some()
    })
    .await;
    assert_eq!(rt.state.composer.text, "En besked");
    assert_eq!(
        fake.methods().iter().filter(|m| *m == "chat.send").count(),
        1
    );
    let spoken = command("speak");
    assert_eq!(spoken["text"], "Goddag.");
    assert_eq!(spoken["language"], "da-DK");
    event(
        &mut rt,
        json!({"kind":"spoken","id":spoken["id"],"error":false}),
    );
    frame(&mut rt);
    let repeated = command("beginRecording");
    assert_ne!(repeated["id"], request["id"]);
    rt.update(|s, _| s.connectivity(true, false));
    assert_eq!(command("cancelCapture")["id"], repeated["id"]);
    event(&mut rt, clip(&repeated["id"]));
    assert_eq!(
        fake.methods()
            .iter()
            .filter(|m| *m == "voice.transcribe")
            .count(),
        2
    );
}

#[tokio::test]
async fn phone_speech_keeps_audio_local_and_needs_confirmation_to_run_a_bot() {
    use crate::tools::Screen;
    let fake = speech_server().await;
    let mut rt = paired(&fake).await;
    rt.set_viewport((430., 1420.), 1.);
    frame(&mut rt);
    host::recording();
    tap(&mut rt, "workspace");
    rt.update(|s, _| s.navigate(Screen::Settings));
    frame(&mut rt);
    tap(&mut rt, "phone-languages");
    let ticket = command("voiceLanguages")["id"].clone();
    event(
        &mut rt,
        json!({"kind":"languages","id":ticket,"installed":["de-DE"],"available":["en-GB","invalid/value","fr-FR"]}),
    );
    assert_eq!(rt.state.capture.languages.supported.len(), 3);
    tap(&mut rt, "select-de-DE");
    assert_eq!(rt.state.saved.preferences.language, "de-DE");
    rt.update(|s, _| s.navigate(Screen::Bots));
    wait(&mut rt, "bots", |rt| rt.find("bot-run-0").is_some()).await;
    tap(&mut rt, "bot-run-0");
    tap(&mut rt, "bot-dictate");
    assert!(rt.find("start-voice").is_none());
    tap(&mut rt, "recognition-device");
    tap(&mut rt, "dictate-daemon");
    let start = command("beginRecording");
    assert_eq!(start["device"], true);
    assert_eq!(start["online"], false);
    assert_eq!(start["language"], "de-DE");
    let id = start["id"].clone();
    event(&mut rt, json!({"kind":"listening","id":id}));
    event(&mut rt, clip(&id));
    event(
        &mut rt,
        json!({"kind":"transcript","id":id,"text":"Eine","partial":true}),
    );
    assert!(rt.a11y_json().contains("Eine"));
    assert_eq!(rt.state.tools.form.as_ref().unwrap().get("task"), "Default");
    event(
        &mut rt,
        json!({"kind":"transcript","id":id,"text":"Eine Aufgabe"}),
    );
    assert_eq!(
        rt.state.tools.form.as_ref().unwrap().get("task"),
        "Eine Aufgabe"
    );
    tap(&mut rt, "form-save");
    assert!(
        !fake
            .methods()
            .iter()
            .any(|m| matches!(m.as_str(), "chat.send" | "bots.run" | "voice.transcribe"))
    );
    tap(&mut rt, "tool-confirm");
    wait(&mut rt, "bot chat", |rt| {
        rt.state.page == Page::Chat && rt.state.loading.is_none()
    })
    .await;
    assert!(
        fake.calls()
            .iter()
            .any(|(m, p)| m == "bots.run" && p == &json!({"id":"bot","task":"Eine Aufgabe"}))
    );
    event(&mut rt, json!({"kind":"transcript","id":id,"text":"stale"}));
    assert!(rt.state.composer.text.is_empty());

    rt.update(|s, _| {
        s.workspace();
        s.navigate(Screen::Bots);
    });
    wait(&mut rt, "active orchestrator", |rt| {
        rt.find("bot-voice-0").is_some()
    })
    .await;
    tap(&mut rt, "bot-voice-0");
    wait(&mut rt, "voice options", |rt| {
        rt.find("start-voice").is_some()
    })
    .await;
    assert!(
        !host::recording()
            .iter()
            .any(|m| m["kind"] == "beginRecording")
    );
    tap(&mut rt, "recognition-online");
    tap(&mut rt, "dictate-daemon");
    let start = command("beginRecording");
    assert_eq!(start["device"], true);
    assert_eq!(start["online"], true);
    event(&mut rt, json!({"kind":"listening","id":start["id"]}));
    event(
        &mut rt,
        json!({"kind":"transcript","id":start["id"],"text":"Heute"}),
    );
    assert_eq!(rt.state.composer.text, "Heute");
    assert!(!fake.methods().iter().any(|m| m == "voice.transcribe"));
}

#[test]
fn old_locale_is_bounded_and_network_speech_is_never_imported() {
    let mut saved = Saved::default();
    saved.legacy_voice(br#"{"lang":"da_DK","online":true}"#);
    assert_eq!(saved.preferences.language, "da-DK");
    saved.legacy_voice(br#"{"lang":"bad/locale","online":true}"#);
    assert_eq!(saved.preferences.language, "da-DK");
}
