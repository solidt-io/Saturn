use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::Result;
use saturn_sdk::{
    gpui::{
        AnyWindowHandle, App, AsyncApp, Entity, Keystroke, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput,
        ScrollDelta, ScrollEvent, Window, point, px,
    },
    store::Store,
};
use serde_json::{Value, json};

/// One JSON line per milestone; bench/run.ts reads them and measures memory from outside.
pub fn report(name: &str, mut data: Value) {
    let at = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs_f64() * 1000.;
    data["name"] = name.into();
    data["at"] = at.into();
    println!("{data}");
}

pub async fn frame(w: AnyWindowHandle, cx: &mut AsyncApp) -> Result<Instant> {
    let (tx, rx) = async_channel::bounded(1);
    w.update(cx, |_, window, _| {
        window.on_next_frame(move |_, _| {
            let _ = tx.try_send(Instant::now());
        })
    })?;
    Ok(rx.recv().await?)
}

async fn frames(w: AnyWindowHandle, ms: u64, cx: &mut AsyncApp, mut step: impl FnMut(f32, &mut Window, &mut App)) -> Result<Vec<f64>> {
    let start = frame(w, cx).await?;
    let mut last = start;
    let mut all = Vec::new();
    while last - start < Duration::from_millis(ms) {
        let t = (last - start).as_secs_f32() * 1000.;
        w.update(cx, |_, window, cx| step(t, window, cx))?;
        let now = frame(w, cx).await?;
        all.push((now - last).as_secs_f64() * 1000.);
        last = now;
    }
    Ok(all)
}

/// User and system time of this process in ms, from every thread.
fn cpu() -> f64 {
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
    let rest: Vec<&str> = stat.rsplit(") ").next().unwrap_or("").split(' ').collect();
    let tick = |i: usize| rest.get(i).and_then(|x| x.parse::<f64>().ok()).unwrap_or(0.);
    (tick(11) + tick(12)) * 10.
}

pub async fn run(w: AnyWindowHandle, store: Option<Entity<Store>>, cx: &mut AsyncApp) -> Result<()> {
    let sleep = |ms: u64, cx: &AsyncApp| cx.background_executor().timer(Duration::from_millis(ms));
    frame(w, cx).await?;
    frame(w, cx).await?;
    report("usable", json!({}));
    let Some(store) = store else {
        sleep(8000, cx).await;
        report("done", json!({}));
        return Ok(());
    };

    while !store.read_with(cx, |s, _| s.chat().is_some_and(|c| c.ready)) {
        sleep(5, cx).await;
    }
    let ids: Vec<_> = store.read_with(cx, |s, _| s.sessions.iter().map(|s| s.id.clone()).collect());
    if ids.len() > 1 {
        store.update(cx, |s, cx| s.open(&ids[1], cx));
        sleep(1000, cx).await;
        let t = Instant::now();
        store.update(cx, |s, cx| s.open(&ids[0], cx));
        frame(w, cx).await?;
        frame(w, cx).await?;
        report("opened", json!({ "ms": t.elapsed().as_secs_f64() * 1000. }));
    }
    sleep(8000, cx).await;
    report("settled", json!({}));
    sleep(1000, cx).await;

    let size = w.update(cx, |_, window, _| window.viewport_size())?;
    let middle = point(size.width * 0.6, size.height * 0.5);
    let idle = frames(w, 3000, cx, |_, _, _| {}).await?;
    let cpu0 = cpu();
    let mut last = 0.;
    let scroll = frames(w, 5000, cx, |t, window, cx| {
        let delta = ScrollDelta::Pixels(point(px(0.), px((t - last) * 3.)));
        last = t;
        let event = ScrollEvent {
            position: middle,
            delta,
            modifiers: Modifiers::default(),
            touch_phase: Default::default(),
            source: Default::default(),
        };
        window.dispatch_event(PlatformInput::Scroll(event), cx);
    })
    .await?;
    report("scrolled", json!({ "idle": idle, "scroll": scroll, "cpu": cpu() - cpu0 }));

    let box_ = point(size.width * 0.6, size.height - px(91.));
    w.update(cx, |_, window, cx| {
        let modifiers = Modifiers::default();
        let button = MouseButton::Left;
        window.dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent {
                button,
                position: box_,
                modifiers,
                click_count: 1,
                first_mouse: false,
            }),
            cx,
        );
        window.dispatch_event(
            PlatformInput::MouseUp(MouseUpEvent {
                button,
                position: box_,
                modifiers,
                click_count: 1,
            }),
            cx,
        );
    })?;
    let mut typing = Vec::new();
    for _ in 0..40 {
        frame(w, cx).await?;
        let t = Instant::now();
        w.update(cx, |_, window, cx| {
            window.dispatch_keystroke(Keystroke::parse("a").expect("a key"), cx)
        })?;
        w.update(cx, |_, window, cx| window.draw(cx).clear(cx))?;
        typing.push(t.elapsed().as_secs_f64() * 1000.);
    }
    report("typed", json!({ "typing": typing }));
    sleep(8000, cx).await;
    report("done", json!({}));
    Ok(())
}
