use super::*;

pub(super) const TOOLS: [(&str, Ink, &str); 6] = [
    ("Draw", Ink::Draw(Tool::Pen), "pencil"),
    ("Arrow", Ink::Draw(Tool::Arrow), "arrow"),
    ("Text", Ink::Label, "type"),
    ("Erase", Ink::Erase, "eraser"),
    ("Box", Ink::Draw(Tool::Box), "box"),
    ("Mask", Ink::Draw(Tool::Mask), "eyeoff"),
];

pub(super) fn select(s: &mut State, ink: Ink, tx: &mut Tx) {
    let Some(board) = board(s) else { return };
    board.ink = ink;
    tx.focus_when_shown(
        if ink == Ink::Label {
            "image-label"
        } else {
            "image-canvas"
        },
        false,
    );
}

fn color(s: &mut State, tx: &mut Tx) {
    let Some(editor) = s.chat.pictures.annotation.as_mut() else {
        return;
    };
    let text = editor.color.text.trim().trim_start_matches('#');
    if text.len() == 6
        && let Ok(value) = u32::from_str_radix(text, 16)
        && let Some(board) = editor.board.as_mut()
    {
        board.mark.color = value;
        editor.error = None;
        tx.focus("image-canvas", false);
    } else {
        editor.error = Some("Enter six hex digits, for example #ef4444.".into());
    }
}

pub(super) fn tools(t: &Appearance, editor: &Annotation, state: &Board) -> El {
    let mut tools = row()
        .w_full()
        .gap(4.)
        .center_y()
        .scroll_x()
        .key("image-tools")
        .role("toolbar")
        .label("Markup");
    for (name, ink, glyph) in TOOLS {
        let on = state.ink == ink;
        let color = if on { t.accent } else { t.muted };
        tools = tools.child(
            button(format!("image-{}", name.to_lowercase()), name, t)
                .gap(6.)
                .h(30.)
                .fill(c(if on { t.selected } else { t.button }))
                .child(icon(glyph, 14., color))
                .child(label(name, 12., 500., if on { t.text } else { t.muted }))
                .on_press(move |s: &mut State, tx: &mut Tx| select(s, ink, tx)),
        );
    }
    tools = tools.child(spring());
    for (name, redo) in [("Undo", false), ("Redo", true)] {
        let enabled = state.can_step(redo);
        let b = button(format!("image-{}", name.to_lowercase()), name, t).child(label(
            name,
            12.,
            500.,
            if enabled { t.text } else { t.dim },
        ));
        tools = tools.child(if enabled {
            b.on_press(move |s: &mut State| {
                if let Some(b) = board(s) {
                    b.step(redo)
                }
            })
        } else {
            b.inert()
        });
    }
    let mut line = row().w_full().gap(8.).center_y().scroll_x();
    for color in [
        0xef4444, 0xff9500, 0xffd60a, 0x30d158, 0x0a84ff, 0xa855f7, 0x000000, 0xffffff,
    ] {
        let selected = color == state.mark.color;
        line = line.child(
            el().key(format!("image-color-{color:06x}"))
                .role("button")
                .focusable(true)
                .label(format!("Colour #{color:06x}"))
                .size(20., 20.)
                .radius(10.)
                .fill(c(color))
                .border(
                    if selected { 2. } else { 1. },
                    c(if selected { t.accent } else { t.border }),
                )
                .on_press(move |s: &mut State| {
                    if let Some(editor) = s.chat.pictures.annotation.as_mut()
                        && let Some(board) = editor.board.as_mut()
                    {
                        board.mark.color = color;
                        editor.color.replace_text(format!("#{color:06x}"));
                        editor.error = None;
                    }
                }),
        );
    }
    line = line
        .child(
            text_input(&editor.color, TextStyle::new(12., 500.).mono())
                .key("image-hex")
                .label("Ink color")
                .w(88.)
                .h(28.)
                .px(8.)
                .center_y()
                .radius(6.)
                .fill(c(t.background))
                .border(1., c(t.border))
                .color(c(t.text))
                .on_edit_opt(|s: &mut State| Some(&mut s.chat.pictures.annotation.as_mut()?.color))
                .on_submit(color),
        )
        .child(
            button("image-color-apply", "Set ink color", t)
                .child(label("Set color", 12., 500., t.muted))
                .on_press(color),
        )
        .child(
            button("image-width", "Brush width", t)
                .fill(c(t.button))
                .child(label(format!("{} px", state.width), 12., 500., t.text))
                .on_press(|s: &mut State| {
                    if let Some(board) = board(s) {
                        board.width = if board.width >= 8. {
                            2.
                        } else {
                            board.width + 2.
                        };
                    }
                }),
        );
    if state.ink == Ink::Label {
        line = line.child(
            text_input(&state.mark.note, TextStyle::new(13., 400.))
                .key("image-label")
                .label("Label text")
                .min_w(180.)
                .grow(1.)
                .h(29.)
                .px(9.)
                .center_y()
                .placeholder("Type then click to place", c(t.dim))
                .radius(7.)
                .fill(c(t.background))
                .border(1., c(t.border))
                .color(c(t.text))
                .on_edit_opt(|s: &mut State| Some(&mut board(s)?.mark.note))
                .on_submit(|_: &mut State, tx: &mut Tx| tx.focus("image-canvas", false)),
        );
    }
    col().w_full().gap(8.).child(tools).child(line)
}
