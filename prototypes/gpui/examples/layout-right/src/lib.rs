//! Moves the sidebar to the right, lets it be hidden, and adds a bar on top.

use gpui::{prelude::*, *};
use saturn_sdk::{LAYOUT, Parts, gpui_plug};

gpui_plug::export! { LAYOUT => |parts, _, cx| cx.new(|cx| Layout::new(parts, cx)).into() }

struct Layout {
    parts: Parts,
    wide: bool,
}

impl Layout {
    fn new(parts: Parts, cx: &mut Context<Self>) -> Self {
        cx.observe(&parts.store, |_, _, cx| cx.notify()).detach();
        Self { parts, wide: false }
    }
}

impl Render for Layout {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let chat = self.parts.chat.read(cx).view();
        let sidebar = self.parts.sidebar.read(cx).view().filter(|_| !self.wide);
        let title = self.parts.store.read(cx).active().map(|s| s.title.clone()).unwrap_or_default();
        let toggle = div()
            .id("wide")
            .px(px(8.))
            .py(px(4.))
            .rounded(px(6.))
            .bg(rgb(0x5a4391))
            .on_click(cx.listener(|this, _, _, cx| {
                this.wide = !this.wide;
                cx.notify();
            }))
            .child(if self.wide { "Show sessions" } else { "Hide sessions" });
        let bar = div()
            .h(px(40.))
            .flex_none()
            .px(px(16.))
            .flex()
            .items_center()
            .bg(rgb(0x3b2a63))
            .text_size(px(13.))
            .child(div().flex_1().child(title))
            .child(toggle);
        let body = div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .children(chat.map(|v| div().flex_1().min_w_0().h_full().child(v)))
            .children(sidebar.map(|v| div().w(px(300.)).h_full().flex_none().child(v)));
        div().size_full().flex().flex_col().child(bar).child(body)
    }
}
