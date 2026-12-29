//! Edit the same trusted file the watcher uses. A temporary preview changes
//! only the running window. Saving refuses stale files and symbolic links.
use super::*;
use anyhow::{Context as _, Result, bail, ensure};
use layout::Snapshot;
use rune_kit_core::{CodeEditor, Kit};
use rune_ui::Chord;
use std::io::Write;
use std::path::Path;
use std::sync::LazyLock;

mod personal;

static RESTORE: LazyLock<Chord> =
    LazyLock::new(|| Chord::parse("mod+shift+r").expect("preview shortcut"));
const SAVED: &str = "Rune UI saved";

#[derive(Default)]
pub(super) struct Draft {
    initialized: bool,
    original: Option<String>,
    text: TextEdit,
    error: Option<String>,
    preview: Option<String>,
    restoring: bool,
}

impl Draft {
    pub(super) fn leave(&mut self){
        self.preview=None;
        self.restoring=false;
    }

    fn is_dirty(&self) -> bool {
        self.initialized && self.text.text != self.original.as_deref().unwrap_or(layout::DEFAULT)
    }

    fn matches_preview(&self) -> bool {
        self.preview.as_ref() == Some(&self.text.text)
    }

    fn replace(&mut self, body: &str) {
        if self.text.text != body {
            self.text.undo_group(|edit| {
                edit.set_caret(0);
                edit.focus = edit.text.len();
                edit.insert(body);
                edit.set_caret(0);
            });
        }
    }

    fn set_source(&mut self, source: Option<String>) {
        let body = source.as_deref().unwrap_or(layout::DEFAULT);
        if self.is_dirty() {
            // Recover a draft after a manual reset with a single undo.
            self.replace(body);
        } else if !self.initialized || self.text.text != body {
            self.text = editor(body);
        }
        self.original = source;
        self.initialized = true;
        self.error = None;
    }
}

fn read(path: &Path) -> Result<Option<String>> {
    // Use the watcher's file type, UTF-8 and size checks for the editor too.
    ProjectFile::new(path.to_owned())
        .poll(true, |code,_| Ok(code.to_owned()))
        .unwrap_or_else(|| {
            Err(anyhow::anyhow!(
                "The file changed while being read. Try again."
            ))
        })
}

fn write(path: &Path, original: Option<&str>, code: &str) -> Result<()> {
    let directory = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    if !directory.exists() {
        std::fs::create_dir_all(directory)?;
    }
    let mut next = tempfile::NamedTempFile::new_in(directory)?;
    next.write_all(code.as_bytes())?;
    next.as_file().sync_all()?;
    if let Some(old) = original {
        // Serialize the final check and atomic rename between Saturn windows.
        let _lock = saturn_rune::package::FileLock::acquire(std::fs::File::open(directory)?)
            .context("Another window is saving. Please retry.")?;
        let metadata = std::fs::symlink_metadata(path)?;
        ensure!(
            metadata.is_file(),
            "Save the file from its original location"
        );
        next.as_file().set_permissions(metadata.permissions())?;
        if read(path)?.as_deref() != Some(old) {
            bail!("The file changed on disk. Reload it before saving.");
        }
        next.persist(path)?;
    } else {
        next.persist_noclobber(path)?;
    }
    Ok(())
}

pub(crate) fn editor(code: impl Into<String>) -> TextEdit {
    let mut text = TextEdit::new(code.into())
        .with_return_inserts_newline(true)
        .with_line_home_end(true);
    text.set_caret(0);
    text
}

pub(super) fn load(s: &mut State, force: bool) {
    let draft = &mut s.settings.script;
    if !force && (draft.is_dirty() || draft.preview.is_some()) {
        return;
    }
    let source = s.settings.path.as_deref().map_or_else(|| Ok(s.settings.profiles.minimal().then(||layout::MINIMAL.to_owned())), read);
    match source {
        Ok(code) => draft.set_source(code),
        Err(e) => draft.error = Some(e.to_string()),
    }
}

pub fn previewing(s: &State) -> bool {
    s.settings.script.preview.is_some()
}

pub fn changed(s: &mut State, result: Result<Snapshot>, tx: &mut Tx) {
    let Snapshot { scene, source } = match result {
        Ok(snapshot) => snapshot,
        Err(e) => {
            eprintln!("{e:#}");
            s.diagnostic = Some(format!("{e:#}"));
            return;
        }
    };
    let draft = &mut s.settings.script;
    let restoring = std::mem::take(&mut draft.restoring);
    // The watcher may still be catching up with a previous save. An unchanged
    // file can replace the preview only when the user explicitly requests it.
    if !restoring && draft.preview.is_some() && draft.original == source {
        s.diagnostic = None;
        return;
    }
    // Reset only the previewed text. Newer edits deserve their own save or
    // reset, including ones typed while the watcher was compiling the file.
    if (restoring && draft.matches_preview())
        || (draft.initialized && !draft.is_dirty())
        || source.as_ref() == Some(&draft.text.text)
    {
        draft.set_source(source);
    }
    draft.preview = None;
    s.install(scene);
    terminal::restore_focus(tx);
}

pub fn reload(s: &mut State, tx: &mut Tx) {
    s.settings.script.restoring = previewing(s);
    if s.watcher.as_mut().is_some_and(Watcher::reload) {
        return;
    }
    // Bundled profiles have no watcher. If the watcher failed to start, keep
    // the same recovery action available for the user's actual path.
    let result = match &s.settings.path {
        Some(path) => Snapshot::poll(&mut ProjectFile::new(path.clone()), true)
            .context("The file changed while being read. Try again.")
            .and_then(|r| r)
            .with_context(|| path.display().to_string()),
        None => Snapshot::profile(s.settings.profiles.active()),
    };
    changed(s, result, tx);
}

// Keep a way out of a preview with no controls or bindings, including when
// the focused terminal would otherwise send this chord to the shell.
pub fn preview_shortcut(s: &mut State, key: &KeyEvent, tx: &mut Tx) -> bool {
    if previewing(s) && RESTORE.matches_tx(key, tx) {
        s.dispatch("reload", tx);
        return true;
    }
    false
}

fn save(s: &mut State, persist: bool, tx: &mut Tx) {
    let draft = &mut s.settings.script;
    let mut modules=s.settings.path.as_deref().map(saturn_rune::Modules::new).unwrap_or_default();
    let scene = match Scene::compile_with(&draft.text.text,&mut modules) {
        Ok(scene) => scene,
        Err(e) => {
            draft.error = Some(format!("{e:#}"));
            return;
        }
    };
    if persist {
        let Some(path) = s.settings.path.as_ref() else {
            return;
        };
        if let Err(e) = write(path, draft.original.as_deref(), &draft.text.text) {
            draft.error = Some(format!("{} · {e:#}", path.display()));
            return;
        }
        draft.original = Some(draft.text.text.clone());
    }
    draft.preview = (!persist).then(|| draft.text.text.clone());
    draft.restoring = false;
    draft.error = None;
    if let Some(watcher) = &mut s.watcher {
        watcher.reload();
    }
    s.install(scene);
    s.page.clear();
    if persist {
        s.notice = Some(SAVED.into());
    } else if s.notice.as_deref() == Some(SAVED) {
        s.notice = None;
    }
    tx.instant();
}

pub fn preview_bar(s: &State, width: f32) -> El {
    let t = &s.theme;
    let draft = &s.settings.script;
    let editing = s.page == "settings" && s.settings.tab == "layout";
    let compact = width < 600.;
    let mut bar = row()
        .key("script-preview-bar")
        .w_full()
        .h(49.)
        .px(if compact { 10. } else { 18. })
        .gap(8.)
        .center_y()
        .linear_gradient(0., [(0., c(t.selected)), (0.7, c(t.panel))])
        .border_sides([1., 0., 0., 0.], c(t.ink).alpha(0.7))
        .child(icon("eye", 17., t.accent))
        .child(label(
            if compact { "Preview" } else { "Layout preview" },
            13.,
            600.,
            t.text,
        ));
    if width > 880. {
        bar = bar.child(label("Only visible in this window", 13., 400., t.muted));
    }
    bar = bar.child(spring());
    if !editing {
        bar = bar.child(
            button("script-edit-preview", "Edit layout", "settings:layout")
                .px(9.)
                .gap(6.)
                .radius(8.)
                .child(icon("pencil", 14., t.muted))
                .child(label(
                    if compact { "Edit" } else { "Edit layout" },
                    13.,
                    500.,
                    t.text,
                )),
        );
    }
    let restore = if s.settings.path.is_some() {
        "Restore file"
    } else {
        "Restore default"
    };
    let mut action = button("script-restore", restore, "reload")
        .h(32.)
        .px(10.)
        .gap(6.)
        .radius(8.)
        .fill(c(t.button))
        .border(1., c(t.border))
        .child(icon("undo", 15., t.accent))
        .child(label(restore, 13., 500., t.text));
    if width > 760. {
        action = action.child(mono(RESTORE.label(), 11., t.muted));
    }
    bar = bar.child(action);
    if !editing && s.settings.path.is_some() && draft.initialized && draft.matches_preview() {
        bar = bar.child(
            controls::pill(
                t,
                "script-save-preview",
                if compact { "Save" } else { "Save layout" },
                true,
            )
            .radius(8.)
            .on_press(|s: &mut State, tx: &mut Tx| {
                if !s.settings.script.matches_preview() {
                    return;
                }
                save(s, true, tx);
                if s.settings.script.error.is_some() {
                    settings::open(s, "layout", tx);
                }
            }),
        );
    }
    bar
}

pub(crate) fn source_kit(t: &Appearance) -> Kit {
    let mut kit = Kit::neutral(c(t.side).luminance() < 0.45);
    kit.c.text_base = c(t.text);
    kit.c.text_faint = c(t.muted);
    kit.c.layer_01 = c(t.side);
    kit.c.border_muted = c(t.divider);
    kit
}

pub(crate) fn source_editor(t: &Appearance, text: &TextEdit, h: f32) -> CodeEditor {
    CodeEditor::new(text)
        .plain()
        .language("rust")
        .height(h)
        .style(
            TextStyle::new(t.code_font, 400.)
                .mono()
                .lh(t.code_font * 1.6),
        )
        .selection_color(c(t.working).alpha(0.35))
        .reveal_caret_on_focus(true)
}

fn code(s: &State, h: f32) -> El {
    source_editor(&s.theme, &s.settings.script.text, h)
        .key("settings-source")
        .label("Rune UI script")
        .on_edit(|s: &mut State| &mut s.settings.script.text)
        .build(&source_kit(&s.theme))
        .on_key_preview(|s: &mut State, e: &KeyEvent, tx: &mut Tx| {
            if e.is_command('s') {
                save(s, s.settings.path.is_some(), tx);
                true
            } else {
                false
            }
        })
}

fn choose(s: &mut State, text: &str, tx: &mut Tx) {
    // Treat a preset as one undoable edit, including on an unsaved draft.
    let draft = &mut s.settings.script;
    draft.replace(text);
    draft.error = None;
    tx.focus_when_shown("settings-source", false);
}

fn presets(s: &State, compact: bool) -> El {
    use tiles::Rail;
    let t = &s.theme;
    let mut list = row().w_full().gap(if compact { 6. } else { 10. });
    for (id, name, short, rail, text) in [
        (
            "script-default",
            "Default layout",
            "Default",
            Rail::Left,
            layout::DEFAULT,
        ),
        (
            "script-right",
            "Sidebar on right",
            "Right",
            Rail::Right,
            include_str!("../../examples/right.rn"),
        ),
        (
            "script-focus",
            "Focus",
            "Focus",
            Rail::Hidden,
            include_str!("../../examples/focus.rn"),
        ),
    ] {
        let on = s.settings.script.text.text == text;
        let tile = if compact {
            controls::pill(t, id, short, on)
                .w(0.)
                .min_w(0.)
                .grow(1.)
                .radius(8.)
        } else {
            tiles::card(t, id, name, on)
                .child(tiles::preview(t, Some(t), rail))
                .child(tiles::caption(t, name, on))
        };
        list = list.child(tile.on_press(move |s: &mut State, tx: &mut Tx| choose(s, text, tx)));
    }
    list
}

fn toolbar(s: &State, compact: bool) -> El {
    let draft = &s.settings.script;
    let t = &s.theme;
    let mut bar = row()
        .w_full()
        .center_y()
        .gap(7.)
        .padding(10.)
        .fill(c(t.elevated))
        .border_sides([0., 0., 1., 0.], c(t.divider));
    if !compact {
        let name = s
            .settings
            .path
            .as_deref()
            .and_then(Path::file_name)
            .and_then(|file| file.to_str())
            .unwrap_or("ui.rn");
        bar = bar
            .child(icon("doc", 16., t.accent))
            .child(label(name, 13., 600., t.text).min_w(0.).shrink().truncate());
        if draft.is_dirty() {
            bar = bar.child(
                el().key("script-dirty")
                    .label("Unsaved changes")
                    .size(7., 7.)
                    .radius(4.)
                    .fill(c(t.waiting)),
            );
        }
    }
    bar = bar
        .child(spring())
        .child(
            controls::pill(
                t,
                "script-disk",
                match (s.settings.path.is_some(), compact) {
                    (true, false) => "Reload file",
                    (true, true) => "Reload",
                    (false, _) => "Reset draft",
                },
                false,
            )
            .radius(8.)
            .fill(c(t.elevated))
            .border(0., c(t.elevated))
            .on_press(|s: &mut State, tx: &mut Tx| {
                load(s, true);
                if s.settings.script.error.is_none() {
                    reload(s, tx);
                    tx.focus_when_shown("settings-source", false);
                }
            }),
        )
        .child(
            controls::pill(t, "script-preview", "Preview", s.settings.path.is_none())
                .radius(8.)
                .on_press(|s: &mut State, tx: &mut Tx| save(s, false, tx)),
        );
    if s.settings.path.is_some() && draft.initialized {
        bar = bar.child(
            controls::pill(
                t,
                "script-save",
                if compact { "Save" } else { "Save layout" },
                true,
            )
            .radius(8.)
            .on_press(|s: &mut State, tx: &mut Tx| save(s, true, tx)),
        );
    }
    bar
}

pub(super) fn render(s: &State, h: f32, width: f32) -> El {
    let t = &s.theme;
    let draft = &s.settings.script;
    let path = s
        .settings
        .path
        .as_ref()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "Bundled layout · preview only".into());
    let compact = width < 535.;
    let minimal = compact || h < 645.;
    let text = &draft.text;
    let left = &text.text[..text.focus];
    let row_number = left.bytes().filter(|b| *b == b'\n').count() + 1;
    let column = left.rsplit('\n').next().unwrap_or("").chars().count() + 1;
    let mut foot = row()
        .w_full()
        .center_y()
        .gap(8.)
        .px(12.)
        .py(9.)
        .fill(c(t.elevated))
        .border_sides([1., 0., 0., 0.], c(t.divider))
        .child(icon("folder", 14., t.dim))
        .child(mono(path, 11.5, t.muted).min_w(0.).grow(1.).wrap_anywhere());
    if !compact {
        foot = foot.child(mono(
            format!("Ln {row_number}, Col {column}"),
            11.5,
            t.muted,
        ));
    }
    let mut editor = col()
        .w_full()
        .clip_rounded(11.)
        .radius(11.)
        .border(1., c(t.border))
        .child(toolbar(s, compact));
    if let Some(err) = draft.error.as_ref().or(s.diagnostic.as_ref()) {
        editor = editor.child(
            mono(err, 12., t.error)
                .w_full()
                .padding(11.)
                .fill(c(t.error).alpha(0.1))
                .wrap_anywhere(),
        );
    }
    let mut available = h - if minimal { 275. } else { 364. };
    let mut body = col().w_full().gap(14.);
    if let Some(switcher)=profiles::switcher(s,compact){
        body=body.child(switcher);
        available-=if compact {90.} else {60.};
    }
    if let Some(personal) = &s.settings.personal {
        body = body.child(personal::panel(s, personal, compact));
        available -= if minimal { 110. } else { 75. };
    } else if !minimal {
        body = body.child(label("Choose a starting point or edit the script. Preview changes in this window before saving.",13.,400.,t.muted).wrap());
    }
    body.child(presets(s, minimal)).child(
        editor
            .child(code(s, available.clamp(195., 1000.)))
            .child(foot),
    )
}

pub(super) fn commands(s: &State, mut body: El) -> El {
    let t = &s.theme;
    let status = &s.commands.status;
    if !status.enabled && status.error.is_none() {
        return body;
    }
    let header = row()
        .w_full()
        .center_y()
        .gap(9.)
        .pt(8.)
        .child(icon("bolt", 16., t.accent))
        .child(label("Rune commands", 16., 600., t.text))
        .child(spring());
    body = body
        .child(
            header.child(
                controls::pill(t, "script-reload", "Reload", false)
                    .on_press(|s: &mut State| commands::refresh(s, true)),
            ),
        )
        .child(label(
            format!(
                "init.rn · revision {} · {} dropped events",
                status.revision, status.dropped_events
            ),
            12.,
            400.,
            t.dim,
        ));
    if let Some(error) = &status.error {
        body = body.child(mono(error, 12., t.error).wrap());
    }
    for cmd in &status.commands {
        let mut line = button(format!("cmd-{}", cmd.id), &cmd.label, &cmd.id)
            .w_full()
            .h(42.)
            .radius(8.)
            .px(10.)
            .gap(10.)
            .fill(c(t.panel))
            .child(icon("bolt", 16., t.accent))
            .child(
                label(&cmd.label, 13., 500., t.text)
                    .min_w(0.)
                    .grow(1.)
                    .truncate(),
            )
            .child(mono(&cmd.id, 12., t.muted));
        if !commands::available(s) {
            line = line.opacity(0.6).inert();
        }
        body = body.child(line);
    }
    for message in status.messages.iter().rev().take(6) {
        body = body.child(label(message, 13., 400., t.muted).wrap());
    }
    body
}

#[cfg(test)]
mod tests;
