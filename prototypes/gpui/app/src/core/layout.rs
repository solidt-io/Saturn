use saturn_sdk::{
    Parts,
    gpui::{prelude::*, *},
};

pub struct Layout(Parts);

pub fn make(parts: Parts, _: &mut Window, cx: &mut App) -> AnyView {
    cx.new(|_| Layout(parts)).into()
}

impl Render for Layout {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let sidebar = self.0.sidebar.read(cx).view();
        let chat = self.0.chat.read(cx).view();
        let wide = chat.is_none();
        div()
            .size_full()
            .flex()
            .children(sidebar.map(|v| {
                div()
                    .h_full()
                    .map(|d| if wide { d.flex_1() } else { d.w(px(260.)).flex_none() })
                    .border_r_1()
                    .border_color(rgb(0x2a2a32))
                    .child(v)
            }))
            .children(chat.map(|v| div().flex_1().min_w_0().h_full().child(v)))
    }
}
