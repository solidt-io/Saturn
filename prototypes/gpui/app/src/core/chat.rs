use std::collections::HashSet;

use saturn_sdk::{
    chat::{Chat as Talk, Item, Kind, Queued},
    gpui::{prelude::*, *},
    gpui_base::text::TextView,
    gpui_component::{
        input::{Input, InputEvent, InputState},
        message_scroller::{MessageScroller, MessageScrollerState},
    },
    protocol::{ApprovalDecision, ChatApproval, SessionView, Tone, ToolStatus},
    store::Store,
};

const MUTED: u32 = 0x8b8b96;
const LINE: u32 = 0x3a3a44;
const PANEL: u32 = 0x1c1c21;

pub struct Chat {
    store: Entity<Store>,
    session: Option<SharedString>,
    /// Tools and thoughts the user opened.
    open: HashSet<SharedString>,
    scroller: Entity<MessageScrollerState>,
    draft: Entity<InputState>,
}

pub fn make(store: Entity<Store>, window: &mut Window, cx: &mut App) -> AnyView {
    cx.new(|cx| Chat::new(store, window, cx)).into()
}

fn button(id: impl Into<ElementId>, label: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .px(px(10.))
        .py(px(4.))
        .rounded(px(6.))
        .border_1()
        .border_color(rgb(LINE))
        .cursor_pointer()
        .hover(|d| d.bg(rgb(0x2a2a32)))
        .child(label)
}

fn pre(text: SharedString) -> Div {
    div()
        .w_full()
        .p(px(10.))
        .rounded(px(6.))
        .bg(rgb(0x111114))
        .font_family("monospace")
        .text_size(px(12.))
        .child(text)
}

/// The end of a long output, which is where the result is.
fn tail(text: &SharedString) -> SharedString {
    const LINES: usize = 200;
    match text.rmatch_indices('\n').nth(LINES) {
        Some((at, _)) => format!("…{}", &text[at..]).into(),
        None => text.clone(),
    }
}

impl Chat {
    fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let draft = cx.new(|cx| InputState::new(window, cx).placeholder("Message the agent"));
        cx.observe(&store, |this, _, cx| this.sync(cx)).detach();
        cx.subscribe_in(&draft, window, |this, _, event, window, cx| {
            if let InputEvent::PressEnter { .. } = event {
                this.submit(window, cx);
            }
        })
        .detach();
        let s = store.read(cx);
        let (session, n) = (s.active().map(|s| s.id.clone()), s.chat().map_or(0, |c| c.items.len()));
        Self {
            store,
            session,
            open: HashSet::new(),
            scroller: cx.new(|cx| MessageScrollerState::new(n, cx)),
            draft,
        }
    }

    fn sync(&mut self, cx: &mut Context<Self>) {
        let s = self.store.read(cx);
        let (id, n) = (s.active().map(|s| s.id.clone()), s.chat().map_or(0, |c| c.items.len()));
        let same = id == self.session;
        if !same {
            self.session = id;
            self.open.clear();
        }
        self.scroller.update(cx, |s, cx| match n.checked_sub(s.item_count()) {
            Some(0) if same => {}
            Some(added) if same => {
                s.append(added, cx);
            }
            _ => s.reset(n, cx),
        });
        cx.notify();
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.draft.read(cx).value().trim().to_owned();
        if !text.is_empty() && self.store.update(cx, |s, cx| s.send(text, cx)) {
            self.draft.update(cx, |d, cx| d.set_value("", window, cx));
            self.scroller.update(cx, |s, cx| s.scroll_to_end(cx));
        }
    }

    fn fold(&self, item: &Item, color: u32, head: SharedString, body: Vec<SharedString>, cx: &Context<Self>) -> AnyElement {
        let open = self.open.contains(&item.id);
        let id = item.id.clone();
        let line = div()
            .id(item.id.clone())
            .role(Role::Button)
            .aria_label(head.clone())
            .aria_expanded(open)
            .flex()
            .gap(px(8.))
            .cursor_pointer()
            .text_size(px(13.))
            .text_color(rgb(color))
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.open.remove(&id) {
                    this.open.insert(id.clone());
                }
                cx.notify();
            }))
            .child(if open { "▾" } else { "▸" })
            .child(div().flex_1().min_w_0().truncate().child(head));
        div()
            .w_full()
            .max_w(px(820.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(line)
            .when(open, |d| d.children(body.into_iter().filter(|b| !b.is_empty()).map(pre)))
            .into_any_element()
    }

    fn row(&self, i: usize, cx: &Context<Self>) -> AnyElement {
        let Some((chat, it)) = self.store.read(cx).chat().and_then(|c| Some((c, c.items.get(i)?))) else {
            return div().into_any_element();
        };
        let row = div().w_full().px(px(24.)).py(px(8.)).flex().flex_col();
        let text = || TextView::markdown(it.id.clone(), it.text.clone());
        let live = chat.busy && i + 1 == chat.items.len();
        match &it.kind {
            Kind::User { images } => {
                let bubble = div().max_w(px(620.)).px(px(14.)).py(px(8.)).rounded(px(12.)).bg(rgb(0x2a2a32));
                let images = (*images > 0).then(|| {
                    let label = if *images == 1 {
                        "1 image".into()
                    } else {
                        format!("{images} images")
                    };
                    div().text_size(px(12.)).text_color(rgb(MUTED)).child(label)
                });
                let said = (!it.text.is_empty()).then(text);
                row.items_end().child(bubble.children(images).children(said))
            }
            Kind::Assistant => row.child(div().w_full().max_w(px(820.)).child(text())),
            Kind::Reasoning if it.text.is_empty() && !live => return div().into_any_element(),
            Kind::Reasoning => {
                let head = if live { "Thinking…" } else { "Thought" };
                row.child(self.fold(it, MUTED, head.into(), vec![it.text.clone()], cx))
            }
            Kind::Tool {
                name,
                summary,
                detail,
                status,
            } => {
                let (color, end) = match status {
                    ToolStatus::Running => (0x6aa9ff, " …"),
                    ToolStatus::Done => (MUTED, ""),
                    ToolStatus::Error => (0xe07070, " (failed)"),
                };
                let head = format!("{name}  {}{end}", summary.lines().next().unwrap_or_default());
                row.child(self.fold(it, color, head.into(), vec![detail.clone(), tail(&it.text)], cx))
            }
            Kind::Notice(tone) => {
                let color = if *tone == Tone::Error { 0xe07070 } else { MUTED };
                row.child(div().text_size(px(13.)).text_color(rgb(color)).child(it.text.clone()))
            }
        }
        .into_any_element()
    }

    fn approval(&self, a: &ChatApproval, cx: &Context<Self>) -> AnyElement {
        let decide = |label: &'static str, decision: ApprovalDecision| {
            let id = a.id.clone();
            button(SharedString::from(format!("{label}-{id}")), label)
                .on_click(cx.listener(move |this, _, _, cx| this.store.update(cx, |s, cx| s.approve(&id, decision, cx))))
        };
        let buttons = div().flex().gap(px(8.));
        let card = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(12.))
            .rounded(px(10.))
            .border_1()
            .border_color(rgb(0xffb454))
            .bg(rgb(PANEL))
            .child(a.title.clone());
        if a.questions.is_empty() {
            let detail: SharedString = a.detail.clone().into();
            return card
                .when(!a.title.contains(detail.as_ref()), |d| {
                    d.child(
                        div()
                            .id(SharedString::from(format!("detail-{}", a.id)))
                            .max_h(px(180.))
                            .overflow_y_scroll()
                            .child(pre(detail)),
                    )
                })
                .child(
                    buttons
                        .child(decide("Allow", ApprovalDecision::Allow))
                        .child(decide("Always", ApprovalDecision::Always))
                        .child(decide("Deny", ApprovalDecision::Deny)),
                )
                .into_any_element();
        }
        card.children(a.questions.iter().map(|q| div().child(q.question.clone())))
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(MUTED))
                    .child("Questions can only be answered in the ordinary Saturn window for now."),
            )
            .child(buttons.child(decide("Skip", ApprovalDecision::Deny)))
            .into_any_element()
    }

    fn queued(&self, i: usize, q: &Queued, chat: &Talk, cx: &Context<Self>) -> impl IntoElement + use<> {
        let id = q.id;
        let state = match (i, chat.sending, chat.held) {
            (0, true, _) => "Sending",
            (0, _, true) => "Not confirmed",
            _ => "Waiting",
        };
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .text_size(px(12.))
            .child(div().text_color(rgb(MUTED)).child(state))
            .child(div().flex_1().min_w_0().truncate().child(q.text.clone()))
            .when(!chat.sending, |d| {
                d.child(
                    button(("now", id), "Send now")
                        .on_click(cx.listener(move |this, _, _, cx| this.store.update(cx, |s, cx| s.send_now(id, cx)))),
                )
                .child(
                    button(("drop", id), "Remove")
                        .on_click(cx.listener(move |this, _, _, cx| this.store.update(cx, |s, cx| s.unqueue(id, cx)))),
                )
            })
    }

    fn body(&self, cx: &Context<Self>) -> AnyElement {
        let this = cx.entity();
        let s = self.store.read(cx);
        let hint = |t: SharedString| {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .p(px(24.))
                .text_color(rgb(MUTED))
                .child(t)
                .into_any_element()
        };
        let Some(session) = s.active() else {
            return hint("Choose a thread on the left.".into());
        };
        if session.info.view == SessionView::Terminal {
            return hint("This thread is a terminal. Open it in the ordinary Saturn window.".into());
        }
        let Some(chat) = s.chat().filter(|c| c.ready) else {
            return hint(if s.is_open(&session.machine) {
                "Loading the conversation…".into()
            } else {
                "The machine is offline.".into()
            });
        };
        if chat.items.is_empty() && !chat.busy {
            return hint("No messages yet.".into());
        }
        MessageScroller::new("transcript", self.scroller.clone(), move |i, _, cx| {
            this.update(cx, |t, cx| t.row(i, cx))
        })
        .scrollbar(true)
        .with_row_style(StyleRefinement::default().pb_0())
        .flex_1()
        .into_any_element()
    }

    fn foot(&self, cx: &Context<Self>) -> Option<Div> {
        let s = self.store.read(cx);
        let session = s.active().filter(|s| s.info.view == SessionView::Chat)?;
        let chat = s.chat();
        let busy = chat.is_some_and(|c| c.busy);
        let away = (!s.is_open(&session.machine)).then_some("The machine is offline. The latest messages may be missing.");
        let muted = || div().text_size(px(12.)).text_color(rgb(MUTED));
        let stop = button("stop", "Stop").on_click(cx.listener(|this, _, _, cx| this.store.update(cx, |s, cx| s.interrupt(cx))));
        let state = div()
            .flex()
            .items_center()
            .child(muted().flex_1().child(if chat.is_some_and(|c| c.approvals.is_empty()) {
                "Working…"
            } else {
                "Waiting for you"
            }))
            .child(stop.text_size(px(12.)));
        let agent = session
            .info
            .model_label
            .as_ref()
            .or(session.info.model.as_ref())
            .or(session.info.agent.as_ref());
        let place = [
            s.machine(&session.machine).map(|m| m.name.to_string()),
            session.info.branch.clone(),
            agent.cloned(),
        ];
        let input = div()
            .px(px(12.))
            .py(px(10.))
            .rounded(px(10.))
            .border_1()
            .border_color(rgb(LINE))
            .bg(rgb(PANEL))
            .child(Input::new(&self.draft).appearance(false));
        Some(
            div()
                .p(px(16.))
                .flex_none()
                .flex()
                .flex_col()
                .gap(px(8.))
                .children(away.map(|t| muted().text_color(rgb(0xffb454)).child(t)))
                .children(chat.iter().flat_map(|c| &c.approvals).map(|a| self.approval(a, cx)))
                .children(
                    chat.iter()
                        .flat_map(|c| c.queue.iter().enumerate().map(|(i, q)| self.queued(i, q, c, cx))),
                )
                .when(busy, |d| d.child(state))
                .child(input)
                .child(muted().child(place.into_iter().flatten().collect::<Vec<_>>().join(" · "))),
        )
    }
}

impl Render for Chat {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0x16161a))
            .text_color(rgb(0xe6e6ea))
            .text_size(px(14.))
            .child(self.body(cx))
            .children(self.foot(cx))
    }
}
