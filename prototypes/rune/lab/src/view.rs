use crate::State;
use rune_ui::{Color, Cx, El, Icon, ScrollSpec, TextStyle, col, el, icon, row, text, text_input};

const BG: u32 = 0x151619;
const NAV: u32 = 0x1B1C20;
const CARD: u32 = 0x212327;
const EDGE: u32 = 0x34363D;
const WHITE: u32 = 0xF5F4F1;
const MUTED: u32 = 0xA6A9B2;
const DIM: u32 = 0x888C97;
const MINT: u32 = 0x82D4AF;

fn c(n: u32) -> Color {
    Color::srgb(n)
}
fn label(t: impl Into<String>, size: f32, weight: f32, color: u32) -> El {
    text(t.into())
        .font(TextStyle::new(size, weight))
        .color(c(color))
}
fn mono(t: impl Into<String>, color: u32) -> El {
    text(t.into())
        .font(TextStyle::new(12., 500.).mono())
        .color(c(color))
}
fn spring() -> El {
    el().grow(1.)
}
fn dot(color: u32) -> El {
    el().size(7., 7.).radius(4.).fill(c(color))
}
fn line() -> El {
    el().w_full().h(1.).fill(c(EDGE))
}

static PLANET: Icon = Icon {
    name: "saturn",
    view: 32.,
    body: r##"<circle cx="16" cy="16" r="10.5" fill="currentColor"/><ellipse cx="16" cy="16" rx="16" ry="4.3" transform="rotate(-27 16 16)" stroke="currentColor" fill="none" stroke-width="1.8"/><path d="M6 22 Q14 21 26 12" stroke="#1B1C20" stroke-width="1.8" fill="none"/>"##,
};
static CHAT: Icon = Icon {
    name: "thread",
    view: 24.,
    body: r#"<path d="M5 4H19Q21 4 21 6V16Q21 18 19 18H10L5 21V18Q3 18 3 16V6Q3 4 5 4Z" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linejoin="round"/>"#,
};
static SWAP: Icon = Icon {
    name: "swap",
    view: 24.,
    body: r#"<path d="M3 7H20L16 3M21 17H4L8 21" stroke="currentColor" fill="none" stroke-linejoin="round" stroke-linecap="round" stroke-width="1.8"/>"#,
};
static UP: Icon = Icon {
    name: "send",
    view: 24.,
    body: r#"<path d="M12 20V4L5 11M12 4L19 11" stroke="currentColor" fill="none" stroke-linecap="round" stroke-width="2.2" stroke-linejoin="round"/>"#,
};
static CODE: Icon = Icon {
    name: "code",
    view: 24.,
    body: r#"<path d="M7 6L1 12L7 18M17 6L23 12L17 18M14 3L10 21" stroke="currentColor" fill="none" stroke-linejoin="round" stroke-linecap="round" stroke-width="1.8"/>"#,
};

fn button(key: &str, title: &str) -> El {
    row()
        .key(key.to_string())
        .role("button")
        .label(title.to_string())
        .focusable(true)
        .center()
        .h(34.)
        .px(12.)
        .gap(8.)
        .radius(8.)
        .hover(c(EDGE))
}

fn script_panel(name: &str, widgets: &[crate::script::Widget], accent: u32) -> El {
    use crate::script::Widget;
    let mut panel = col()
        .key(format!("panel-{name}"))
        .w_full()
        .gap(8.)
        .px(4.)
        .mt(22.)
        .mb(8.);
    for (n, item) in widgets.iter().enumerate() {
        let key = format!("{name}-{n}");
        let control = |title: &str| {
            button(&key, title)
                .w_full()
                .fill(c(CARD))
                .border(1., c(EDGE))
                .child(label(title, 13., 520., WHITE))
                .child(spring())
        };
        panel = panel.child(match item {
            Widget::Heading(t) => label(t, 14., 600., accent).key(key),
            Widget::Text(t) => label(t, 13., 420., MUTED).w_full().wrap().key(key).mb(5.),
            Widget::Button(t, action) => {
                let action = *action;
                control(t).on_press(move |s: &mut State| s.dispatch(action))
            }
            Widget::Prompt(t, value) => {
                let value = value.clone();
                control(t)
                    .child(label("+", 17., 500., accent))
                    .on_press(move |s: &mut State| {
                        let draft = &mut s.chats[s.current].draft;
                        draft.insert(&value);
                    })
            }
        });
    }
    panel
}

fn sidebar(s: &State, accent: u32, width: f32) -> El {
    let mut list = col().w_full().gap(4.);
    for (i, chat) in s.chats.iter().enumerate() {
        let active = i == s.current;
        let fg = if active { accent } else { MUTED };
        list = list.child(
            row()
                .key(format!("chat-{i}"))
                .w_full()
                .h(40.)
                .center_y()
                .gap(11.)
                .role("button")
                .label(chat.title.clone())
                .focusable(true)
                .px(13.)
                .radius(9.)
                .fill(if active {
                    c(accent).alpha(0.10)
                } else {
                    c(NAV)
                })
                .hover(c(EDGE))
                .child(icon(&CHAT, 16.).color(c(fg)))
                .child(label(&chat.title, 14., 520., fg))
                .child(spring())
                .child(if !chat.pending.is_empty() {
                    dot(MINT)
                } else {
                    el()
                })
                .on_press(move |s: &mut State| s.current = i),
        );
    }
    for (name, widgets) in &s.panels.views {
        list = list.child(script_panel(name, widgets, accent));
    }
    col()
        .key("sidebar")
        .w(width)
        .h_full()
        .fill(c(NAV))
        .px(16.)
        .py(20.)
        .child(
            row()
                .w_full()
                .center_y()
                .gap(10.)
                .px(6.)
                .child(icon(&PLANET, 33.).color(c(accent)))
                .child(label("Saturn", 22., 680., WHITE)),
        )
        .child(
            button("new", "New chat")
                .mt(28.)
                .w_full()
                .h(40.)
                .border(1., c(EDGE))
                .fill(c(CARD))
                .child(label("+", 20., 400., WHITE))
                .child(label("New chat", 14., 550., WHITE))
                .on_press(|s: &mut State| s.dispatch(crate::script::Action::New)),
        )
        .child(label("SESSIONS", 11., 640., DIM).mt(32.).mb(12.).pl(12.))
        .child(
            col()
                .grow(1.)
                .shrink()
                .w_full()
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(list),
        )
        .child(line())
        .child(
            row()
                .mt(18.)
                .center_y()
                .gap(9.)
                .px(8.)
                .child(dot(MINT))
                .child(label("Local sandbox", 13., 560., WHITE)),
        )
        .child(
            label("Scripted replies · No network", 12., 420., MUTED)
                .pl(8.)
                .mt(6.),
        )
}

fn playground(s: &State, accent: u32) -> El {
    let pending = s.editor.text != s.active_source;
    let input = text_input(&s.editor, TextStyle::new(14., 450.).mono().lh(22.))
        .key("source")
        .label("Rune layout source")
        .w_full()
        .h(211.)
        .padding(14.)
        .color(c(0xE2D6CA))
        .fill(c(0x101114))
        .on_edit(|s: &mut State| &mut s.editor)
        .on_submit(|s: &mut State, _| s.apply());
    col()
        .w_full()
        .radius(12.)
        .fill(c(NAV))
        .border(1., c(EDGE))
        .child(
            row()
                .h(44.)
                .px(16.)
                .gap(10.)
                .center_y()
                .w_full()
                .child(icon(&CODE, 16.).color(c(accent)))
                .child(mono("ui.rn", WHITE))
                .child(spring())
                .child(dot(if pending { accent } else { MINT }))
                .child(label(
                    if pending { "Edited" } else { "Live" },
                    12.,
                    500.,
                    MUTED,
                )),
        )
        .child(input)
        .child(
            row()
                .h(52.)
                .w_full()
                .px(10.)
                .center_y()
                .gap(6.)
                .child(label("In-memory preview", 12., 450., DIM).pl(6.))
                .child(spring())
                .child(
                    button("reset", "Reset")
                        .child(label("Reset", 13., 520., MUTED))
                        .on_press(State::reset),
                )
                .child(
                    button("apply", "Apply")
                        .fill(c(accent))
                        .hover(c(WHITE))
                        .child(label("Apply", 13., 650., BG))
                        .on_press(State::apply),
                ),
        )
}

fn message(user: bool, body: &str, accent: u32) -> El {
    let badge = if user {
        label("M", 13., 630., WHITE)
    } else {
        icon(&PLANET, 21.).color(c(accent))
    };
    row()
        .w_full()
        .gap(13.)
        .child(
            el().size(31., 31.)
                .radius(10.)
                .fill(if user {
                    c(0x3D4354)
                } else {
                    c(accent).alpha(0.12)
                })
                .center()
                .child(badge),
        )
        .child(
            col()
                .grow(1.)
                .shrink()
                .gap(7.)
                .child(
                    label(
                        if user { "You" } else { "Rune" },
                        14.,
                        640.,
                        if user { WHITE } else { accent },
                    )
                    .pt(5.),
                )
                .child(
                    text(body.to_string())
                        .font(TextStyle::new(15., 420.).lh(22.))
                        .color(c(0xD5D6DB))
                        .w_full()
                        .wrap(),
                ),
        )
}

fn chat(s: &State, accent: u32, swap: &str) -> El {
    let chat = &s.chats[s.current];
    let head = row()
        .w_full()
        .h(68.)
        .px(26.)
        .gap(12.)
        .center_y()
        .child(label("Rune lab", 14., 540., MUTED))
        .child(label("/", 16., 450., DIM))
        .child(label(&chat.title, 15., 600., WHITE))
        .child(spring())
        .child(
            button("swap", swap)
                .border(1., c(EDGE))
                .child(icon(&SWAP, 15.).color(c(MUTED)))
                .child(label(swap, 13., 540., WHITE))
                .on_press(|s: &mut State| {
                    s.dispatch(s.script.layouts[usize::from(s.swapped)].action);
                }),
        );
    let mut history = col().w_full().gap(22.).px(36.).py(24.);
    match s.current {
        0 => {
            history = history
                .child(message(
                    true,
                    "Can we change the layout while this chat stays open?",
                    accent,
                ))
                .child(message(
                    false,
                    "Yes. Try Swap panels, or edit the sidebar width below and press Apply.",
                    accent,
                ))
                .child(col().w_full().pl(44.).child(playground(s, accent)))
        }
        1 => {
            history = history.child(message(
                false,
                "Ask me about color to try a new accent for the whole workspace.",
                accent,
            ))
        }
        2 => {
            history = history.child(message(
                false,
                "Ask about the sidebar to see which line controls its width.",
                accent,
            ))
        }
        _ => {
            history = history.child(message(
                false,
                "This is a local chat. Try asking about color or the sidebar.",
                accent,
            ))
        }
    }
    for (user, body) in &chat.messages {
        history = history.child(message(*user, body, accent));
    }
    let mut main = col()
        .key("chat")
        .grow(1.)
        .shrink()
        .h_full()
        .fill(c(BG))
        .child(head)
        .child(line())
        .child(
            col()
                .key("history")
                .w_full()
                .grow(1.)
                .shrink()
                .scroll(ScrollSpec { stick_bottom: true })
                .child(history),
        );
    if let Some(err) = s.error.as_ref().or(s.panels.error.as_ref()) {
        main = main.child(
            label(
                err.lines().take(3).collect::<Vec<_>>().join(" "),
                13.,
                500.,
                0xFF948C,
            )
            .key("error")
            .w_full()
            .wrap()
            .px(30.)
            .py(8.),
        );
    }
    let input = text_input(&chat.draft, TextStyle::new(15., 420.))
        .key(format!("draft-{}", s.current))
        .label("Message Rune")
        .placeholder("Message Rune…", c(DIM))
        .w_full()
        .h(39.)
        .color(c(WHITE))
        .on_edit(|s: &mut State| &mut s.chats[s.current].draft)
        .on_submit(State::send);
    let footer = row()
        .w_full()
        .center_y()
        .gap(8.)
        .child(icon(&CODE, 15.).color(c(accent)))
        .child(mono("replies.rn", MUTED))
        .child(spring())
        .child(label(
            if chat.pending.is_empty() {
                "Enter to send"
            } else {
                "Streaming…"
            },
            12.,
            450.,
            DIM,
        ))
        .child(
            button("send", "Send")
                .w(34.)
                .px(0.)
                .fill(c(accent))
                .hover(c(WHITE))
                .disabled(!chat.pending.is_empty() || chat.draft.text.trim().is_empty())
                .child(icon(&UP, 18.).color(c(BG)))
                .on_press(State::send),
        );
    main.child(
        col().key("composer").w_full().px(30.).pb(24.).pt(8.).child(
            col()
                .w_full()
                .fill(c(CARD))
                .border(1., c(0x41434B))
                .radius(15.)
                .px(16.)
                .py(12.)
                .gap(5.)
                .child(input)
                .child(footer),
        ),
    )
}

pub fn render(s: &State, _: &mut Cx<State>) -> El {
    let layout = &s.script.layouts[usize::from(s.swapped)];
    let side = sidebar(s, layout.accent, layout.width);
    let main = chat(s, layout.accent, &layout.label);
    let root = row().w_full().h_full().fill(c(BG));
    let divider = el().w(1.).h_full().fill(c(EDGE));
    if layout.right {
        root.child(main).child(divider).child(side)
    } else {
        root.child(side).child(divider).child(main)
    }
}
