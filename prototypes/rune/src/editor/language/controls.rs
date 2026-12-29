use super::*;
use rune_ui::Color;

fn dismiss(s: &mut State, tx: &mut Tx) {
    s.editor.pane.language.dialog = None;
    s.editor.pane.focus(tx);
}

fn perform(
    key: &'static str,
    title: &'static str,
    command: fn(&mut State, &mut Tx) -> Result<()>,
    t: &Appearance,
) -> El {
    view::button(key, title, t)
        .fill(c(t.selected))
        .child(label(title, 12., 600., t.text))
        .on_press(move |s: &mut State, tx: &mut Tx| {
            if let Err(e) = command(s, tx) {
                s.editor.pane.error = Some(format!("{e:#}"));
            }
        })
}

fn short(text: &str) -> String {
    if text.is_empty() {
        return "∅".into();
    }
    let mut result = text.chars().take(78).collect::<String>().replace('\n', "↵");
    if result.len() < text.len() {
        result.push('…')
    }
    result
}

pub(in crate::editor) fn dialog(p: &Pane, t: &Appearance) -> Option<El> {
    let dialog = p.language.dialog.as_ref()?;
    let mut frame = col()
        .key("editor-language-dialog")
        .label("Editor action")
        .role("dialog")
        .modal_tx(true, dismiss)
        .w((p.width - 36.).clamp(240., 520.))
        .shrink()
        .min_h(0.)
        .padding(16.)
        .gap(10.)
        .fill(c(t.elevated))
        .border(1., c(t.border))
        .radius(14.);
    let title = |name: &str| label(name, 15., 700., t.text);
    let explain = |body: &str| label(body, 13., 400., t.muted).wrap();
    let action = match dialog {
        Dialog::Launch(launch) => {
            let warning = "This program runs with your local permissions and receives unsaved \
                text for supported files you open here. A language server may run project build \
                tools. Continue only if you trust both the server and this checkout.";
            frame = frame
                .child(title("Start a local language server?"))
                .child(mono(launch.exe.display().to_string(), 12., t.accent).wrap())
                .child(mono(launch.root.display().to_string(), 12., t.text).wrap())
                .child(explain(warning));
            perform(OPEN_SERVER, "Start for this session", super::launch, t)
        }
        Dialog::Rename(input) => {
            let message = if p.language.server.is_some() {
                "Review the proposed edits before applying them."
            } else {
                "Local mode matches identifiers in this buffer. A language server can \
                distinguish bindings across files."
            };
            let name = field(input, RENAME, "New name", "New name", t)
                .on_edit_opt(
                    |s: &mut State| match s.editor.pane.language.dialog.as_mut() {
                        Some(Dialog::Rename(input)) => Some(input.as_mut()),
                        _ => None,
                    },
                )
                .on_submit(|s: &mut State, tx: &mut Tx| {
                    if let Err(e) = submit_rename(s, tx) {
                        s.editor.pane.error = Some(e.to_string())
                    }
                });
            frame = frame
                .child(title("Rename"))
                .child(explain(message))
                .child(row().w_full().child(name));
            perform("editor-confirm-name", "Preview changes", submit_rename, t)
        }
        Dialog::Reload(disk) => {
            let b = p.current()?;
            frame = frame
                .child(title("Compare with disk"))
                .child(mono(&b.path, 12., t.muted).ellipsis("…"))
                .child(mono(disk.first_difference(b), 12., t.text).wrap())
                .child(explain(
                    "Reload keeps your current edits in undo history. No file is written.",
                ));
            if disk.revision != b.revision {
                let warning = "The disk file changed. Keep edits uses that version as the \
                    new base. Saving later replaces it with your buffer.";
                frame = frame.child(explain(warning)).child(perform(
                    "editor-keep-draft",
                    "Keep edits on the new base",
                    |s, tx| reload::resolve(s, tx, true),
                    t,
                ));
            }
            perform(
                "editor-confirm-reload",
                "Reload file",
                |s, tx| reload::resolve(s, tx, false),
                t,
            )
        }
        Dialog::Changes(files) => {
            let count = files.iter().map(|file| file.changes.len()).sum::<usize>();
            frame = frame.child(title("Review changes")).child(explain(&format!(
                "{count} edits across {} files. Changes stay unsaved in their tabs.",
                files.len()
            )));
            let mut list = col()
                .w_full()
                .min_h(0.)
                .shrink()
                .max_h(310.)
                .gap(4.)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .fill(c(t.side))
                .radius(8.)
                .padding(10.);
            for file in files {
                list = list.child(label(&file.path, 12., 600., t.text).ellipsis("…"));
                let Some(b) = p.tabs.iter().find(|b| b.doc.id == file.document) else {
                    continue;
                };
                for (a, boundary, new) in &file.changes {
                    let old = b.text.text.get(*a..*boundary).unwrap_or_default();
                    list = list
                        .child(mono(format!("− {}", short(old)), 12., t.error).ellipsis("…"))
                        .child(mono(format!("+ {}", short(new)), 12., t.idle).ellipsis("…"));
                }
            }
            frame = frame.child(list);
            perform(APPLY, "Apply edits", accept, t)
        }
    };
    let controls = row()
        .w_full()
        .gap(8.)
        .child(spring())
        .child(
            view::button("editor-server-cancel", "Cancel", t)
                .child(label("Cancel", 12., 500., t.muted))
                .on_press(dismiss),
        )
        .child(action);
    Some(
        col()
            .key("editor-language-shade")
            .pin(Some(0.), Some(0.), Some(0.), Some(0.))
            .center()
            .py(12.)
            .fill(Color::BLACK.alpha(0.64))
            .child(frame.child(controls)),
    )
}
