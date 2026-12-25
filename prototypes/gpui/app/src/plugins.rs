//! The list of plugins. It belongs to the app itself, so no plugin and no choice can take it away from the user.

use std::collections::HashSet;

use saturn_sdk::{
    gpui::{prelude::*, *},
    gpui_component::{Disableable, Sizable, switch::Switch},
    gpui_plug::{Listed, Offer, Part, Plugins, State},
};

const MUTED: u32 = 0x8b8b96;
const LINE: u32 = 0x3a3a44;

pub struct List {
    plugins: Entity<Plugins>,
    folded: HashSet<SharedString>,
    focus: FocusHandle,
}

pub struct Close;

impl EventEmitter<Close> for List {}

impl Focusable for List {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn button(label: &'static str) -> Stateful<Div> {
    div()
        .id(label)
        .role(Role::Button)
        .aria_label(label)
        .flex_none()
        .px(px(10.))
        .py(px(4.))
        .rounded(px(6.))
        .border_1()
        .border_color(rgb(LINE))
        .cursor_pointer()
        .hover(|d| d.bg(rgb(0x2a2a32)))
        .child(label)
}

fn note(state: &State) -> Option<String> {
    match state {
        State::Replaced(by) => Some(format!("Replaced by {by}")),
        State::StandsIn(by) => Some(format!("Used because {by} does not work")),
        State::Broken => Some("Does not work".into()),
        State::On | State::Off => None,
    }
}

impl List {
    pub fn new(plugins: Entity<Plugins>, cx: &mut Context<Self>) -> Self {
        cx.observe(&plugins, |_, _, cx| cx.notify()).detach();
        Self {
            plugins,
            folded: HashSet::new(),
            focus: cx.focus_handle(),
        }
    }

    /// The state of a part and the switch for it.
    fn switch(&self, l: &Listed, p: &Part, cx: &Context<Self>) -> impl IntoElement + use<> {
        let (file, slot) = (l.file.clone(), p.slot.clone());
        let on = p.state.is_on();
        let note = note(&p.state).or_else(|| (p.fixed && on).then(|| "Can only be replaced".into()));
        let switch = Switch::new(SharedString::from(format!("{} {slot}", l.file.as_deref().unwrap_or_default())))
            .small()
            .accessibility_label(format!("{}, {}", l.name, p.title))
            .checked(on)
            .disabled(p.fixed && on)
            .on_change(cx.listener(move |this, on: &bool, _, cx| {
                this.plugins.update(cx, |all, cx| all.turn(file.as_deref(), &slot, *on, cx));
            }));
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.))
            .children(note.map(|n| div().text_size(px(12.)).text_color(rgb(MUTED)).child(n)))
            .child(switch)
    }

    /// A plugin with one part is a line with a switch. Others fold out to a line for each part.
    fn plugin(&self, l: &Listed, cx: &Context<Self>) -> impl IntoElement + use<> {
        let one = match l.parts.as_slice() {
            [p] if l.file.is_some() => Some(p),
            _ => None,
        };
        let many = one.is_none() && !l.parts.is_empty();
        let open = many && !self.folded.contains(&l.name);
        let about = match one {
            Some(p) if l.about.is_empty() => p.title.clone(),
            Some(p) => format!("{} · {}", p.title, l.about).into(),
            None => l.about.clone(),
        };
        let key = l.name.clone();
        let mark = match (many, open) {
            (false, _) => "",
            (true, true) => "▾",
            (true, false) => "▸",
        };
        let name = div()
            .id(SharedString::from(format!("name {}", l.file.as_deref().unwrap_or_default())))
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .child(div().w(px(18.)).flex_none().text_color(rgb(MUTED)).child(mark))
            .child(div().flex_none().font_weight(FontWeight::SEMIBOLD).child(l.name.clone()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .pl(px(10.))
                    .text_size(px(12.))
                    .text_color(rgb(MUTED))
                    .child(about),
            )
            .when(many, |d| {
                d.role(Role::Button)
                    .aria_label(l.name.clone())
                    .aria_expanded(open)
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.folded.remove(&key) {
                            this.folded.insert(key.clone());
                        }
                        cx.notify();
                    }))
            });
        let parts = l.parts.iter().filter(|_| open).map(|p| {
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .pl(px(18.))
                .py(px(5.))
                .child(div().flex_1().child(p.title.clone()))
                .child(self.switch(l, p, cx))
        });
        div()
            .flex()
            .flex_col()
            .px(px(20.))
            .py(px(12.))
            .border_t_1()
            .border_color(rgb(0x2a2a32))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(name)
                    .children(one.map(|p| self.switch(l, p, cx))),
            )
            .children(parts)
            .children(
                l.error
                    .clone()
                    .map(|e| div().pl(px(18.)).pt(px(4.)).text_size(px(12.)).text_color(rgb(0xe07070)).child(e)),
            )
    }
}

impl Render for List {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let all = self.plugins.read(cx).list();
        let cx: &Context<Self> = cx;
        let empty = all.len() == 1;
        let head = div()
            .flex()
            .items_center()
            .px(px(20.))
            .py(px(12.))
            .child(div().flex_1().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child("Plugins"))
            .child(
                button("Close")
                    .text_size(px(12.))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Close))),
            );
        let hint = |t: String| {
            div()
                .px(px(20.))
                .py(px(12.))
                .border_t_1()
                .border_color(rgb(0x2a2a32))
                .text_size(px(12.))
                .text_color(rgb(MUTED))
                .child(t)
        };
        let panel = div()
            .id("plugin-list")
            .role(Role::Dialog)
            .aria_label("Plugins")
            .track_focus(&self.focus)
            .occlude()
            .w(px(520.))
            .max_h(relative(0.8))
            .flex()
            .flex_col()
            .rounded(px(12.))
            .border_1()
            .border_color(rgb(LINE))
            .bg(rgb(0x1c1c21))
            .text_size(px(13.))
            .on_mouse_down_out(cx.listener(|_, _, _, cx| cx.emit(Close)))
            .on_key_down(cx.listener(|_, e: &KeyDownEvent, _, cx| {
                if e.keystroke.key == "escape" {
                    cx.emit(Close);
                }
            }))
            .child(head)
            .child(
                div()
                    .id("plugin-rows")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(all.iter().map(|l| self.plugin(l, cx))),
            )
            .when(empty, |d| d.child(hint(format!("Put plugins in {}", crate::dir().display()))))
            .child(hint(format!("{} always opens this list.", crate::KEY_NAME)));
        div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(0x00000088))
            .child(panel)
    }
}

/// Asks whether to use a new plugin.
pub fn offer(o: Offer, plugins: &Entity<Plugins>) -> impl IntoElement + use<> {
    let titles = |by: Option<&SharedString>| {
        let mine = o.parts.iter().filter(|p| p.1.as_ref() == by);
        mine.map(|p| p.0.as_ref()).collect::<Vec<_>>().join(", ")
    };
    let mut holders: Vec<_> = o.parts.iter().map(|p| p.1.as_ref()).collect();
    holders.sort();
    holders.dedup();
    let uses: Vec<_> = holders
        .into_iter()
        .map(|by| match by {
            Some(name) => format!("instead of {name}'s {}", titles(by)),
            None => format!("for {}", titles(by)),
        })
        .collect();
    let answer = |label: &'static str, yes: bool| {
        let (plugins, file) = (plugins.clone(), o.file.clone());
        button(label).on_click(move |_, _, cx| plugins.update(cx, |all, cx| all.answer(&file, yes, cx)))
    };
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(8.))
        .px(px(16.))
        .py(px(8.))
        .bg(rgb(0x24304a))
        .text_size(px(13.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(format!("{} is new. Use it {}?", o.name, uses.join(" and "))),
        )
        .child(answer("Use it", true))
        .child(answer("Not now", false))
}
