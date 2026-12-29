//! Exercise the bundled phone and tablet UI against the SDK's shared wire
//! fixtures. Rune's test runtime owns layout, focus, editing and hit testing.
use super::*;
use rune_ui::{Env, Runtime};
use saturn_client::testing::{Fake, Reply};
use serde_json::{Value, json};
use std::time::Duration;

#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod capture;
#[cfg(all(unix, not(any(target_os = "android", target_os = "ios"))))]
mod daemon;
mod outbox;
mod pictures;
mod providers;
mod workspace;

const WIRE: &str = include_str!("../../../crates/saturn-client/fixtures/protocol-v1.json");

fn frame(rt: &mut Runtime<State>) {
    rt.frame(1. / 60.);
    rt.settle_all();
    rt.frame(1. / 60.);
}

fn tap(rt: &mut Runtime<State>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    frame(rt);
}

fn bounds(rt: &Runtime<State>, key: &str) -> [f32; 4] {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key) && !e.exiting)
        .unwrap_or_else(|| panic!("no bounds for {key}"))
        .rect
}

async fn wait(rt: &mut Runtime<State>, name: &str, check: impl Fn(&Runtime<State>) -> bool) {
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            frame(rt);
            if check(rt) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(12)).await;
        }
    })
    .await
    .unwrap_or_else(|_| {
        panic!(
            "missing {name} on {:?}, message {:?}, design error {:?}, tree {}",
            rt.state.page,
            rt.state.message,
            rt.state.review.error,
            rt.a11y_json().chars().take(1000).collect::<String>()
        )
    });
}

async fn fixture() -> Fake {
    let wire: Value = serde_json::from_str(WIRE).unwrap();
    let answered = std::sync::atomic::AtomicBool::new(false);
    Fake::start("fixture", move |m, params| match m {
        "hello" => Reply::ok(wire["hello"].clone()),
        "sessions.list" => Reply::ok(wire["sessions"].clone()),
        "projects.list" => Reply::ok(wire["projects"].clone()),
        "agents.list" => Reply::ok(json!([{"name":"agent","chat":"claude","installed":true}])),
        "hub.environments" | "chat.statuses" => Reply::ok(json!([])),
        "app.get" => Reply::ok(json!({})),
        "chat.get" => {
            let mut answer = Reply::ok(wire["answer"]["result"].clone());
            for frame in wire["stream"].as_array().unwrap() {
                if frame["event"] == "chat.status"
                    && answered.load(std::sync::atomic::Ordering::SeqCst)
                {
                    continue;
                }
                answer = answer.event(frame["event"].as_str().unwrap(), frame["data"].clone());
            }
            answer
        }
        "chat.approve" => {
            answered.store(true, std::sync::atomic::Ordering::SeqCst);
            Reply::ok(Value::Null).event("chat.status", wire["approved"].clone())
        }
        "chat.send" => Reply::ok(Value::Null),
        "push.register" | "push.unregister" | "push.test" => Reply::ok(Value::Null),
        "push.resolve" => Reply::ok(json!({"session":"chat","environment":null})),
        "design.proposals" => Reply::ok(
            json!([{"id":7,"session":"chat","version":1},{"id":8,"session":"chat","version":1}]),
        ),
        "design.history" => Reply::ok(json!([1])),
        "design.read" => {
            let live = params.get("revision").is_none();
            Reply::ok(json!({"version": if live {2} else {1},
                "html":"<main><button id='go'>Go</button></main>",
                "css": if live {"button {color:#5533aa}"} else {""},
                "purposes":{},"strokes":[[[10,20],[30,40]]]}))
        }
        "design.preview" => Reply::ok(json!({"version":1,
            "html":"<main><button id='go'>Review</button><script>doNotExecute()</script></main>",
            "css":if params["proposal"] == 8 { "button {color:#112233}" } else { "" },
            "purposes":{"go":"Begin"}, "strokes":[[[10,20],[30,40]]]})),
        "design.save" => {
            let mut document = params.clone();
            document["version"] = json!(3);
            Reply::ok(document)
        }
        "design.dismiss" => Reply::ok(json!(true)),
        _ => Reply::err("not available"),
    })
    .await
}

async fn paired(fake: &Fake) -> Runtime<State> {
    let mut rt = app().headless_runtime((390., 844.), Env::new(true, 2.));
    rt.set_safe_area([40., 0., 30., 0.]);
    wait(&mut rt, "pairing", |rt| rt.find("pair-input").is_some()).await;
    let url = format!("saturn://pair?url={}&name=desk&token=fixture", fake.url());
    rt.update(move |s, _| s.open_url(&url));
    frame(&mut rt);
    assert!(fake.methods().is_empty());
    assert!(!rt.a11y_json().contains("fixture"));
    tap(&mut rt, "confirm-pair");
    wait(&mut rt, "thread", |rt| {
        rt.find("thread-chat").is_some()
            && rt
                .state
                .current()
                .is_some_and(|m| m.connection == Connection::Ready)
    })
    .await;
    rt
}

#[tokio::test]
async fn phone_approval_reconnect_danish_input_rotation_and_tablet_share_one_session() {
    let fake = fixture().await;
    let mut rt = paired(&fake).await;
    assert!(rt.find("tablet").is_none());
    tap(&mut rt, "thread-chat");
    wait(&mut rt, "approval", |rt| rt.find("allow").is_some()).await;
    assert!(rt.a11y_json().contains("Allow once"));
    assert!(rt.a11y_json().contains("Ændrer filen"));
    let old = rt.state.response.as_ref().unwrap().prompt.clone();
    rt.update(|s, _| s.connectivity(true, false));
    frame(&mut rt);
    assert!(rt.find("allow").is_none());
    assert!(!fake.methods().iter().any(|m| m == "chat.approve"));
    rt.update(|s, _| s.connectivity(false, false));
    wait(&mut rt, "reconnected approval", |rt| {
        rt.find("allow").is_some()
    })
    .await;
    assert_ne!(rt.state.response.as_ref().unwrap().prompt, old);
    rt.update(move |s, _| s.resolve(old, Some(saturn_client::Decision::Deny)));
    tap(&mut rt, "allow");
    wait(&mut rt, "composer", |rt| rt.find("composer").is_some()).await;
    assert_eq!(
        fake.methods()
            .iter()
            .filter(|m| *m == "chat.approve")
            .count(),
        1
    );

    rt.set_keyboard_inset(302.);
    frame(&mut rt);
    tap(&mut rt, "composer");
    assert!(rt.state.composer.focused);
    rt.key(KeyEvent::from(Key::Text("Ændrer øen\npå dansk 🪐".into())));
    frame(&mut rt);
    let draft = &rt.state.composer.text;
    assert_eq!(draft, "Ændrer øen\npå dansk 🪐");
    wait(&mut rt, "send button", |rt| rt.find("send").is_some()).await;
    let [_, top, _, height] = bounds(&rt, "send");
    assert!(
        height >= 44. && top + height <= 844. - 302. + 1.,
        "keyboard covered the composer"
    );
    rt.set_keyboard_inset(0.);
    rt.set_viewport((1024., 768.), 2.);
    frame(&mut rt);
    assert!(rt.find("tablet").is_some());
    assert!(rt.find("thread-chat").is_some());
    assert!(rt.find("composer").is_some());
    assert!(rt.find("back").is_none());
    assert_eq!(
        rt.state.saved.draft(rt.state.active().unwrap()),
        "Ændrer øen\npå dansk 🪐"
    );

    rt.update(|s, _| s.connectivity(false, true));
    frame(&mut rt);
    assert!(rt.find("send").is_none());
    rt.update(|s, _| s.connectivity(false, false));
    wait(&mut rt, "offline draft", |rt| rt.find("send").is_some()).await;
    tap(&mut rt, "send");
    wait(&mut rt, "acknowledged draft", |rt| {
        rt.state.composer.text.is_empty()
    })
    .await;
    let sent: Vec<_> = fake
        .calls()
        .into_iter()
        .filter(|(m, _)| m == "chat.send")
        .collect();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].1["text"], "Ændrer øen\npå dansk 🪐");
    assert!(
        !fake
            .methods()
            .iter()
            .any(|m| matches!(&**m, "sessions.kill" | "chat.interrupt" | "sessions.view"))
    );
}

#[test]
fn markdown_keeps_headings_lists_and_code_without_executing_markup() {
    use markdown::{Kind, blocks};
    let rendered =
        blocks("# Fix\n\n- **one**\n- [two](javascript:void)\n\n```rs\nlet x = 1;\n```\n");
    assert_eq!(
        rendered.iter().map(|b| b.kind).collect::<Vec<_>>(),
        [Kind::Heading, Kind::List, Kind::List, Kind::Code]
    );
    assert!(
        rendered
            .iter()
            .all(|block| !block.text.contains("javascript"))
    );
}

#[tokio::test]
async fn apple_token_rotation_and_notification_tap_only_open_the_selected_chat() {
    let fake = fixture().await;
    let mut rt = paired(&fake).await;
    rt.update(|s, _| {
        s.saved.mode = alerts::Mode::Apple;
        s.apple_token(Ok(vec![0xaf; 32]));
    });
    wait(&mut rt, "first token", |rt| {
        rt.state.saved.registrations.len() == 1
    })
    .await;
    rt.update(|s, _| s.apple_token(Ok(vec![0xbf; 32])));
    wait(&mut rt, "rotated token", |rt| {
        rt.state
            .saved
            .registrations
            .values()
            .any(|token| token == &format!("apns:{}", "bf".repeat(32)))
    })
    .await;
    let calls = fake.calls();
    let push = calls
        .iter()
        .filter(|(method, _)| method.starts_with("push."))
        .collect::<Vec<_>>();
    assert_eq!(
        push.iter()
            .map(|(method, _)| method.as_str())
            .collect::<Vec<_>>(),
        ["push.register", "push.unregister", "push.register"]
    );
    assert_eq!(push[0].1["previews"], false);
    assert_eq!(push[0].1["endpoint"], push[1].1["endpoint"]);
    tap(&mut rt, "machines");
    tap(&mut rt, "done-alerts");
    wait(&mut rt, "updated notification preferences", |_| {
        fake.calls()
            .iter()
            .any(|(m, p)| m == "push.register" && p["done"] == false)
    })
    .await;
    tap(&mut rt, "alert-previews");
    assert!(!rt.state.saved.preferences.alerts.previews);
    tap(&mut rt, "cancel-previews");
    tap(&mut rt, "test-alert");
    wait(&mut rt, "test delivery", |_| {
        fake.calls()
            .iter()
            .any(|(m, p)| m == "push.test" && p["endpoint"] == push[2].1["endpoint"])
    })
    .await;
    rt.update(|s, _| {
        s.notification(r#"{"saturnRoute":"de305d54-75b4-431b-adb2-eb6b9e546014","approve":true}"#)
    });
    wait(&mut rt, "pending approval after alert", |rt| {
        rt.find("allow").is_some()
    })
    .await;
    assert!(
        !fake
            .methods()
            .iter()
            .any(|m| m == "chat.approve" || m == "chat.send")
    );
    rt.update(|s, _| s.enable_alerts(alerts::Mode::Off));
    wait(&mut rt, "unregister", |rt| {
        rt.state.saved.registrations.is_empty()
    })
    .await;
}

#[tokio::test]
async fn tablet_uses_inert_preview_merges_nonoverlapping_edits_and_requires_confirmation() {
    let fake = fixture().await;
    let mut rt = paired(&fake).await;
    rt.set_viewport((1120., 1050.), 2.);
    frame(&mut rt);
    tap(&mut rt, "review-project");
    wait(&mut rt, "design", |rt| rt.find("proposal-7").is_some()).await;
    assert_eq!(rt.state.page, Page::Review);
    assert!(bounds(&rt, "sketch-pad")[2] >= 600.);
    tap(&mut rt, "proposal-8");
    wait(&mut rt, "conflict", |rt| {
        rt.state.review.sheet.as_ref().is_some_and(|s| s.conflict)
    })
    .await;
    assert!(rt.find("publish-design").is_none());
    assert!(rt.find("dismiss-design").is_some());
    tap(&mut rt, "proposal-7");
    wait(&mut rt, "merge", |rt| rt.find("publish-design").is_some()).await;
    assert!(!rt.a11y_json().contains("doNotExecute()"));
    let sheet = rt.state.review.sheet.as_ref().unwrap();
    assert!(sheet.preview.limited);
    assert!(sheet.doc.css.contains("#5533aa"));
    assert_eq!(sheet.doc.purposes["go"], "Begin");
    tap(&mut rt, "publish-design");
    assert!(!fake.methods().iter().any(|m| m == "design.save"));
    tap(&mut rt, "confirm-design");
    wait(&mut rt, "published review", |rt| {
        !rt.state.review.busy && rt.state.review.item == review::Item::Live
    })
    .await;
    let calls = fake.calls();
    let saves = calls
        .iter()
        .filter(|(method, _)| method == "design.save")
        .collect::<Vec<_>>();
    assert_eq!(saves.len(), 1);
    assert_eq!(saves[0].1["projectId"], "p");
    assert_eq!(saves[0].1["version"], 2);
    assert_eq!(saves[0].1["proposal"], 7);
    assert_eq!(saves[0].1["strokes"], json!([[[10, 20], [30, 40]]]));
    rt.update(|s, _| {
        let doc = &mut s.review.sheet.as_mut().unwrap().doc;
        for i in 0..499 {
            doc.purposes
                .insert(format!("field-{i}"), format!("Definition {i}"));
        }
    });
    tap(&mut rt, "purposes");
    assert!(rt.find("purpose-go").is_none());
    tap(&mut rt, "review-ids-next");
    assert_eq!(rt.state.review.sheet.as_ref().unwrap().purpose_page, 1);
    tap(&mut rt, "review-filter-ids");
    rt.paste("go");
    frame(&mut rt);
    assert_eq!(rt.state.review.sheet.as_ref().unwrap().purpose_page, 0);
    tap(&mut rt, "purpose-go");
    tap(&mut rt, "purpose-note");
    rt.key(KeyEvent::from(Key::Text("Start her".into())));
    frame(&mut rt);
    tap(&mut rt, "apply-purpose");
    assert_eq!(
        rt.state.review.sheet.as_ref().unwrap().doc.purposes["go"],
        "Start her"
    );
    tap(&mut rt, "back");
    tap(&mut rt, "review-project");
    assert_eq!(
        rt.state.review.sheet.as_ref().unwrap().doc.purposes["go"],
        "Start her"
    );
}
