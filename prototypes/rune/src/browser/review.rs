//! Image, annotations and metadata remain local until the user adds them.
//! A mask is painted onto exported pixels. Text details can be omitted
//! independently. Never redirect a capture after changing machines or chats.
use super::*;
use crate::markup::{Markup, Tool};
use image::{Rgba, RgbaImage};
use saturn_base::images::encode_b64;

pub(super) struct Review {
    pub target: Target,
    serial: u64,
    image: Markup,
    picks: Vec<Pick>,
    notes: Vec<TextEdit>,
    details: bool,
    expanded: Option<usize>,
    address: String,
    error: Option<String>,
    busy: bool,
    single: bool,
}

impl Review {
    fn caption(&self) -> String {
        let mut lines = vec![if self.details {
            format!("Page feedback on {}", self.address)
        } else {
            "Page feedback".to_string()
        }];
        if !self.image.note.text.trim().is_empty() {
            lines.push(self.image.note.text.trim().to_owned())
        }
        for (i, p) in self.picks.iter().enumerate() {
            let mut line = format!("#{} {}", i + 1, self.notes[i].text.trim());
            if self.details {
                line.push_str(&format!(
                    "\nElement `{}`\n```html\n{}\n```\nComputed CSS\n```css\n{}\n```",
                    p.selector, p.html, p.css
                ));
            }
            lines.push(line);
        }
        lines.join("\n\n")
    }
}

fn markers(image: &mut RgbaImage, picks: &[Pick]) {
    const DIGITS: [[u8; 5]; 10] = [
        [7, 5, 5, 5, 7],
        [2, 6, 2, 2, 7],
        [7, 1, 7, 4, 7],
        [7, 1, 7, 1, 7],
        [5, 5, 7, 1, 1],
        [7, 4, 7, 1, 7],
        [7, 4, 7, 5, 7],
        [7, 1, 2, 2, 2],
        [7, 5, 7, 5, 7],
        [7, 5, 7, 1, 7],
    ];
    let (w, h) = image.dimensions();
    let unit = (w / 800).clamp(1, 3);
    let red = Rgba([192, 38, 72, 255]);
    for (i, p) in picks.iter().enumerate() {
        let [x, y, dx, dy] = p.rect;
        let lo = |(p, n): (f32, u32)| ((p * n as f32).round() as u32).min(n - 1);
        let (x0, y0, x1, y1) = (lo((x, w)), lo((y, h)), lo((x + dx, w)), lo((y + dy, h)));
        for i in 0..2 * unit {
            for x in x0..=x1 {
                image.put_pixel(x, (y0 + i).min(h - 1), red);
                image.put_pixel(x, y1.saturating_sub(i), red);
            }
            for y in y0..=y1 {
                image.put_pixel((x0 + i).min(w - 1), y, red);
                image.put_pixel(x1.saturating_sub(i), y, red);
            }
        }
        let r = (12 * unit).min(w / 2).min(h / 2) as i32;
        let cx = (x0 as i32).clamp(r, w as i32 - r);
        let cy = (y0 as i32).clamp(r, h as i32 - r);
        for x in -r..r {
            for y in -r..r {
                if x * x + y * y <= r * r {
                    image.put_pixel((cx + x) as u32, (cy + y) as u32, red);
                }
            }
        }
        let digits = (i + 1).to_string();
        let size = (unit * 2) as i32;
        for (offset, digit) in digits.bytes().enumerate() {
            let start = cx + size * (4 * offset as i32 - 2 * digits.len() as i32) + size / 2;
            for (row, bits) in DIGITS[(digit - b'0') as usize].iter().enumerate() {
                for col in 0..3 {
                    if bits & (4 >> col) == 0 {
                        continue;
                    }
                    for x in 0..size {
                        for y in 0..size {
                            if let Some(px) = image.get_pixel_mut_checked(
                                (start + size * col + x) as u32,
                                (cy + size * (row as i32 - 2) + y - size / 2) as u32,
                            ) {
                                *px = Rgba([255, 255, 255, 255]);
                            }
                        }
                    }
                }
            }
        }
    }
}

pub(super) fn open(
    s: &mut State,
    target: Target,
    tag: Selection,
    picks: Vec<Pick>,
    mut image: RgbaImage,
    tx: &mut Tx,
) {
    if Target::current(s).as_ref() != Some(&target) {
        return;
    }
    let single = tag.mode == Mode::Single;
    if !single {
        markers(&mut image, &picks)
    }
    let mut image = Markup::new(image);
    image.tool = Tool::Pen;
    image.note = TextEdit::default().with_return_inserts_newline(true);
    let direct = single && target.chat;
    s.browser.review = Some(Review {
        serial: tag.serial,
        target,
        image,
        single,
        notes: picks
            .iter()
            .map(|_| TextEdit::default().with_return_inserts_newline(true))
            .collect(),
        picks,
        details: true,
        expanded: None,
        address: address::public(&s.browser.nav.url),
        error: None,
        busy: false,
    });
    if direct {
        attach(s, tx)
    } else {
        tx.focus_when_shown("browser-review", false);
    }
}

fn attach(s: &mut State, tx: &mut Tx) {
    let target = Target::current(s);
    let Some(review) = s.browser.review.as_ref() else {
        return;
    };
    if review.busy || Some(&review.target) != target.as_ref() {
        return;
    }
    let id = review.serial;
    let destination = review.target.clone();
    let single = review.single;
    let caption = review.caption();
    let png = review.image.png();
    let result = png.and_then(|png| {
        if destination.chat {
            chat::try_attach_png(
                s,
                if single {
                    "page-element.png".into()
                } else {
                    "page-feedback.png".into()
                },
                png,
            )?;
            chat::insert(s, &caption, tx);
            s.browser.review = None;
            s.dispatch("focus_chat", tx);
            s.browser.note("Added to the draft.");
        } else {
            let upload = Upload {
                serial: id,
                target: destination,
                png,
                name: format!("browser-{}.png", uuid::Uuid::new_v4()),
            };
            s.browser.review.as_mut().unwrap().busy = true;
            upload.write(s, 0, tx);
        }
        Ok(())
    });
    if let Err(e) = result
        && let Some(review) = &mut s.browser.review
    {
        review.error = Some(e);
    }
}

struct Upload {
    serial: u64,
    target: Target,
    png: Vec<u8>,
    name: String,
}
impl Upload {
    fn write(self, s: &mut State, offset: usize, tx: &mut Tx) {
        let end = (offset + (3 << 20)).min(self.png.len());
        let eof = end == self.png.len();
        let data = json!({"session":self.target.session,"name":self.name,"offset":offset,"eof":eof,"data":encode_b64(&self.png[offset..end])});
        s.request(
            &self.target.machine.clone(),
            "snapshots.write",
            data,
            move |s, result, tx| {
                if Target::current(s).as_ref() != Some(&self.target)
                    || !s
                        .browser
                        .review
                        .as_ref()
                        .is_some_and(|r| r.serial == self.serial)
                {
                    return;
                }
                if result.is_ok() && !eof {
                    self.write(s, end, tx);
                    return;
                }
                let status = result.and_then(|v| {
                    let path = v["path"].as_str().ok_or("Missing saved snapshot path")?;
                    crate::terminal::paste_snapshot(
                        s,
                        &self.target.machine,
                        &self.target.session,
                        path,
                        tx,
                    )
                });
                match status {
                    Ok(()) => s.browser.review = None,
                    Err(error) => {
                        if let Some(r) = &mut s.browser.review {
                            r.busy = false;
                            r.error = Some(error)
                        }
                    }
                }
            },
        );
        tx.request_poll();
    }
}

fn close(s: &mut State, _: &mut Tx) {
    if s.browser.review.as_ref().is_some_and(|r| !r.busy) {
        s.browser.review = None;
    }
}

fn details(s: &State, r: &Review) -> El {
    let t = &s.theme;
    let mut list = col()
        .key("browser-notes")
        .w_full()
        .h_full()
        .scroll(ScrollSpec::default())
        .gap(10.)
        .padding(12.);
    if !r.target.chat {
        return list.child(label("Insert snapshot path",14.,600.,t.text))
            .child(label("The reviewed image will be saved on this terminal’s machine. Only its quoted path is pasted. The command remains for you to submit.",13.,400.,t.muted).wrap());
    }
    let input = |id: &str, hint: &str, edit: &TextEdit| {
        text_input(edit, TextStyle::new(13., 400.).lh(18.))
            .key(id.to_owned())
            .label(hint.to_owned())
            .placeholder(hint.to_owned(), c(t.dim))
            .w_full()
            .h(74.)
            .padding(9.)
            .radius(8.)
            .color(c(t.text))
            .caret(c(t.text), c(t.working).alpha(0.45))
            .fill(c(t.background))
            .border(1., c(if edit.focused { t.accent } else { t.border }))
    };
    list=list.child(panel::chip(t,"details",if r.details{"Include page details   ✓"}else{"Include page details"},r.details)
        .self_start().on_press(|s:&mut State|if let Some(r)=&mut s.browser.review{r.details=!r.details}))
        .child(label(if r.details{"Check the URL, HTML and CSS for private details. Black out changes the image only."}else{"Only the marked screenshot and your notes will be added."},12.,400.,t.muted).wrap());
    if r.details {
        list = list.child(
            label(&r.address, 12., 500., t.accent)
                .wrap()
                .selectable(true),
        )
    }
    list = list.child(
        input("browser-note", "What should change?", &r.image.note)
            .on_edit_opt(|s: &mut State| s.browser.review.as_mut().map(|r| &mut r.image.note)),
    );
    for (i, pick) in r.picks.iter().enumerate() {
        let name = if r.details {
            pick.selector.as_str()
        } else {
            "Note"
        };
        list = list
            .child(label(format!("#{}   {name}", i + 1), 13., 600., t.text).wrap())
            .child(
                input(
                    &format!("browser-note-{i}"),
                    "Describe this change",
                    &r.notes[i],
                )
                .on_edit_opt(move |s: &mut State| {
                    s.browser.review.as_mut().and_then(|r| r.notes.get_mut(i))
                }),
            );
        if r.details {
            let active = r.expanded == Some(i);
            list = list.child(
                panel::chip(t, &format!("detail-{i}"), "HTML and CSS", active)
                    .self_start()
                    .on_press(move |s: &mut State| {
                        if let Some(r) = &mut s.browser.review {
                            r.expanded = (!active).then_some(i)
                        }
                    }),
            );
            if active {
                list = list.child(
                    mono(format!("{}\n\n{}", pick.html, pick.css), 12., t.muted)
                        .wrap()
                        .selectable(true),
                )
            }
        }
    }
    list
}

pub(super) fn render(s: &State, cx: &Cx<State>) -> Option<El> {
    let r = s.browser.review.as_ref()?;
    let t = &s.theme;
    let (w, h) = cx.window_size();
    let width = (w - 36.).min(1460.).max(200.);
    let height = (h - 46.).min(1120.).max(220.);
    let stacked = width < 700.;
    let rail = if stacked {
        (height * 0.32).max(95.)
    } else {
        width.min(1070.) * 0.33
    };
    let [iw, ih] = r.image.dimensions().map(|v| v as f32);
    let max_w = width - if stacked { 28. } else { rail + 28. };
    let max_h = height - 142. - if stacked { rail } else { 0. };
    let scale = (max_w / iw).min(max_h / ih).clamp(0.03, 1.);
    let mut head = row()
        .w_full()
        .h(46.)
        .gap(5.)
        .center_y()
        .px(13.)
        .border_sides([0., 0., 1., 0.], c(t.divider))
        .child(label("Page feedback", 14., 600., t.text))
        .child(spring());
    for (kind, name, title) in [
        (Tool::Pen, "pencil", "Pen"),
        (Tool::Mask, "eyeoff", "Black out"),
        (Tool::Arrow, "arrow", "Arrow"),
        (Tool::Box, "box", "Box"),
    ] {
        let pick = panel::button(t, &format!("tool-{name}"), title, r.image.tool == kind)
            .px(7.)
            .child(icon(name, 15., t.text));
        let pick = if stacked && kind != Tool::Mask {
            pick
        } else {
            pick.child(label(title, 12., 400., t.text))
        };
        head = head.child(pick.on_press(move |s: &mut State| {
            if let Some(r) = &mut s.browser.review {
                r.image.tool = kind
            }
        }));
    }
    head = head
        .child(panel::tool(
            t,
            "undo",
            "Undo",
            "undo",
            !r.busy,
            false,
            |s, _| {
                if let Some(r) = &mut s.browser.review {
                    r.image.undo()
                }
            },
        ))
        .child(panel::tool(
            t,
            "redo",
            "Redo",
            "forward",
            !r.busy,
            false,
            |s, _| {
                if let Some(r) = &mut s.browser.review {
                    r.image.redo()
                }
            },
        ));
    let image = col().center().fill(c(t.background)).child(
        el().key("browser-draw")
            .label("Draw on screenshot")
            .size(iw * scale, ih * scale)
            .pixels(&r.image.pixels)
            .on_drag(|s: &mut State, d: &mut Drag, _: &mut Tx| {
                if let Some(r) = &mut s.browser.review
                    && !r.busy
                {
                    r.image.stroke(d, 3.)
                }
            }),
    );
    let body = if stacked {
        col()
            .child(image.w_full().h(0.).grow(1.))
            .child(col().w_full().h(rail).child(details(s, r)))
    } else {
        row()
            .child(image.h_full().w(0.).grow(1.))
            .child(col().w(rail).h_full().child(details(s, r)))
    };
    let mut foot = row()
        .w_full()
        .h(49.)
        .px(13.)
        .gap(7.)
        .center_y()
        .border_sides([1., 0., 0., 0.], c(t.divider));
    if let Some(error) = &r.error {
        foot = foot.child(label(error, 12., 400., t.error).shrink().wrap())
    }
    let submit = if r.busy {
        "Saving…"
    } else if r.target.chat {
        "Add to draft"
    } else {
        "Insert path"
    };
    foot = foot
        .child(spring())
        .child(panel::chip(t, "discard", "Discard", false).on_press(close))
        .child(panel::chip(t, "attach", submit, true).on_press(attach));
    Some(
        col()
            .pin(Some(0.), Some(0.), Some(0.), Some(0.))
            .center()
            .fill(Color::BLACK.alpha(0.6))
            .child(
                col()
                    .key("browser-review")
                    .label("Review page feedback")
                    .role("dialog")
                    .modal_tx(true, close)
                    .focusable(true)
                    .size(width, height)
                    .radius(15.)
                    .clip_rounded(15.)
                    .on_key_preview(|s: &mut State, e: &KeyEvent, tx: &mut Tx| {
                        if e.key == Key::Escape {
                            close(s, tx);
                            true
                        } else if e.is_command('z') && !tx.text_focused() {
                            if let Some(r) = &mut s.browser.review {
                                if e.mods.shift {
                                    r.image.redo()
                                } else {
                                    r.image.undo()
                                }
                            }
                            true
                        } else {
                            false
                        }
                    })
                    .fill(c(t.panel))
                    .border(1., c(t.border))
                    .child(head)
                    .child(body.w_full().h(0.).grow(1.).min_h(0.))
                    .child(foot),
            ),
    )
}
