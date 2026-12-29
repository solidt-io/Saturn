use super::*;
use crate::{
    Appearance,
    style::{c, icon, label, spring, surface},
};
use rune_ui::{Drag, Phase, ScrollSpec, TextStyle, canvas, col, row, text_input};

pub(super) fn button(
    t: &Appearance,
    id: &str,
    name: &str,
    enabled: bool,
    primary: bool,
    press: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let (bg, fg) = if primary {
        (t.space, t.background)
    } else {
        (t.button, t.text)
    };
    let b = row()
        .key(format!("design-{id}"))
        .role("button")
        .label(name.to_owned())
        .h(30.)
        .px(12.)
        .gap(6.)
        .center()
        .radius(8.)
        .fill(c(bg))
        .child(label(name, 13., 500., fg).truncate());
    if enabled {
        b.focusable(true)
            .hover(c(if primary { t.accent } else { t.hover }))
            .on_press(press)
    } else {
        b.disabled(true).opacity(0.45)
    }
}

fn picker(s: &State, id: &str, name: &str, menu: Menu) -> El {
    let t = &s.theme;
    button(t, id, name, !s.design.busy, false, move |s, _| {
        let d = &mut s.design;
        d.menu = (d.menu != Some(menu)).then_some(menu);
    })
    .min_w(54.)
    .max_w(320.)
    .shrink()
    .child(icon("chev-d", 13., t.muted))
}

fn project_name(s: &State, id: &str) -> String {
    let machine = s.machine(id);
    let name = s
        .machines
        .iter()
        .find(|m| m.key == machine)
        .map_or(machine, |m| &m.name);
    let project = s
        .projects
        .iter()
        .find(|p| p.id == id)
        .map_or(id, |p| &p.name);
    format!("{name} · {project}")
}

fn header(s: &State) -> El {
    let t = &s.theme;
    let d = &s.design;
    let status = if d.review.is_some() {
        "Preview".to_owned()
    } else if d.dirty() {
        "Unsaved draft".into()
    } else {
        d.draft().map_or_else(
            || "Revision …".to_owned(),
            |draft| format!("Revision {}", draft.base.version),
        )
    };
    let can_review = !d.locked() && !d.dirty() && d.pen.is_empty() && d.draft().is_some();
    row()
        .key("design-heading")
        .w_full()
        .flex_wrap()
        .gap(8.)
        .center_y()
        .pb(16.)
        .border_sides([0., 0., 1., 0.], c(t.divider))
        .child(button(
            t,
            "back",
            "← Back to session",
            true,
            false,
            |s, tx| s.dispatch("chat", tx),
        ))
        .child(spring())
        .child(icon("canvas", 19., t.accent))
        .child(label("Design", 19., 650., t.text))
        .child(picker(
            s,
            "project",
            &project_name(s, &d.project),
            Menu::Project,
        ))
        .child(button(
            t,
            "proposals",
            "Proposals",
            can_review,
            false,
            |s, _| proposals(s),
        ))
        .child(button(
            t,
            "history",
            "History",
            can_review && d.draft().is_some_and(|x| x.base.version > 0),
            false,
            |s, _| history(s),
        ))
        .child(button(
            t,
            "artifacts",
            "Export Artifacts",
            artifacts::can_export(s),
            false,
            artifacts::export,
        ))
        .child(button(
            t,
            "variant",
            "Import variant",
            can_review,
            false,
            artifacts::import,
        ))
        .child(
            label(&status, 13., 400., t.muted)
                .key("design-status")
                .role("status")
                .label(status),
        )
        .child(button(t, "reload", "Reload", !d.locked(), false, reload))
        .child(button(
            t,
            "save",
            "Save design",
            !d.locked() && d.dirty(),
            true,
            |s, tx| save(s, None, tx),
        ))
}

fn review_bar(s: &State, r: &Review) -> El {
    let d = &s.design;
    let t = &s.theme;
    let mut bar = row()
        .key("design-review")
        .w_full()
        .min_h(46.)
        .gap(6.)
        .center_y()
        .flex_wrap();
    bar = if let Some(id) = r.proposal {
        let name = d
            .proposals
            .iter()
            .find(|p| p.id == id)
            .map(|p| proposal_name(s, p))
            .unwrap_or_default();
        bar.child(
            picker(s, "proposal", &name, Menu::Proposals)
                .max_w_full()
                .grow(1.),
        )
    } else {
        bar.child(picker(
            s,
            "revision",
            &format!("Revision {}", r.edit.version),
            Menu::History,
        ))
        .child(label(
            "Read only · Save the restored draft to publish it.",
            13.,
            400.,
            t.muted,
        ))
    };
    bar = bar
        .child(spring())
        .child(button(
            t,
            "compare",
            if d.comparing {
                "Show source"
            } else {
                "Compare"
            },
            !d.busy,
            false,
            |s, _| s.design.comparing = !s.design.comparing,
        ))
        .child(button(
            t,
            "latest",
            "Back to latest",
            !d.busy,
            false,
            |s, _| finish(s, false),
        ));
    if r.proposal.is_some() {
        bar = bar.child(button(
            t,
            "dismiss",
            "Dismiss proposal",
            !d.busy,
            false,
            |s, _| dismiss(s),
        ));
    }
    bar.child(button(
        t,
        "accept",
        if r.proposal.is_some() {
            "Use as draft"
        } else {
            "Restore as draft"
        },
        !d.busy && !r.conflict,
        true,
        |s, _| finish(s, true),
    ))
}

fn proposal_name(s: &State, p: &Proposal) -> String {
    let name = s
        .sessions
        .iter()
        .find(|x| x.id == p.session)
        .map_or(&p.session, |x| &x.title);
    format!("#{} · {} · based on revision {}", p.id, name, p.version)
}

fn menu(s: &State, which: Menu) -> El {
    let t = &s.theme;
    let mut items = col().w_full().gap(4.);
    let item = |id: &str, title: &str| {
        row()
            .key(format!("design-select-{id}"))
            .w_full()
            .h(28.)
            .px(10.)
            .center_y()
            .role("button")
            .label(title.to_owned())
            .focusable(true)
            .radius(6.)
            .hover(c(t.hover))
            .child(label(title, 13., 400., t.text).truncate())
    };
    match which {
        Menu::Project => {
            for p in &s.projects {
                let id = p.id.clone();
                items = items.child(
                    item(&id, &project_name(s, &id))
                        .on_press(move |s: &mut State, tx: &mut Tx| load(s, &id, tx)),
                );
            }
        }
        Menu::Agent => {
            for thread in chats(s) {
                let id = thread.id.clone();
                items = items.child(item(&id, &thread.title).on_press(move |s: &mut State| {
                    s.design.menu = None;
                    s.design.agent = Some(id.clone());
                }));
            }
        }
        Menu::History => {
            for &v in &s.design.history {
                items = items.child(
                    item(&v.to_string(), &format!("Revision {v}"))
                        .on_press(move |s: &mut State| inspect(s, v)),
                );
            }
        }
        Menu::Proposals => {
            for p in &s.design.proposals {
                let id = p.id;
                items = items.child(
                    item(&id.to_string(), &proposal_name(s, p))
                        .on_press(move |s: &mut State| preview(s, id)),
                );
            }
        }
    }
    col()
        .key("design-options")
        .w_full()
        .max_h(200.)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .fill(c(t.elevated))
        .border(1., c(t.border))
        .radius(9.)
        .padding(6.)
        .child(items)
}

fn draw(s: &mut State, drag: &mut Drag, _tx: &mut Tx) {
    let d = &mut s.design;
    if d.locked() || d.draw_off || drag.w <= 0. || drag.h <= 0. || drag.cancelled {
        d.pen.clear();
        return;
    }
    let x = (drag.x * 1200. / drag.w).round().clamp(0., 1200.) as u16;
    let y = (drag.y * 800. / drag.h).round().clamp(0., 800.) as u16;
    if drag.phase == Phase::Down {
        d.pen = vec![[x, y]];
        return;
    }
    let Some(&[a, b]) = d.pen.last() else {
        return;
    };
    if drag.phase == Phase::Move {
        if d.pen.len() <= 30000 && f32::from(a.abs_diff(x)).hypot(f32::from(b.abs_diff(y))) >= 2. {
            d.pen.push([x, y]);
        }
        return;
    }
    let mut stroke = std::mem::take(&mut d.pen);
    stroke.push([x, y]);
    let Some(edit) = d.editor_mut() else {
        return;
    };
    if edit.strokes.len() >= 500
        || edit.strokes.iter().map(Vec::len).sum::<usize>() + stroke.len() > 30_000
    {
        d.error =
            Some("The sketch has reached its limit. Undo a stroke before drawing more.".into());
        return;
    }
    edit.strokes.push(stroke);
    d.changed();
}

fn sheet(s: &State, edit: &Editor) -> El {
    let d = &s.design;
    let scale = d.scale.max(0.01);
    let ink = saturn_design::sketch(&edit.strokes, &d.pen, scale);
    let mut strokes = canvas(ink)
        .key("design-sketch")
        .label("Sketch")
        .absolute(0., 0.)
        .w_full()
        .h_full();
    if !d.locked() && !d.draw_off {
        strokes = strokes.on_drag(draw);
    }
    col()
        .w_full()
        .aspect_ratio(1.5)
        .fill(c(0xffffff))
        .radius(8.)
        .clip_soft(0.)
        .on_layout_tx(|s: &mut State, [_, _, w, _], tx| {
            if (s.design.scale - w / 1200.).abs() < 0.00001 {
                tx.live_only();
            } else {
                s.design.scale = w / 1200.;
            }
        })
        .child(
            edit.preview
                .render(scale, d.selected.as_deref())
                .absolute(0., 0.),
        )
        .child(strokes)
}

fn work(s: &State, edit: &Editor) -> El {
    let t = &s.theme;
    let d = &s.design;
    let drawing = !d.draw_off && d.review.is_none();
    let controls = row()
        .w_full()
        .min_h(46.)
        .gap(6.)
        .center_y()
        .flex_wrap()
        .child(button(
            t,
            "draw",
            if drawing { "Drawing on" } else { "Drawing off" },
            !d.locked(),
            drawing,
            |s, _| s.design.draw_off = !s.design.draw_off,
        ))
        .child(button(
            t,
            "undo",
            "Undo stroke",
            !d.locked() && !edit.strokes.is_empty(),
            false,
            |s, _| {
                if let Some(editor) = s.design.editor_mut() {
                    editor.strokes.pop();
                    s.design.changed();
                }
            },
        ))
        .child(spring())
        .child(label("1200 × 800", 13., 400., t.muted));
    let target = chats(s)
        .find(|x| Some(&x.id) == d.agent.as_ref())
        .or_else(|| chats(s).next());
    let mut bottom = row().w_full().min_h(46.).center_y().gap(6.);
    if let Some(thread) = target {
        let id = thread.id.clone();
        bottom = bottom
            .child(
                picker(s, "agent", &thread.title, Menu::Agent)
                    .grow(1.)
                    .max_w_full(),
            )
            .child(button(
                t,
                "handoff",
                "Add to chat",
                !d.locked(),
                false,
                move |s, tx| save(s, Some(id.clone()), tx),
            ));
    } else {
        bottom = bottom.child(
            label(
                "Open a chat in this project to send a design.",
                13.,
                400.,
                t.muted,
            )
            .wrap(),
        );
    }
    let mut area = col()
        .key("design-canvas")
        .min_w(0.)
        .child(controls)
        .child(sheet(s, edit))
        .child(bottom);
    if edit.preview.limited {
        area = area.child(
            label(
                "Some elements or styles are outside the native preview's limits.",
                12.,
                400.,
                t.waiting,
            )
            .wrap(),
        );
    }
    area
}

fn source(s: &State, edit: &Editor, stack: bool) -> El {
    let d = &s.design;
    let t = &s.theme;
    let mut modes = row()
        .key("design-modes")
        .w_full()
        .min_h(46.)
        .gap(6.)
        .center_y();
    for (mode, title) in [
        (Mode::Html, "HTML"),
        (Mode::Css, "CSS"),
        (Mode::Purpose, "Purpose"),
    ] {
        modes = modes.child(button(
            t,
            title,
            title,
            true,
            d.mode == mode,
            move |s, _| {
                s.design.mode = mode;
                s.design.selected = None;
            },
        ));
    }
    let mut panel = col().key("design-source").min_w(0.).gap(10.).child(modes);
    panel = if stack {
        panel.w_full()
    } else {
        panel.w_frac(0.32).min_w(270.)
    };
    if d.mode != Mode::Purpose {
        let html = d.mode == Mode::Html;
        let editor = if html { &edit.html } else { &edit.css };
        let placeholder = if html {
            "<button id=\"save\">Save</button>"
        } else {
            "#save { padding: 12px; }"
        };
        let input = text_input(
            editor,
            TextStyle::new(t.code_font, 400.)
                .mono()
                .lh(t.code_font * 1.5),
        )
        .key(if html { "design-html" } else { "design-css" })
        .label("Design source")
        .w_full()
        .grow(1.)
        .min_h(280.)
        .padding(11.)
        .radius(8.)
        .fill(c(t.code))
        .border(1., c(t.border))
        .color(c(t.text))
        .placeholder(placeholder, c(t.dim))
        .read_only(d.locked())
        .on_edit_opt(move |s: &mut State| {
            s.design
                .editor_mut()
                .map(|edit| if html { &mut edit.html } else { &mut edit.css })
        })
        .on_input_change(|s: &mut State, _| {
            let Some(edit) = s.design.editor_mut() else {
                return;
            };
            edit.preview = Preview::parse(&edit.html.text, &edit.css.text);
            edit.sync_purposes();
            s.design.changed();
        });
        return panel.child(input);
    }
    panel = panel.child(
        label(
            "Give each HTML element an id to describe its behavior here.",
            13.,
            400.,
            t.muted,
        )
        .key("design-explain")
        .wrap(),
    );
    let visible = edit
        .preview
        .ids
        .iter()
        .collect::<std::collections::BTreeSet<_>>();
    let query = d.purpose_filter.text.trim().to_lowercase();
    let ids = edit
        .preview
        .ids
        .iter()
        .chain(edit.purposes.keys().filter(|id| !visible.contains(id)))
        .filter(|id| query.is_empty() || id.to_lowercase().contains(&query))
        .collect::<Vec<_>>();
    const PAGE: usize = 24;
    let pages = ids.len().div_ceil(PAGE).max(1);
    let page = d.purpose_page.min(pages - 1);
    if edit.purposes.len() > PAGE || !query.is_empty() {
        let hint = format!(
            "{} {} · {} / {pages}",
            ids.len(),
            if ids.len() == 1 { "match" } else { "matches" },
            page + 1
        );
        panel = panel
            .child(
                text_input(&d.purpose_filter, TextStyle::new(13., 400.))
                    .key("design-purpose-filter")
                    .label("Filter element ids")
                    .w_full()
                    .h(32.)
                    .px(10.)
                    .placeholder("Filter element ids", c(t.dim))
                    .fill(c(t.code))
                    .radius(7.)
                    .color(c(t.text))
                    .on_edit(|s: &mut State| &mut s.design.purpose_filter)
                    .on_input_change(|s: &mut State, _| s.design.purpose_page = 0),
            )
            .child(
                row()
                    .w_full()
                    .gap(6.)
                    .center_y()
                    .flex_wrap()
                    .child(
                        label(&hint, 12., 500., t.muted)
                            .key("design-purpose-page")
                            .role("status")
                            .label(hint),
                    )
                    .child(spring())
                    .child(button(
                        t,
                        "purposes-prev",
                        "Back",
                        page > 0,
                        false,
                        move |s, _| s.design.purpose_page = page.saturating_sub(1),
                    ))
                    .child(button(
                        t,
                        "purposes-next",
                        "Next",
                        page + 1 < pages,
                        false,
                        move |s, _| s.design.purpose_page = page + 1,
                    )),
            );
    }
    let mut list = col()
        .key("design-purpose-fields")
        .w_full()
        .gap(10.)
        .max_h(if stack {
            390.
        } else {
            (d.scale * 800.).clamp(280., 740.)
        })
        .scroll(ScrollSpec::default());
    for id in ids.into_iter().skip(page * PAGE).take(PAGE) {
        let input = &edit.purposes[id];
        let note = if !visible.contains(id) {
            " (missing)"
        } else if edit.preview.duplicates.contains(id) {
            " (duplicate id)"
        } else {
            ""
        };
        let (key, selected) = (id.clone(), id.clone());
        list = list
            .child(
                label(format!("#{id}{note}"), 13., 500., t.muted)
                    .key(format!("design-label-{id}"))
                    .wrap(),
            )
            .child(
                text_input(input, TextStyle::new(13., 400.).lh(19.5))
                    .key(format!("design-purpose-{id}"))
                    .label(format!("Purpose of {id}"))
                    .w_full()
                    .h(72.)
                    .padding(10.)
                    .radius(8.)
                    .border(1., c(t.border))
                    .color(c(t.text))
                    .fill(c(t.code))
                    .read_only(d.locked())
                    .on_edit_opt(move |s: &mut State| s.design.editor_mut()?.purposes.get_mut(&key))
                    .on_input_change(|s: &mut State, _| s.design.changed())
                    .on_focus_change(move |s: &mut State, focused, _| {
                        if focused {
                            s.design.selected = Some(selected.clone());
                        } else if s.design.selected.as_ref() == Some(&selected) {
                            s.design.selected = None;
                        }
                    }),
            );
    }
    panel.child(list)
}

pub(super) fn render(s: &State, _cx: &mut Cx<State>) -> El {
    let d = &s.design;
    let t = &s.theme;
    let mut page = col()
        .w_full()
        .gap(18.)
        .padding((d.width * 0.025).clamp(16., 36.))
        .child(header(s));
    if let Some(conflict) = d.draft().and_then(Draft::conflict) {
        page = page.child(conflict_panel(s, conflict));
    }
    if let Some(review) = &d.review {
        page = page.child(review_bar(s, review));
        if review.conflict {
            page=page.child(label("This proposal could not be merged. Ask the agent to read the latest revision and propose again.",13.,400.,t.waiting).wrap());
        }
    }
    if d.confirm {
        page = page.child(
            row()
                .key("design-confirm")
                .gap(8.)
                .center_y()
                .flex_wrap()
                .child(label("Discard design draft?", 14., 600., t.text))
                .child(button(t, "cancel", "Keep editing", true, false, |s, _| {
                    s.design.confirm = false
                }))
                .child(button(t, "discard", "Discard", true, false, reload)),
        );
    }
    if let Some(menu_key) = d.menu {
        page = page.child(menu(s, menu_key));
    }
    if let Some(error) = &d.error {
        page = page.child(label(error, 13., 400., t.waiting).role("alert").wrap());
    }
    if d.comparing
        && let (Some(review), Some(saved)) = (&d.review, d.draft())
    {
        page = page.child(compare::render(s, review, saved, d.width < 760.));
    } else if let Some(edit) = d.editor() {
        let stack = d.width < 760.;
        let left = work(s, edit);
        let body = if stack {
            col().child(left.w_full())
        } else {
            row().child(left.grow(1.).shrink().flex_basis(0.))
        };
        page = page.child(
            body.key("design-work")
                .w_full()
                .gap(18.)
                .child(source(s, edit, stack)),
        );
    } else if d.project.is_empty() {
        page = page.child(label(
            "Choose a project to start a design.",
            14.,
            400.,
            t.muted,
        ));
    } else if d.reading {
        page = page.child(label("Loading design…", 14., 400., t.muted));
    }
    surface(t)
        .key("design-page")
        .w_full()
        .h_full()
        .min_h(0.)
        .min_w(0.)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .on_layout_tx(|s: &mut State, [_, _, w, _], tx| {
            if s.design.width == w {
                tx.live_only();
            } else {
                s.design.width = w;
            }
        })
        .child(page)
}

fn conflict_panel(s: &State, conflict: &saturn_design::Conflict) -> El {
    let t = &s.theme;
    let difference = conflict.difference();
    let heading = format!(
        "{} · Revision {} · {} remaining",
        difference.name, difference.revision, difference.remaining
    );
    let mut variants = if s.design.width < 760. { col() } else { row() }
        .w_full()
        .gap(10.);
    for (mine, caption, detail, id, action) in [
        (
            true,
            "Your draft",
            difference.local.as_str(),
            "keep-local",
            "Keep mine",
        ),
        (
            false,
            "Published",
            difference.published.as_str(),
            "use-published",
            "Use published",
        ),
    ] {
        let mut card = col()
            .gap(8.)
            .padding(10.)
            .radius(8.)
            .min_w(0.)
            .fill(c(t.code))
            .child(label(caption, 12., 600., t.muted));
        if let Some(preview) = conflict.sketch_preview(mine) {
            card = card.child(preview.key(format!("design-sketch-{id}")));
        }
        card = card
            .child(
                label(detail, 13., 400., t.text)
                    .selectable(true)
                    .wrap_anywhere()
                    .key(format!("design-difference-{id}"))
                    .label(detail),
            )
            .child(
                button(t, id, action, true, false, move |s, _| {
                    conflict::resolve(s, mine)
                })
                .self_start(),
            );
        variants = variants.child(if s.design.width < 760. {
            card.w_full()
        } else {
            card.grow(1.).shrink().flex_basis(0.)
        });
    }
    col()
        .key("design-conflict")
        .role("group")
        .label(&heading)
        .w_full()
        .gap(9.)
        .padding(12.)
        .radius(10.)
        .fill(c(t.panel))
        .border(1., c(t.border))
        .child(label(heading, 14., 600., t.text).wrap())
        .child(variants)
}
