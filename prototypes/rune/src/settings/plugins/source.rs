//! Opening a local source never evaluates it. Preview is a one-shot action.
//! An existing grant gives the active bar its own independent watcher.
use super::*;
use crate::extensions::{Package, Slot};

mod preview;

const STARTER: &str = r#"pub fn layout() {
    ui::row([
        ui::icon("folder"),
        ui::value("project"),
        ui::spacer(),
        ui::button("Search", "search"),
        ui::button("Layout", "settings:layout"),
    ])
}
"#;

#[derive(Clone, Copy, PartialEq)]
enum Leave {
    List,
    Reload,
}

pub(super) struct Editor {
    package: Option<Package>,
    id: TextEdit,
    slot: Slot,
    original: String,
    text: TextEdit,
    error: Option<String>,
    confirm: Option<Leave>,
    preview: Option<preview::Preview>,
}

impl Editor {
    fn new(package: Option<Package>, slot: Slot, original: String) -> Self {
        // Only auto-preview the compiled-in starter and bundled package.
        let preview = package
            .as_ref()
            .is_none_or(|p| p.builtin)
            .then(|| preview::Preview::compile(&original));
        Self {
            package,
            preview,
            slot,
            id: TextEdit::default(),
            text: scripts::editor(original.clone()),
            original,
            error: None,
            confirm: None,
        }
    }

    pub(super) fn dirty(&self) -> bool {
        self.original != self.text.text || !self.id.text.is_empty()
    }
}

pub(super) fn open(s: &mut State, package: Option<&Package>, tx: &mut Tx) {
    let source = match package {
        None => Editor::new(None, Slot::Toolbar, STARTER.into()),
        Some(pkg) => match s.extensions.source(pkg) {
            Ok(code) => Editor::new(Some(pkg.clone()), pkg.slot, code),
            Err(error) => {
                s.extensions.error = Some(format!("{} · {error:#}", pkg.name));
                return;
            }
        },
    };
    s.extensions.pending = None;
    s.settings.plugins.confirm = None;
    s.settings.plugins.source = Some(source);
    tx.scroll_to("settings-content", 0., 0.);
    if package.is_none() {
        tx.focus_when_shown("extension-id", false);
    }
}

fn request_leave(s: &mut State, action: Leave, tx: &mut Tx) {
    if let Some(editor) = &mut s.settings.plugins.source {
        if editor.dirty() {
            editor.confirm = Some(action);
        } else {
            leave(s, action, tx);
        }
    }
}

fn leave(s: &mut State, action: Leave, tx: &mut Tx) {
    let Some(editor) = &mut s.settings.plugins.source else {
        return;
    };
    editor.confirm = None;
    match action {
        Leave::List => s.settings.plugins.source = None,
        Leave::Reload => {
            let Some(pkg) = &editor.package else { return };
            match s.extensions.source(pkg) {
                Ok(code) => {
                    editor.text = scripts::editor(code.clone());
                    editor.original = code;
                    editor.preview = None;
                    editor.error = None;
                    tx.focus_when_shown("extension-code", false);
                }
                Err(error) => {
                    // A missing file, or a new manifest, must leave the draft intact.
                    editor.error = Some(format!("{error:#}"));
                }
            }
        }
    }
    tx.scroll_to("settings-content", 0., 0.);
}

fn save(s: &mut State, tx: &mut Tx) {
    let Some(editor) = &mut s.settings.plugins.source else {
        return;
    };
    let code = &editor.text.text;
    let id = editor.id.text.trim();
    let result = if let Some(pkg) = &editor.package {
        if pkg.builtin {
            return;
        }
        s.extensions.save(pkg, &editor.original, code)
    } else {
        s.extensions.create(id, editor.slot, code)
    };
    match result {
        Err(e) => editor.error = Some(format!("{e:#}")),
        Ok(()) if editor.package.is_some() => {
            editor.original.clone_from(code);
            editor.error = None;
            editor.confirm = None;
            s.notice = Some("Plugin script saved".into());
        }
        Ok(()) => {
            s.notice = Some(format!("Created {id} · Enable it when you’re ready"));
            s.settings.plugins.query = TextEdit::default();
            s.settings.plugins.source = None;
            tx.scroll_to("settings-content", 0., 0.);
        }
    }
}

fn new_package(s: &State, editor: &Editor, narrow: bool) -> El {
    let t = &s.theme;
    let input = text_input(&editor.id, TextStyle::new(13., 400.))
        .key("extension-id")
        .label("Plugin ID")
        .single_line()
        .placeholder("my-toolbar", c(t.dim))
        .color(c(t.text))
        .h(34.)
        .px(10.)
        .py(8.)
        .radius(8.)
        .fill(c(t.side))
        .border(1., c(if editor.id.focused { t.ink } else { t.border }))
        .on_edit_opt(|s: &mut State| s.settings.plugins.source.as_mut().map(|e| &mut e.id));
    let mut fields = if narrow {
        col().child(input.w_full())
    } else {
        row().center_y().child(input.w(0.).grow(1.))
    };
    let mut slots = row().gap(6.);
    for (key, slot) in [
        ("extension-toolbar", Slot::Toolbar),
        ("extension-statusbar", Slot::Statusbar),
    ] {
        slots = slots.child(
            controls::pill(t, key, slot.label(), slot == editor.slot)
                .radius(8.)
                .on_press(move |s: &mut State| {
                    if let Some(editor) = &mut s.settings.plugins.source {
                        editor.slot = slot;
                    }
                }),
        );
    }
    fields = fields.w_full().gap(10.).child(slots);
    let id = editor.id.text.trim();
    let path = if saturn_tools::plugins::valid_id(id) {
        s.extensions.root.join(id)
    } else {
        s.extensions.root.join("<plugin-id>")
    };
    col().w_full().gap(10.)
        .child(label("New Rune plugin",16.,600.,t.text))
        .child(fields)
        .child(label("Saturn will create plugin.toml and ui.rn in the folder below. The plugin starts disabled.",13.,400.,t.muted).wrap())
        .child(mono(path.display().to_string(),12.,t.muted).wrap_anywhere())
}

pub(super) fn render(s: &State, editor: &Editor, width: f32, height: f32) -> El {
    let t = &s.theme;
    let new = editor.package.is_none();
    let builtin = editor.package.as_ref().is_some_and(|p| p.builtin);
    let narrow = width < 505.;
    let mut head = row()
        .w_full()
        .center_y()
        .gap(8.)
        .child(
            row()
                .key("extension-back")
                .label("Back to plugins")
                .role("button")
                .focusable(true)
                .h(32.)
                .center()
                .gap(6.)
                .radius(7.)
                .px(7.)
                .hover(c(t.hover))
                .child(icon("back", 15., t.accent))
                .child(label("All plugins", 13., 500., t.accent))
                .on_press(|s: &mut State, tx: &mut Tx| {
                    request_leave(s, Leave::List, tx);
                }),
        )
        .child(spring());
    if let Some(pkg) = &editor.package {
        head = head.child(
            controls::pill(t, "extension-copy-code", "Copy code", false)
                .radius(8.)
                .on_press(|s: &mut State, tx: &mut Tx| {
                    if let Some(editor) = &s.settings.plugins.source {
                        tx.copy(&editor.text.text);
                        s.notice = Some("Plugin code copied".into());
                    }
                }),
        );
        if pkg.builtin && !s.extensions.bundled_only {
            head = head.child(
                controls::pill(t, "extension-fork", "Use as template", true)
                    .radius(8.)
                    .on_press(|s: &mut State, tx: &mut Tx| {
                        if let Some(editor) = &mut s.settings.plugins.source {
                            editor.package = None;
                            tx.focus_when_shown("extension-id", false);
                        }
                    }),
            );
        }
    }
    if !builtin {
        let save_button = controls::pill(
            t,
            "extension-save",
            if new { "Create files" } else { "Save file" },
            true,
        )
        .radius(8.)
        .on_press(save);
        head = head.child(if new && editor.id.text.trim().is_empty() {
            save_button.inert().opacity(0.5)
        } else {
            save_button
        });
    }
    let mut body = col().w_full().gap(12.).child(head);
    if let Some(action) = editor.confirm.filter(|_| editor.dirty()) {
        let discard = match action {
            Leave::List => "Discard",
            Leave::Reload => "Discard and reload",
        };
        body = body.child(
            controls::group(t)
                .child(label("Discard your unsaved changes?", 13., 600., t.text))
                .child(
                    row()
                        .w_full()
                        .gap(8.)
                        .child(
                            controls::pill(t, "extension-keep", "Keep editing", false).on_press(
                                |s: &mut State| {
                                    if let Some(e) = &mut s.settings.plugins.source {
                                        e.confirm = None;
                                    }
                                },
                            ),
                        )
                        .child(
                            controls::pill(t, "extension-discard", discard, false)
                                .on_press(move |s: &mut State, tx: &mut Tx| leave(s, action, tx)),
                        ),
                ),
        );
    }
    if let Some(pkg) = &editor.package {
        let path = if builtin {
            format!("Built in  ·  {}  ·  Read only", pkg.slot.label())
        } else {
            s.extensions
                .root
                .join(&pkg.id)
                .join("ui.rn")
                .display()
                .to_string()
        };
        body = body
            .child(label(&pkg.name, 16., 600., t.text).wrap())
            .child(mono(path, 12., t.muted).wrap_anywhere());
    } else {
        body = body.child(new_package(s, editor, narrow));
    }
    if let Some(issue) = editor.error.as_deref().or_else(|| {
        editor
            .package
            .as_ref()
            .and_then(|pkg| s.extensions.issue(pkg))
    }) {
        body = body.child(label(issue, 13., 400., t.error).wrap_anywhere());
    }
    let (panel, panel_height) = preview::render(s, editor, width);
    body = body.child(panel);
    let available = (height
        - panel_height
        - if new {
            if narrow { 365. } else { 311. }
        } else {
            251.
        })
    .clamp(195., 1000.);
    let source = scripts::source_editor(t, &editor.text, available)
        .key("extension-code")
        .label("Plugin source")
        .read_only(builtin)
        .on_edit_opt(|s: &mut State| s.settings.plugins.source.as_mut().map(|e| &mut e.text))
        .build(&scripts::source_kit(t))
        .on_key_preview(move |s: &mut State, e: &KeyEvent, tx: &mut Tx| {
            if !builtin && !new && e.is_command('s') {
                save(s, tx);
                true
            } else {
                false
            }
        });
    let mut caption = row()
        .w_full()
        .center_y()
        .px(12.)
        .h(38.)
        .gap(8.)
        .fill(c(t.elevated))
        .child(icon("doc", 14., t.accent))
        .child(label("ui.rn", 13., 500., t.text))
        .child(spring());
    if !new && !builtin {
        caption = caption.child(
            row()
                .key("extension-reload")
                .label("Reload file")
                .role("button")
                .focusable(true)
                .h(28.)
                .center()
                .gap(5.)
                .px(7.)
                .radius(7.)
                .hover(c(t.hover))
                .child(icon("refresh", 14., t.muted))
                .child(label("Reload file", 12., 500., t.muted))
                .on_press(|s: &mut State, tx: &mut Tx| {
                    request_leave(s, Leave::Reload, tx);
                }),
        );
    }
    body.child(
        col()
            .w_full()
            .border(1., c(t.border))
            .radius(9.)
            .clip_rounded(9.)
            .child(caption.child(label(
                if editor.dirty() { "Unsaved" } else { "Rune" },
                12.,
                500.,
                if editor.dirty() { t.waiting } else { t.muted },
            )))
            .child(source),
    )
}
