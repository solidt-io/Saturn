//! Two authenticated connections to the same disposable project. The tablet
//! runs the actual Rune widget tree. A second window edits the published base.
use super::*;

pub(super) async fn exercise(rt: &mut Runtime<State>) {
    let peer = rt.state.saved.profiles[0]
        .pairing()
        .unwrap()
        .workspace("review-peer", true)
        .unwrap();
    peer.connect().await.unwrap();
    let route = peer.direct();
    let project = rt
        .state
        .current()
        .unwrap()
        .projects
        .values()
        .find(|p| p.name == "Test project")
        .unwrap()
        .id
        .clone();
    let mut pen: Vec<Vec<[u16; 2]>> = (0..498u16)
        .map(|row| (0..60u16).map(|x| [x * 6 + 40, row + 15]).collect())
        .collect();
    let initial = peer
        .request(
            &route,
            "design.save",
            json!({
                "projectId":project,"version":0,
                "html":"<main><button id='go'>Go</button></main>",
                "css":"#go {color: blue}","strokes":pen
            }),
        )
        .await
        .unwrap();
    assert_eq!(initial["version"], 1);
    rt.set_viewport((1100., 1180.), 1.);
    rt.update(|s, _| s.open_review());
    wait(rt, "tablet sketch", |rt| rt.find("sketch-pad").is_some()).await;
    assert_eq!(rt.state.review.project, project);
    let [x, y, w, h] = bounds(rt, "sketch-pad");
    assert!(w > 600.);
    rt.pointer_down(x + w * 0.5, y + h * 0.5);
    rt.pointer_move(x + w * 0.7, y + h * 0.7);
    rt.pointer_up(x + w * 0.8, y + h * 0.7);
    frame(rt);
    let doc = &rt.state.review.sheet.as_ref().unwrap().doc;
    assert_eq!(doc.strokes.len(), 499);
    let local = doc.strokes.last().unwrap().clone();
    pen.push(vec![[840, 640], [900, 690]]);
    peer.request(
        &route,
        "design.save",
        json!({
            "projectId":project,"version":1,"css":"#go {color: green}","strokes":pen
        }),
    )
    .await
    .unwrap();
    // Advance Rune's clock to exercise the foreground conditional poll.
    rt.frame(3.2);
    wait(rt, "independent CSS and sketch merge", |rt| {
        rt.state
            .review
            .sheet
            .as_ref()
            .is_some_and(|s| s.base.version == 2)
    })
    .await;
    let sheet = rt.state.review.sheet.as_ref().unwrap();
    assert_eq!(sheet.doc.strokes.len(), 500);
    assert_eq!(sheet.doc.strokes[499], local);
    assert_eq!(sheet.doc.css, "#go {color: green}");
    tap(rt, "purposes");
    tap(rt, "purpose-go");
    tap(rt, "purpose-note");
    rt.paste("Start a local session");
    frame(rt);
    peer.request(&route,"design.save",json!({
        "projectId":project,"version":2,"purposes":{"go":"Start a remote session","extra":"Plan"}
    })).await.unwrap();
    rt.frame(3.2);
    assert_eq!(
        rt.state.review.sheet.as_ref().unwrap().purpose.text,
        "Start a local session"
    );
    tap(rt, "apply-purpose");
    rt.frame(3.2);
    wait(rt, "tablet conflict controls", |rt| {
        rt.find("design-keep-local").is_some()
    })
    .await;
    assert!(rt.find("publish-design").is_none());
    tap(rt, "design-keep-local");
    tap(rt, "sketch");
    tap(rt, "publish-design");
    let before = peer
        .request(&route, "design.read", json!({"projectId":project}))
        .await
        .unwrap();
    assert_eq!(
        before["version"], 3,
        "resolving a difference must not publish"
    );
    tap(rt, "confirm-design");
    wait(rt, "tablet publication", |rt| {
        !rt.state.review.busy
            && rt
                .state
                .review
                .sheet
                .as_ref()
                .is_some_and(|s| s.base.version == 4)
    })
    .await;
    let after = peer
        .request(&route, "design.read", json!({"projectId":project}))
        .await
        .unwrap();
    assert_eq!(after["purposes"]["go"], "Start a local session");
    assert_eq!(after["purposes"]["extra"], "Plan");
    assert_eq!(after["strokes"].as_array().unwrap().len(), 500);
    assert_eq!(after["strokes"][499], json!(local));
    peer.close();
}
