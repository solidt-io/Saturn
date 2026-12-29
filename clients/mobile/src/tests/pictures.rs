use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use std::io::Cursor;

#[tokio::test]
async fn stored_previews_are_bounded_and_file_paths_require_a_tap_on_this_chat() {
    let wire: Value = serde_json::from_str(WIRE).unwrap();
    let mut png = Cursor::new(Vec::new());
    image::RgbaImage::new(4, 2)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let upload = json!({"mediaType":"image/png","data":STANDARD.encode(png.into_inner())});
    let fake = Fake::start("fixture", move |method, p| match method {
        "hello" => Reply::ok(wire["hello"].clone()),
        "sessions.list" => Reply::ok(wire["sessions"].clone()),
        "projects.list" => Reply::ok(wire["projects"].clone()),
        "agents.list" | "hub.environments" | "chat.statuses" => Reply::ok(json!([])),
        "app.get" => Reply::ok(json!({})),
        "chat.get" => Reply::ok(json!({"sessionId":"chat","busy":false,"ready":true, "approvals":[], "items":[
            {"id":"sender","kind":"user","text":"View attachments","images":["first","second","third","fourth","last"]},
            {"id":"reply","kind":"assistant","text":"![ok](my%20diagram.png) ![external](https://desktop.test/a.png) ![remote](%2F%2Fremote/image.png) ![escape](a%0Ab) ![url](http%3A//evil.test/x)"}
        ]})),
        "images.get" => Reply::ok(upload.clone()),
        "images.file" => {
            assert_eq!(p, &json!({"id":"chat","path":"my diagram.png"}));
            Reply::ok(upload.clone())
        }
        _ => Reply::err("missing route"),
    }).await;
    let mut rt = paired(&fake).await;
    rt.set_viewport((834., 1700.), 1.);
    frame(&mut rt);
    tap(&mut rt, "thread-chat");
    let stored = crate::pictures::Picture {
        item: "sender".into(),
        source: crate::pictures::Source::Stored("fourth".into()),
    };
    wait(&mut rt, "bounded automatic thumbnails", |rt| {
        rt.state.pictures.image(&stored).is_some()
    })
    .await;
    assert_eq!(
        fake.methods().iter().filter(|m| *m == "images.get").count(),
        4
    );
    assert!(!fake.methods().iter().any(|m| m == "images.file"));
    assert!(rt.find("picture-reply-1").is_none());
    tap(&mut rt, "picture-reply-0");
    wait(&mut rt, "file preview", |rt| {
        rt.find("full-image").is_some()
    })
    .await;
    assert_eq!(
        fake.methods()
            .iter()
            .filter(|m| *m == "images.file")
            .count(),
        1
    );
    tap(&mut rt, "full-image");
    tap(&mut rt, "picture-sender-0");
    assert!(rt.find("full-image").is_some());
    rt.update(|s, _| s.close_chat());
    frame(&mut rt);
    assert!(rt.state.pictures.open.is_none());
    assert!(rt.state.pictures.image(&stored).is_none());
}
