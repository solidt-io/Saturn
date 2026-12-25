use std::{
    collections::HashSet,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use saturn_sdk::{
    ShowPlugins,
    gpui::{prelude::*, *},
    protocol::SessionStatus,
    store::{Group, Link, Session, Store},
};

pub struct Sidebar {
    store: Entity<Store>,
    folded: HashSet<SharedString>,
}

pub fn make(store: Entity<Store>, _: &mut Window, cx: &mut App) -> AnyView {
    cx.new(|cx| {
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(60)).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        })
        .detach();
        Sidebar {
            store,
            folded: HashSet::new(),
        }
    })
    .into()
}

fn ago(ms: i64) -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as i64;
    match (now - ms).max(0) / 60_000 {
        0 => "now".into(),
        m @ 1..60 => format!("{m}m"),
        m @ 60..1440 => format!("{}h", m / 60),
        m => format!("{}d", m / 1440),
    }
}

fn dot(color: u32) -> Div {
    div().size(px(7.)).rounded_full().flex_none().bg(rgb(color))
}

impl Sidebar {
    fn session(&self, s: &Session, on: bool, live: bool, away: Option<SharedString>, cx: &Context<Self>) -> impl IntoElement + use<> {
        let id = s.id.clone();
        let (color, state) = match s.info.status {
            _ if !live => (0x55555f, "offline"),
            _ if s.waiting => (0xffb454, "waiting for you"),
            SessionStatus::Running => (0x6aa9ff, "working"),
            SessionStatus::Idle => (0x5fbf7f, "idle"),
            SessionStatus::Exited => (0x55555f, "stopped"),
        };
        let meta = away.into_iter().chain([ago(s.info.last_activity).into()]);
        let meta = meta.collect::<Vec<SharedString>>().join(" · ");
        div()
            .id(id.clone())
            .role(Role::Button)
            .aria_label(format!("{}, {state}, {meta}", s.title))
            .aria_selected(on)
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(8.))
            .py(px(6.))
            .rounded(px(6.))
            .cursor_pointer()
            .when(on, |d| d.bg(rgb(0x2a2a32)))
            .hover(|d| d.bg(rgb(0x26262d)))
            .on_click(cx.listener(move |this, _, _, cx| this.store.update(cx, |s, cx| s.open(&id, cx))))
            .child(dot(color))
            .child(div().flex_1().min_w_0().truncate().child(s.title.clone()))
            .child(div().flex_none().text_size(px(11.)).text_color(rgb(0x8b8b96)).child(meta))
    }

    fn group(&self, g: &Group, cx: &Context<Self>) -> impl IntoElement + use<> {
        let store = self.store.read(cx);
        let now = store.active().map(|s| s.id.clone());
        let away = |s: &Session| {
            let m = store.machine(&s.machine).filter(|m| !m.key.is_empty());
            m.map(|m| m.name.clone())
        };
        let folded = self.folded.contains(&g.key);
        let shown = if folded { &[] } else { g.sessions.as_slice() };
        let rows: Vec<_> = shown
            .iter()
            .map(|s| self.session(s, now.as_ref() == Some(&s.id), store.is_open(&s.machine), away(s), cx))
            .collect();
        let empty = !folded && rows.is_empty();
        let key = g.key.clone();
        div()
            .flex()
            .flex_col()
            .gap(px(1.))
            .pb(px(8.))
            .child(
                div()
                    .id(SharedString::from(format!("project-{}", g.key)))
                    .role(Role::Button)
                    .aria_label(g.name.clone())
                    .aria_expanded(!folded)
                    .flex()
                    .gap(px(6.))
                    .px(px(8.))
                    .py(px(5.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .text_size(px(12.))
                    .text_color(rgb(0x8b8b96))
                    .hover(|d| d.bg(rgb(0x26262d)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.folded.remove(&key) {
                            this.folded.insert(key.clone());
                        }
                        cx.notify();
                    }))
                    .child(if folded { "▸" } else { "▾" })
                    .child(div().flex_1().min_w_0().truncate().child(g.name.clone())),
            )
            .children(rows)
            .when(empty, |d| {
                d.child(
                    div()
                        .px(px(8.))
                        .py(px(4.))
                        .text_size(px(12.))
                        .text_color(rgb(0x66666f))
                        .child("No threads"),
                )
            })
    }
}

impl Render for Sidebar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let cx: &Context<Self> = cx;
        let store = self.store.read(cx);
        let groups: Vec<_> = store.groups().iter().map(|g| self.group(g, cx)).collect();
        let machines = store.machines.iter().map(|m| {
            let (color, state) = match m.link {
                Link::Open => (0x5fbf7f, ""),
                Link::Connecting => (0xffb454, "connecting"),
                Link::Closed => (0xd05a5a, "offline"),
            };
            let why = m.problem.clone().filter(|_| m.link == Link::Closed);
            div()
                .flex()
                .flex_col()
                .px(px(8.))
                .py(px(3.))
                .text_size(px(12.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(dot(color))
                        .child(div().flex_1().min_w_0().truncate().child(m.name.clone()))
                        .child(div().text_color(rgb(0x8b8b96)).child(state)),
                )
                .children(why.map(|w| div().pl(px(15.)).text_size(px(11.)).text_color(rgb(0x8b8b96)).child(w)))
        });
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0x1c1c21))
            .text_color(rgb(0xe6e6ea))
            .text_size(px(13.))
            .child(
                div()
                    .id("projects")
                    .role(Role::Navigation)
                    .aria_label("Projects and threads")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p(px(10.))
                    .children(groups),
            )
            .child(
                div()
                    .flex_none()
                    .p(px(10.))
                    .border_t_1()
                    .border_color(rgb(0x2a2a32))
                    .children(machines)
                    .child(
                        div()
                            .id("plugins")
                            .role(Role::Button)
                            .aria_label("Plugins")
                            .mt(px(6.))
                            .px(px(8.))
                            .py(px(5.))
                            .rounded(px(6.))
                            .cursor_pointer()
                            .text_size(px(12.))
                            .text_color(rgb(0x8b8b96))
                            .hover(|d| d.bg(rgb(0x26262d)))
                            .on_click(|_, window, cx| window.dispatch_action(Box::new(ShowPlugins), cx))
                            .child("Plugins"),
                    ),
            )
    }
}
