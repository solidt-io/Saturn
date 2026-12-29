use super::*;

fn confirm(s: &mut State, tx: &mut Tx) {
    let d = current(s);
    match d.dialog.take() {
        Some(Dialog::Discard(target)) => follow(s, target, tx),
        Some(Dialog::Delete) => {
            if let Some(page) = &d.page {
                let req = Request::Remove {
                    id: page.id,
                    version: page.version,
                };
                request(s, req, tx);
            }
        }
        Some(Dialog::Proposal(_, page)) => {
            d.title.replace_text(page.title);
            d.body.replace_text(page.body);
            d.mode = Mode::Write;
            tx.focus("doc-body", false);
        }
        _ => {}
    }
}

fn choose(s: &mut State, id: u64, tx: &mut Tx) {
    let d = current(s);
    match d.dialog.take() {
        Some(Dialog::Parent) => d.parent = (id > 0).then_some(id),
        Some(Dialog::Link) => {
            if let Some(target) = d.index.iter().find(|p| p.id == id) {
                let name = target.revision.title.replace(['[', ']', '\\'], "");
                d.body.insert(&format!("[{name}](#page-{id})"));
                tx.focus("doc-body", false);
            }
        }
        _ => {}
    }
}

const TEMPLATES: [(&str, &str); 3] = [
    (
        "Project brief",
        "## Why now?\n\n## Goals\n\n- \n\n## Milestones\n\n| Milestone | Owner | Target |\n| --- | --- | --- |\n| | | |\n\n## Risks\n\n",
    ),
    (
        "Meeting notes",
        "## Attendees\n\n## Agenda\n\n## Decisions\n\n## Follow-up\n\n- [ ] ",
    ),
    (
        "Decision record",
        "## Context\n\n## Options considered\n\n## Decision\n\n> Proposed\n\n## Consequences\n\n",
    ),
];

pub(super) fn render(s: &State, d: &Library) -> Option<El> {
    let t = &s.theme;
    let mut body = col().w_full().gap(8.);
    let mut buttons = line()
        .w_full()
        .child(spring())
        .child(button(t, "doc-dialog-cancel", "Cancel", false).on_press(dismiss));
    let caption = match d.dialog.as_ref()? {
        Dialog::Discard(_) => {
            body = body.child(note(t, "Your unsaved changes to this page will be lost."));
            buttons =
                buttons.child(primary(t, "doc-discard", "check", "Discard").on_press(confirm));
            "Discard your draft?"
        }
        Dialog::Delete => {
            body = body.child(note(
                t,
                "This also deletes every revision. Move child pages before deleting a parent.",
            ));
            buttons = buttons
                .child(primary(t, "doc-confirm-delete", "check", "Delete page").on_press(confirm));
            "Delete this page?"
        }
        Dialog::Task => {
            body = body.child(
                button(t, "doc-task-none", "No linked task", d.task.is_none()).on_press(
                    |s: &mut State| {
                        current(s).task = None;
                        dismiss(s);
                    },
                ),
            );
            for (id, title) in tasks(s) {
                body = body.child(
                    button(
                        t,
                        format!("doc-task-{id}"),
                        &title,
                        d.task.as_ref() == Some(&id),
                    )
                    .w_full()
                    .on_press(move |s: &mut State| {
                        current(s).task = Some(id.clone());
                        dismiss(s);
                    }),
                );
            }
            "Link a task"
        }
        Dialog::Link | Dialog::Parent => {
            let link = matches!(d.dialog, Some(Dialog::Link));
            if !link {
                body = body.child(
                    button(t, "doc-parent-root", "Top level", d.parent.is_none())
                        .on_press(|s: &mut State, tx: &mut Tx| choose(s, 0, tx)),
                );
            }
            for entry in &d.index {
                let id = entry.id;
                if d.page.as_ref().is_some_and(|p| p.id == id) {
                    continue;
                }
                body = body.child(
                    button(
                        t,
                        format!("doc-target-{id}"),
                        &entry.revision.title,
                        !link && d.parent == Some(id),
                    )
                    .w_full()
                    .on_press(move |s: &mut State, tx: &mut Tx| choose(s, id, tx)),
                );
            }
            if link {
                "Insert a page link"
            } else {
                "Choose a parent"
            }
        }
        Dialog::Template => {
            for (i, (title, template)) in TEMPLATES.into_iter().enumerate() {
                body = body.child(
                    button(t, format!("doc-template-{i}"), title, false)
                        .w_full()
                        .on_press(move |s: &mut State, tx: &mut Tx| {
                            navigate(
                                s,
                                Target::Create(Page {
                                    title: title.into(),
                                    body: template.into(),
                                    ..Page::default()
                                }),
                                tx,
                            )
                        }),
                );
            }
            "Choose a starting point"
        }
        Dialog::Import | Dialog::Export => {
            let import = matches!(d.dialog, Some(Dialog::Import));
            let title = if import {
                "Import Markdown"
            } else {
                "Export Markdown"
            };
            #[cfg(not(target_arch = "wasm32"))]
            {
                let message = if import {
                    "Choose a local file up to 256 KiB. Review the new draft before saving. Links refer to this library."
                } else {
                    "Enter a new local file path. Only the Markdown body will be exported. Existing files are never replaced."
                };
                let path = input(t, "doc-path", "/path/to/page.md", &d.path, |s| {
                    &mut current(s).path
                })
                .on_submit(files::submit);
                body = body.child(note(t, message)).child(
                    line()
                        .w_full()
                        .child(flex(path))
                        .child(button(t, "doc-browse", "Browse", false).on_press(files::browse)),
                );
            }
            #[cfg(target_arch = "wasm32")]
            {
                body = body.child(files::instructions(t, d, import));
            }
            if let Some(error) = &d.error {
                body = body.child(label(error, 12., 500., t.error).wrap());
            }
            buttons =
                buttons.child(primary(t, "doc-transfer", "check", title).on_press(files::submit));
            title
        }
        Dialog::Proposal(name, page) => {
            body=body.child(note(t,"Review the proposed text. Applying updates your draft. Save the page separately."))
                .child(label(&page.title,16.,600.,t.text).wrap())
                .child(mono(&page.body,12.,t.muted).wrap().selectable(true));
            buttons = buttons.child(
                primary(t, "doc-apply-proposal", "check", "Apply to draft").on_press(confirm),
            );
            name
        }
    };
    Some(dialog(t, "doc-dialog", caption, body, buttons, dismiss))
}
