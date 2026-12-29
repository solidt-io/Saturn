use super::*;
use crate::markup::{COLORS, Tool};
use rune_ui::{Drag, Phase};

fn drag(s: &mut State, d: &mut Drag, _tx: &mut Tx) {
    let Some(review) = s.media.review() else {
        return;
    };
    if review.selecting {
        let point = [d.x / d.w.max(1.), d.y / d.h.max(1.)];
        if d.phase == Phase::Down {
            review.start = point;
            review.region = None;
        } else if d.cancelled() {
            review.region = None;
        } else {
            review.region = Region::from_drag(review.start, point, review.mark.dimensions());
        }
    } else {
        review.mark.stroke(d, review.width);
    }
}

fn crop(s: &mut State) {
    let Some(review) = s.media.review() else {
        return;
    };
    let Some(region) = review.region else {
        return;
    };
    match region.crop(&review.mark.render()) {
        Ok(image) => {
            let mut mark = Markup::new(image);
            mark.note = std::mem::take(&mut review.mark.note);
            mark.color = review.mark.color;
            review.mark = mark;
            review.region = None;
            review.source = None;
            review.selecting = false;
            review.error = None;
        }
        Err(e) => review.error = Some(e.to_string()),
    }
}

fn select_recording(s: &mut State) {
    let Some(review) = s.media.review() else {
        return;
    };
    let Some(region) = review.region else {
        return;
    };
    if review.source.as_ref().is_none_or(|v| !v.can_record()) {
        return;
    }
    s.media.area = Some(region);
    s.media.dismiss();
}

pub(in crate::media) fn finish(s: &mut State, keep: bool, attach: bool, tx: &mut Tx) {
    if s.media.busy() {
        return;
    }
    let Some(review) = s.media.review() else {
        return;
    };
    if review.region.is_some() || review.selecting {
        review.error = Some("Crop your selection or switch to a drawing tool first.".into());
        return;
    }
    let bytes = match review.mark.png() {
        Ok(bytes) => bytes,
        Err(e) => {
            review.error = Some(e);
            return;
        }
    };
    let owner = review.owner.clone();
    let note = review.mark.note.text.trim().to_owned();
    if !owner.current(s) || attach && !owner.chat(s) {
        return;
    }
    if keep {
        s.media.dismiss();
        Transfer::picture(s, owner, bytes, attach.then_some(note), tx);
    } else if let Err(e) = history::attach(s, "snapshot.png".into(), bytes, &note, tx)
        && let Some(review) = s.media.review()
    {
        review.error = Some(e);
    }
}

fn tools(t: &Appearance, review: &Review) -> El {
    let mut bar = line().w_full().key("media-annotation-controls").scroll_x();
    bar = bar.child(
        button(t, "media-crop-tool", "Area", "box", review.selecting).on_press(|s: &mut State| {
            if let Some(review) = s.media.review() {
                review.selecting = true;
            }
        }),
    );
    for (tool, id, title, glyph) in [
        (Tool::Arrow, "arrow", "Arrow", "arrow"),
        (Tool::Box, "box", "Box", "box"),
        (Tool::Pen, "pen", "Pen", "pencil"),
        (Tool::Mask, "mask", "Mask", "stop"),
    ] {
        bar = bar.child(
            button(
                t,
                format!("media-{id}"),
                title,
                glyph,
                !review.selecting && review.mark.tool == tool,
            )
            .on_press(move |s: &mut State| {
                if let Some(review) = s.media.review() {
                    review.selecting = false;
                    review.region = None;
                    review.mark.tool = tool;
                    review.error = None;
                }
            }),
        );
    }
    for color in COLORS {
        let active = review.mark.color == color;
        bar = bar.child(
            el().key(format!("media-color-{color}"))
                .role("button")
                .focusable(true)
                .label(format!("Colour #{color:06x}"))
                .size(20., 20.)
                .radius(10.)
                .fill(c(color))
                .border(if active { 2. } else { 0. }, c(t.text))
                .on_press(move |s: &mut State| {
                    if let Some(r) = s.media.review() {
                        r.mark.color = color;
                    }
                }),
        );
    }
    bar.child(
        button(t, "media-width", &format!("{} px", review.width), "", false).on_press(
            |s: &mut State| {
                if let Some(r) = s.media.review() {
                    r.width = if r.width >= 8. { 2. } else { r.width * 2. };
                }
            },
        ),
    )
    .child(spring())
    .child(
        button(t, "media-undo", "Undo", "undo", false).on_press(|s: &mut State| {
            if let Some(r) = s.media.review() {
                r.mark.undo();
            }
        }),
    )
    .child(
        button(t, "media-redo", "Redo", "", false).on_press(|s: &mut State| {
            if let Some(r) = s.media.review() {
                r.mark.redo();
            }
        }),
    )
    .child(
        button(t, "media-clear", "Clear", "x", false).on_press(|s: &mut State| {
            if let Some(r) = s.media.review() {
                r.mark.clear();
            }
        }),
    )
}

pub(super) fn render(s: &State, review: &Review, w: f32, h: f32) -> El {
    let t = &s.theme;
    let [pw, ph] = review.mark.dimensions();
    let ratio = ((w - 74.).min(1156.) / pw as f32)
        .min((h - 270.).max(120.) / ph as f32)
        .min(1.0);
    let (width, height) = (pw as f32 * ratio, ph as f32 * ratio);
    let mut image = el()
        .key("media-canvas")
        .label("Annotate or select part of the screenshot")
        .size(width, height)
        .pixels(&review.mark.pixels)
        .on_drag(drag);
    if let Some(region) = review.region {
        image = image.child(
            el().absolute(region.x as f32 * ratio, region.y as f32 * ratio)
                .size(region.w as f32 * ratio, region.h as f32 * ratio)
                .border(2., c(t.accent))
                .fill(c(t.accent).alpha(0.18)),
        );
    }
    let mut body = col().w_full().gap(10.).child(tools(t, review)).child(
        line()
            .w_full()
            .center()
            .radius(9.)
            .fill(c(t.background))
            .child(image),
    );
    if let Some(e) = &review.error {
        body = body.child(label(e, 12., 500., t.error).wrap());
    }
    if review.selecting {
        let mut footer = line().w_full().flex_wrap();
        if let Some(region) = review.region {
            footer = footer
                .child(mono(
                    format!("{} × {} px", region.w, region.h),
                    12.,
                    t.muted,
                ))
                .child(spring());
            if review.source.as_ref().is_some_and(Source::can_record) {
                footer = footer.child(
                    button(
                        t,
                        "media-use-area",
                        "Use area for recording",
                        "record",
                        false,
                    )
                    .on_press(select_recording),
                );
            }
            footer =
                footer.child(button(t, "media-crop", "Crop image", "check", true).on_press(crop));
        } else {
            footer = footer.child(note(
                t,
                "Drag to select an area. Choose a drawing tool to leave selection mode.",
            ));
        }
        return body.child(footer);
    }
    let chat = review.owner.chat(s);
    if chat {
        body = body.child(
            text_input(&review.mark.note, TextStyle::new(13., 400.))
                .key("media-note")
                .label("Note for the chat draft")
                .single_line()
                .placeholder("Add a note to the draft…", c(t.dim))
                .w_full()
                .h(35.)
                .padding(8.)
                .radius(7.)
                .fill(c(t.side))
                .color(c(t.text))
                .border(1., c(t.border))
                .caret(c(t.text), c(t.working).alpha(0.4))
                .on_edit_opt(|s: &mut State| s.media.review().map(|r| &mut r.mark.note)),
        );
    }
    let keep = s.preference("snap_after") == "keep" || !chat;
    let mut actions = line()
        .w_full()
        .flex_wrap()
        .child(mono(format!("{pw} × {ph}"), 11., t.muted))
        .child(fit(label(
            format!("{} · {}", review.owner.title(s), review.owner.machine(s)),
            12.,
            450.,
            t.dim,
        )
        .truncate()))
        .child(
            button(t, "media-keep", "Keep in Snapshots", "archive", keep)
                .on_press(|s: &mut State, tx: &mut Tx| finish(s, true, false, tx)),
        );
    if chat {
        actions = actions
            .child(
                button(t, "media-keep-attach", "Keep and attach", "plus", false)
                    .on_press(|s: &mut State, tx: &mut Tx| finish(s, true, true, tx)),
            )
            .child(
                button(t, "media-attach", "Attach to draft", "image", !keep)
                    .on_press(|s: &mut State, tx: &mut Tx| finish(s, false, true, tx)),
            );
    }
    body.child(actions)
}
