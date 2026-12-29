use super::*;
use crate::review::{Action, Item, Review, Sheet, Tool};
use rune_ui::canvas;

pub fn board(s: &State, t: Ink, width: f32) -> El {
    let board = &s.review;
    let title = s
        .current()
        .and_then(|machine| machine.projects.get(&board.project))
        .map_or_else(
            || "Project design".to_owned(),
            |p| format!("Design · {}", p.name),
        );
    let mut bar = header(&title, t).child(flex());
    if !board.busy && board.sheet.as_ref().is_none_or(|s| s.pending.is_none()) {
        bar = bar.child(button("review-refresh", "Refresh", t, false, |s, _| {
            s.refresh_review();
        }));
    }
    let mut side = col().w_full().gap(6.).padding(10.);
    if let Some(machine) = s.current() {
        side = side.child(label("Projects", 14., 600., t.muted));
        for project in machine.projects.values() {
            let id = project.id.clone();
            side = side.child(
                button(
                    &format!("review-project-{id}"),
                    &project.name,
                    t,
                    board.project == id && board.item == Item::Live,
                    move |s, _| {
                        s.review_load(id.clone(), Item::Live);
                    },
                )
                .w_full(),
            );
        }
    }
    if !board.proposals.is_empty() {
        side = side.child(label("Proposals", 14., 600., t.muted).pt(10.));
        for proposal in &board.proposals {
            let id = proposal.id;
            let name = format!("Proposal #{id}  ·  v{}", proposal.version);
            side = side.child(
                button(
                    &format!("proposal-{id}"),
                    &name,
                    t,
                    board.item == Item::Proposal(id),
                    move |s, _| s.review_load(s.review.project.clone(), Item::Proposal(id)),
                )
                .w_full(),
            );
        }
    }
    if !board.history.is_empty() {
        side = side.child(label("History", 14., 600., t.muted).pt(10.));
        for &version in board.history.iter().take(100) {
            side = side.child(
                button(
                    &format!("revision-{version}"),
                    &format!("Revision {version}"),
                    t,
                    board.item == Item::Revision(version),
                    move |s, _| s.review_load(s.review.project.clone(), Item::Revision(version)),
                )
                .w_full(),
            );
        }
    }
    let mut body = scroll("design-body").padding(14.).gap(12.);
    if let Some(error) = board.error.as_ref().or(board.sync_error.as_ref()) {
        body = body.child(line(error, 14., t.amber).key("review-error"));
    }
    if board.busy {
        body = body.child(line("Syncing project design…", 15., t.muted).key("review-loading"));
    }
    if let Some(sheet) = &board.sheet {
        body = body.child(detail(s, t, sheet, width).key("review-sheet"));
    }
    let panel = surface().key("review").w_full().child(bar).child(rule(t));
    if width >= 740. {
        panel.child(
            row()
                .w_full()
                .grow(1.)
                .min_h(0.)
                .shrink()
                .child(
                    scroll("design-list")
                        .w(246.)
                        .max_w(246.)
                        .fill(t.panel)
                        .child(side),
                )
                .child(body),
        )
    } else {
        panel.child(body.child(rule(t)).child(side))
    }
}

fn detail(s: &State, t: Ink, sheet: &Sheet, width: f32) -> El {
    let board = &s.review;
    let live = board.item == Item::Live;
    let online = s
        .current()
        .is_some_and(|m| m.connection == Connection::Ready);
    let title = match board.item {
        Item::Live => format!("Current design · v{}", sheet.base.version),
        Item::Proposal(id) => format!("Proposal #{id} · based on v{}", sheet.base.version),
        Item::Revision(version) => format!("Revision {version}"),
    };
    let mut body = col()
        .w_full()
        .gap(12.)
        .child(label(title, 19., 650., t.text));
    if let Some(conflict) = &sheet.pending {
        let diff = conflict.difference();
        body = body
            .child(
                line(
                    format!(
                        "{} · Revision {} · {} remaining",
                        diff.name, diff.revision, diff.remaining
                    ),
                    16.,
                    t.amber,
                )
                .key("design-conflict"),
            )
            .child(line(
                "Review each difference. Nothing is published until you confirm.",
                14.,
                t.muted,
            ));
        for (mine, key, title, value) in [
            (true, "design-keep-local", "Keep mine", diff.local),
            (
                false,
                "design-use-published",
                "Use published",
                diff.published,
            ),
        ] {
            if let Some(preview) = conflict.sketch_preview(mine) {
                body = body.child(preview.key(format!("{key}-sketch")));
            }
            body = body
                .child(
                    line(value, 15., t.text)
                        .selectable(true)
                        .padding(10.)
                        .fill(t.code)
                        .radius(9.),
                )
                .child(button(key, title, t, false, move |s, _| {
                    if let Some(sheet) = &mut s.review.sheet {
                        sheet.resolve(mine);
                    }
                    s.review.confirm = None;
                    s.review.error = None;
                }));
        }
        return body;
    }
    let mut tools = row().w_full().items_center().gap(6.);
    for (tool, key, title) in [
        (Tool::Sketch, "sketch", "Sketch"),
        (Tool::Purposes, "purposes", "Purpose"),
        (Tool::Source, "source", "Code"),
        (Tool::Agent, "ask-design", "Agent"),
    ] {
        if !live && tool == Tool::Agent {
            continue;
        }
        tools = tools.child(
            button(key, title, t, board.tool == tool, move |s, tx| {
                tx.blur();
                s.review.tool = tool;
                s.review.pen.clear();
                s.review.confirm = None;
            })
            .px(if width < 400. { 6. } else { 10. }),
        );
    }
    body = body.child(tools);
    if board.tool != Tool::Source && board.tool != Tool::Agent {
        body = body.child(paper(board, sheet));
        if sheet.preview.limited {
            body = body.child(line(
                "Some HTML or styles are unsupported in the static preview.",
                14.,
                t.amber,
            ));
        }
    }
    match board.tool {
        Tool::Sketch if live && !board.busy => {
            if sheet.doc.strokes.len() > sheet.base.strokes.len() {
                body = body.child(button(
                    "undo-stroke",
                    "Undo last stroke",
                    t,
                    false,
                    |s, _| s.review.undo(),
                ));
            } else {
                body = body.child(line(
                    "Draw on the canvas to share feedback with your team.",
                    14.,
                    t.muted,
                ));
            }
        }
        Tool::Purposes => body = body.child(purposes(sheet, t, live && !board.busy)),
        Tool::Source => {
            for (name, value) in [("HTML", &sheet.doc.html), ("CSS", &sheet.doc.css)] {
                body = body.child(label(name, 14., 650., t.muted)).child(
                    line(value, 14., t.text)
                        .selectable(true)
                        .padding(10.)
                        .fill(t.code)
                        .radius(9.),
                );
            }
        }
        Tool::Agent => {
            if sheet.dirty() || sheet.doc.version == 0 {
                body = body.child(line(
                    "Publish the sketch and purposes before requesting a proposal.",
                    15.,
                    t.muted,
                ));
            } else {
                body = body.child(line("Choose a chat to prepare an editable message. You can review it before sending.", 15., t.muted));
                if let Some(machine) = s.current() {
                    for chat in machine.sessions.values().filter(|v| {
                        v.view == "chat" && !v.archived && v.project_id == board.project
                    }) {
                        let target = machine.machine.session(&chat.id);
                        body = body.child(button(
                            &format!("design-chat-{}", chat.id),
                            &chat.title,
                            t,
                            false,
                            move |s, _| s.review_prompt(target.clone()),
                        ));
                    }
                }
            }
        }
        _ => {}
    }
    if !online {
        body = body.child(line(
            "Machine offline. Edits stay on this device.",
            14.,
            t.amber,
        ));
    }
    if sheet.conflict && !live {
        body = body.child(line("This proposal conflicts with newer changes. Ask the agent to read the latest revision and propose again.", 15., t.amber));
    }
    if !board.busy {
        if let Some(action) = board.confirm {
            let detail = match action {
                Action::Publish => {
                    "This publishes the displayed design, purposes and sketch as a new shared revision."
                }
                Action::Dismiss => "This removes the proposal from the shared project.",
                Action::Discard => "This discards your unpublished edits on this device.",
            };
            body = body
                .child(line(detail, 15., t.amber))
                .child(button("confirm-design", "Confirm", t, true, move |s, _| {
                    s.review_apply(action)
                }))
                .child(button("cancel-design", "Cancel", t, false, |s, _| {
                    s.review.confirm = None
                }));
        } else {
            if online && !sheet.conflict && sheet.editing.is_none() && (!live || sheet.dirty()) {
                body = body.child(button(
                    "publish-design",
                    "Publish as new revision",
                    t,
                    true,
                    |s, _| s.review_apply(Action::Publish),
                ));
            }
            if online && matches!(board.item, Item::Proposal(_)) {
                body = body.child(button(
                    "dismiss-design",
                    "Dismiss proposal",
                    t,
                    false,
                    |s, _| s.review_apply(Action::Dismiss),
                ));
            }
            if live && sheet.dirty() {
                body = body.child(button(
                    "discard-design",
                    "Discard local edits",
                    t,
                    false,
                    |s, _| s.review_apply(Action::Discard),
                ));
            }
        }
    }
    body
}

fn paper(board: &Review, sheet: &Sheet) -> El {
    let scale = board.scale.max(0.01);
    let ink = saturn_design::sketch(&sheet.doc.strokes, &board.pen, scale);
    let mut marks = canvas(ink)
        .key("sketch-pad")
        .label("Design sketch")
        .absolute(0., 0.)
        .w_full()
        .h_full();
    if board.item == Item::Live && board.tool == Tool::Sketch && !board.busy {
        marks = marks.on_drag(Review::draw);
    }
    col()
        .w_full()
        .aspect_ratio(1.5)
        .fill(Color::srgb(0xffffff))
        .radius(9.)
        .clip_soft(0.)
        .on_layout_tx(|s: &mut State, [_, _, width, _], tx| {
            let scale = width / 1200.;
            if (s.review.scale - scale).abs() < 0.00001 {
                tx.live_only();
            } else {
                s.review.scale = scale;
            }
        })
        .child(
            sheet
                .preview
                .render(scale, sheet.editing.as_deref())
                .absolute(0., 0.),
        )
        .child(marks)
}

fn purposes(sheet: &Sheet, t: Ink, editable: bool) -> El {
    let mut list = col().w_full().gap(9.);
    if editable && let Some(key) = &sheet.editing {
        if sheet.preview.duplicates.contains(key) {
            list = list.child(line(
                "This id appears more than once. All instances share the same purpose.",
                14.,
                t.amber,
            ));
        }
        list = list
            .child(label(format!("#{key}"), 16., 600., t.text))
            .child(
                text_input(&sheet.purpose, TextStyle::new(16., 400.))
                    .key("purpose-note")
                    .label("Element purpose")
                    .placeholder("Describe what this element does", t.muted)
                    .color(t.text)
                    .w_full()
                    .h(100.)
                    .padding(12.)
                    .fill(t.panel)
                    .radius(12.)
                    .wrap()
                    .wrap_anywhere()
                    .on_edit(|s: &mut State| &mut s.review.sheet.as_mut().unwrap().purpose),
            );
        if sheet.purpose_limit() {
            list = list.child(line(
                "Remove another purpose to stay within 500 entries.",
                14.,
                t.amber,
            ));
        } else if sheet.purpose.text.len() > 4096 {
            list = list.child(line("Shorten the purpose to 4096 bytes.", 14., t.amber));
        } else {
            list = list.child(button(
                "apply-purpose",
                if sheet.purpose.text.trim().is_empty() {
                    "Remove purpose"
                } else {
                    "Keep purpose"
                },
                t,
                true,
                |s, tx| {
                    tx.blur();
                    if let Some(sheet) = s.review.sheet.as_mut() {
                        sheet.update_purpose();
                    }
                },
            ));
        }
        return list.child(button("cancel-purpose", "Cancel", t, false, |s, tx| {
            tx.blur();
            if let Some(sheet) = s.review.sheet.as_mut() {
                sheet.editing = None;
            }
        }));
    }
    if editable {
        list = list
            .child(
                text_input(&sheet.element, TextStyle::new(16., 400.))
                    .key("element-id")
                    .label("Element id")
                    .placeholder("HTML id", t.muted)
                    .color(t.text)
                    .w_full()
                    .h(48.)
                    .padding(12.)
                    .fill(t.panel)
                    .radius(12.)
                    .on_edit(|s: &mut State| &mut s.review.sheet.as_mut().unwrap().element),
            )
            .child(button("edit-purpose", "Edit purpose", t, false, |s, tx| {
                tx.blur();
                if let Some(sheet) = s.review.sheet.as_mut() {
                    sheet.edit(&sheet.element.text.clone());
                }
            }));
    }
    const PAGE: usize = 16;
    let keys = sheet
        .preview
        .ids
        .iter()
        .chain(sheet.doc.purposes.keys())
        .collect::<BTreeSet<_>>();
    let query = sheet.purpose_filter.text.trim().to_lowercase();
    let filter = keys.len() > PAGE || !query.is_empty();
    let keys = keys
        .into_iter()
        .filter(|key| query.is_empty() || key.to_lowercase().contains(&query))
        .collect::<Vec<_>>();
    let pages = keys.len().div_ceil(PAGE).max(1);
    let page = sheet.purpose_page.min(pages - 1);
    if filter {
        list = list.child(
            text_input(&sheet.purpose_filter, TextStyle::new(16., 400.))
                .key("review-filter-ids")
                .label("Filter element ids")
                .placeholder("Filter element ids", t.muted)
                .color(t.text)
                .w_full()
                .h(48.)
                .padding(12.)
                .fill(t.panel)
                .radius(12.)
                .on_edit(|s: &mut State| &mut s.review.sheet.as_mut().unwrap().purpose_filter)
                .on_input_change(|s: &mut State, _| {
                    if let Some(sheet) = s.review.sheet.as_mut() {
                        sheet.purpose_page = 0;
                    }
                }),
        );
        let mut nav = row()
            .w_full()
            .items_center()
            .gap(8.)
            .child(label(format!("{} / {pages}", page + 1), 14., 500., t.muted))
            .child(flex());
        for (next, id, caption) in [
            (page.checked_sub(1), "review-ids-back", "Previous"),
            (
                (page + 1 < pages).then_some(page + 1),
                "review-ids-next",
                "Next",
            ),
        ] {
            if let Some(next) = next {
                nav = nav.child(button(id, caption, t, false, move |s, tx| {
                    tx.blur();
                    if let Some(sheet) = s.review.sheet.as_mut() {
                        sheet.purpose_page = next;
                    }
                }));
            }
        }
        list = list.child(nav);
        if keys.is_empty() {
            list = list.child(line("No matching element ids.", 14., t.muted));
        }
    }
    for key in keys.into_iter().skip(page * PAGE).take(PAGE) {
        let title = format!("#{key}");
        let note = sheet
            .doc
            .purposes
            .get(key)
            .map_or("Add purpose", String::as_str);
        if editable {
            let id = key.clone();
            list = list.child(button(
                &format!("purpose-{id}"),
                &title,
                t,
                false,
                move |s, _| {
                    if let Some(sheet) = s.review.sheet.as_mut() {
                        sheet.edit(&id);
                    }
                },
            ));
        } else {
            list = list.child(label(title, 15., 600., t.text));
        }
        list = list.child(line(note, 14., t.muted));
    }
    list
}
