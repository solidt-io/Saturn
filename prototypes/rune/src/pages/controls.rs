//! Shared Rune UI building blocks for Saturn and the standalone member app.
use super::*;

pub(super) fn line() -> El {
    row().center_y().gap(8.).min_w(0.)
}
pub(super) fn flex(e: El) -> El {
    e.grow(1.).min_h(0.).min_w(0.).shrink()
}
pub(super) fn scroll(key: &str) -> El {
    flex(
        col()
            .key(key.to_owned())
            .w_full()
            .scroll(ScrollSpec::default()),
    )
}
pub(super) fn rule(t: &Appearance) -> El {
    el().w_full().h(1.).fill(c(t.divider))
}
pub(super) fn pane() -> El {
    col().w_full().h_full().min_w(0.).min_h(0.)
}
pub(super) fn panel(t: &Appearance) -> El {
    col()
        .padding(16.)
        .gap(10.)
        .radius(12.)
        .border(1., c(t.border))
        .fill(c(t.panel).alpha(0.65))
}
pub(super) fn btn(t: &Appearance, key: impl Into<String>, name: &str) -> El {
    line()
        .key(key.into())
        .label(name.to_owned())
        .role("button")
        .focusable(true)
        .h(30.)
        .px(10.)
        .gap(6.)
        .radius(16.)
        .hover(c(t.hover))
}
pub(super) fn chip(t: &Appearance, name: impl Into<String>, color: u32) -> El {
    line()
        .px(7.)
        .h(19.)
        .radius(8.)
        .fill(c(color).alpha(0.12))
        .child(label(name, t.meta_font, 500., color).truncate())
}
pub(super) fn tool(t: &Appearance, key: impl Into<String>, glyph: &str, name: &str) -> El {
    btn(t, key, name)
        .w(30.)
        .px(0.)
        .center()
        .child(icon(glyph, 15., t.muted))
}
pub(super) fn button(t: &Appearance, key: impl Into<String>, name: &str, on: bool) -> El {
    let mut b = btn(t, key, name);
    if on {
        b = b.fill(c(t.selected)).border(1., c(t.accent).alpha(0.26));
    }
    b.child(label(name, t.small_font, 500., if on { t.text } else { t.muted }).truncate())
}
pub(super) fn primary(t: &Appearance, key: impl Into<String>, glyph: &str, name: &str) -> El {
    btn(t, key, name)
        .fill(c(t.selected))
        .border(1., c(t.accent).alpha(0.3))
        .child(icon(glyph, 14., t.text))
        .child(label(name, t.small_font, 600., t.text).truncate())
}
pub(super) fn input(
    t: &Appearance,
    key: &str,
    name: &str,
    value: &TextEdit,
    edit: impl Fn(&mut State) -> &mut TextEdit + 'static,
) -> El {
    text_input(value, TextStyle::new(t.sidebar_font, 400.))
        .key(key.to_owned())
        .label(name.to_owned())
        .color(c(t.text))
        .placeholder(name.to_owned(), c(t.dim))
        .fill(c(t.side).alpha(0.72))
        .border(1., c(t.border))
        .radius(8.)
        .h(34.)
        .px(10.)
        .py(7.)
        .min_w(0.)
        .single_line()
        .on_edit(edit)
}
pub(super) fn area(
    t: &Appearance,
    key: &str,
    name: &str,
    value: &TextEdit,
    edit: impl Fn(&mut State) -> &mut TextEdit + 'static,
) -> El {
    area_with(t, key, name, value, edit, std::convert::identity)
}

/// The input needs its natural text height inside a bounded viewport. A
/// fixed height on the input itself loses the last lines and the IME caret.
/// Bind handlers on the input, before inserting the scroll container.
pub(super) fn area_with(
    t: &Appearance,
    key: &str,
    name: &str,
    value: &TextEdit,
    edit: impl Fn(&mut State) -> &mut TextEdit + 'static,
    bind: impl FnOnce(El) -> El,
) -> El {
    let field = text_input(value, TextStyle::new(t.chat_font, 400.).lh(21.))
        .key(key.to_owned())
        .label(name.to_owned())
        .color(c(t.text))
        .placeholder(name.to_owned(), c(t.dim))
        .reveal_caret_on_focus(true)
        .wrap_anywhere()
        .min_h_frac(1.)
        .padding(10.)
        .w_full()
        .on_edit(edit);
    col()
        .key(format!("{key}-viewport"))
        .fill(c(t.side).alpha(0.72))
        .border(1., c(t.border))
        .radius(8.)
        .h(120.)
        .min_w(0.)
        .scroll(ScrollSpec { stick_bottom: false })
        .child(bind(field))
}
pub(super) fn note(t: &Appearance, text: &str) -> El {
    label(text, 13., 400., t.muted).wrap()
}
pub(super) fn hint(t: &Appearance, text: &str) -> El {
    label(text, t.small_font, 500., t.muted).truncate()
}
pub(super) fn dialog(
    t: &Appearance,
    key: &str,
    caption: &str,
    body: El,
    buttons: El,
    close: fn(&mut State),
) -> El {
    let top = line()
        .w_full()
        .child(label(caption, 16., 600., t.text).grow(1.).truncate())
        .child(tool(t, "page-close", "x", "Close").on_press(close));
    col()
        .pin(Some(0.), Some(0.), Some(0.), Some(0.))
        .center()
        .fill(Color::BLACK.alpha(0.34))
        .key(key.to_owned())
        .role("dialog")
        .label(caption.to_owned())
        .modal(true, close)
        .child(
            panel(t)
                .w(584.)
                .max_w_frac(0.95)
                .max_h_frac(0.94)
                .fill(c(t.elevated))
                .child(top)
                .child(body.shrink().min_h(0.).scroll(ScrollSpec::default()))
                .child(rule(t))
                .child(buttons),
        )
}
pub(super) fn cycle<'a>(values: impl IntoIterator<Item = &'a str>, value: &str) -> String {
    let mut values = values.into_iter();
    let first = values.next().unwrap_or_default();
    if first != value {
        values.any(|x| x == value);
    }
    values.next().unwrap_or(first).to_owned()
}
