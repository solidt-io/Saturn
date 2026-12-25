//! Takes the chat over: a plain monospace log with a filter, where a click folds a message.

use std::collections::HashSet;

use gpui::{prelude::*, *};
use saturn_sdk::{
    CHAT,
    chat::{Item, Kind},
    gpui_component::{
        input::{Input, InputEvent, InputState},
        message_scroller::{MessageScroller, MessageScrollerState},
    },
    gpui_plug,
    store::Store,
};

gpui_plug::export! { CHAT => |store, window, cx| cx.new(|cx| Terminal::new(store, window, cx)).into() }

fn mine(it: &Item) -> bool {
    matches!(it.kind, Kind::User { .. })
}

struct Terminal {
    store: Entity<Store>,
    session: Option<SharedString>,
    mine: bool,
    folded: HashSet<usize>,
    rows: Vec<usize>,
    scroller: Entity<MessageScrollerState>,
    draft: Entity<InputState>,
}

impl Terminal {
    fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let draft = cx.new(|cx| InputState::new(window, cx).placeholder("type and press enter"));
        cx.observe(&store, |this, _, cx| this.show(cx)).detach();
        cx.subscribe_in(&draft, window, |this, draft, event, window, cx| {
            if let InputEvent::PressEnter { .. } = event {
                let text = draft.read(cx).value().trim().to_owned();
                if this.store.update(cx, |s, cx| s.send(text, cx)) {
                    draft.update(cx, |d, cx| d.set_value("", window, cx));
                }
            }
        })
        .detach();
        let mut this = Self {
            session: None,
            store,
            mine: false,
            folded: HashSet::new(),
            rows: Vec::new(),
            scroller: cx.new(|cx| MessageScrollerState::new(0, cx)),
            draft,
        };
        this.show(cx);
        this
    }

    fn show(&mut self, cx: &mut Context<Self>) {
        let s = self.store.read(cx);
        let id = s.active().map(|s| s.id.clone());
        if id != self.session {
            self.session = id;
            self.folded.clear();
        }
        let items = s.chat().map_or(&[][..], |c| &c.items);
        self.rows = (0..items.len()).filter(|i| !self.mine || mine(&items[*i])).collect();
        let n = self.rows.len();
        self.scroller.update(cx, |s, cx| s.reset(n, cx));
        cx.notify();
    }

    fn row(&self, at: usize, cx: &mut Context<Self>) -> AnyElement {
        let chat = self.store.read(cx).chat();
        let Some((i, it)) = self.rows.get(at).and_then(|i| Some((*i, chat?.items.get(*i)?))) else {
            return div().into_any_element();
        };
        let text = match &it.kind {
            Kind::Tool { name, summary, .. } => format!("{name} {summary}\n{}", it.text),
            _ => it.text.to_string(),
        };
        let mut lines = text.lines().filter(|l| !l.is_empty()).map(str::to_owned);
        let lines: Vec<String> = match self.folded.contains(&i) {
            true => lines.next().map(|l| format!("{l} …")).into_iter().collect(),
            false => lines.collect(),
        };
        let (color, mark) = match &it.kind {
            Kind::User { .. } => (rgb(0xffb454), ">"),
            Kind::Assistant => (rgb(0x9be8ae), "·"),
            _ => (rgb(0x4f8f61), "$"),
        };
        div()
            .id(i)
            .w_full()
            .flex()
            .items_start()
            .px(px(12.))
            .py(px(3.))
            .gap(px(12.))
            .hover(|d| d.bg(rgb(0x0f1a12)))
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.folded.remove(&i) {
                    this.folded.insert(i);
                }
                this.scroller.update(cx, |s, cx| s.remeasure(cx));
                cx.notify();
            }))
            .child(div().w(px(48.)).flex_none().text_color(rgb(0x2f6b3f)).child(i.to_string()))
            .child(div().w(px(12.)).flex_none().text_color(color).child(mark))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .text_color(color)
                    .children(lines.into_iter().map(|l| div().child(l))),
            )
            .into_any_element()
    }
}

impl Render for Terminal {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity();
        let line = rgb(0x16301d);
        let mine = div()
            .id("mine")
            .text_color(rgb(0xffb454))
            .on_click(cx.listener(|this, _, _, cx| {
                this.mine = !this.mine;
                this.show(cx);
            }))
            .child(if self.mine { "[show all]" } else { "[only mine]" });
        let s = self.store.read(cx);
        let title = s.active().map(|s| s.title.clone()).unwrap_or_default();
        let state = if s.chat().is_some_and(|c| c.busy) { ", working" } else { "" };
        let head = div()
            .p(px(8.))
            .flex()
            .flex_none()
            .border_b_1()
            .border_color(line)
            .child(div().flex_1().child(format!("{title}: {} rows{state}", self.rows.len())))
            .child(mine);
        let list = MessageScroller::new("log", self.scroller.clone(), move |at, _, cx| {
            this.update(cx, |t, cx| t.row(at, cx))
        });
        let input = div()
            .p(px(10.))
            .gap(px(8.))
            .flex()
            .flex_none()
            .items_center()
            .border_t_1()
            .border_color(line)
            .child("$")
            .child(div().flex_1().child(Input::new(&self.draft).appearance(false)));
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0x050a06))
            .font_family("monospace")
            .text_size(px(13.))
            .text_color(rgb(0x9be8ae))
            .child(head)
            .child(list.scrollbar(true).flex_1())
            .child(input)
    }
}
