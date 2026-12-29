//! Per-session buffers, file navigation and editor RPCs. The view and its
//! Rune-rs layout can be replaced while the TextEdit models stay alive.
mod actions;
pub(crate) use actions::{catalog, code_focused, command_label, enabled, package_action};
mod database;
mod document;
mod files;
mod language;
mod motion;
mod picker;
mod record;
mod recovery;
mod samples;
mod script;
mod syntax;
mod view;
mod vim;

use crate::{
    Appearance, State,
    style::{c, icon, label, mono, spring},
};
use files::Files;
use picker::{Pick, Picker};
use rune_ui::Waker;
use rune_ui::{
    Cx, El, Key, KeyEvent, ScrollSpec, TextEdit, TextStyle, Tx, col, el, row, text_input,
};
use samples::Samples;
use saturn_base::protocol::SessionView;
use serde_json::{Value, json};
use std::collections::HashMap;
pub use view::render;
use view::{field, tool};
use vim::{Leader, Vim};

const CODE: &str = "editor-code";
const SECONDARY: &str = "editor-linked";
const PATH: &str = "editor-path";
const FILES: &str = "editor-files";
const COMMENT: &str = "editor-comment";
const FIND: &str = "editor-query";
const HOST: &str = "editor";
const CHECKING_DISK: &str = "Checking the latest disk version. Try saving again shortly.";

type SessionKey = (String, String);

#[derive(Default)]
pub struct Editor {
    owner: Option<SessionKey>,
    pane: Pane,
    parked: HashMap<SessionKey, Pane>,
    scripts: Option<script::Host>,
    pending_packages: Option<Vec<saturn_rune::editor::Approved>>,
    syntax: Option<syntax::Host>,
    script_path: Option<std::path::PathBuf>,
    wake: Option<Waker>,
}

fn default_packages() -> anyhow::Result<Vec<saturn_rune::editor::Approved>> {
    let mut editors = Vec::new();
    for snapshot in saturn_distribution::desktop()? {
        let release = snapshot.release()?;
        if release.manifest.entry.editor.is_some() {
            let grants = release.manifest.grants.clone();
            editors.push((release, grants));
        }
    }
    Ok(editors)
}

impl Editor {
    /// Called only by the window's locally authorized profile manager.
    /// The complete set replaces the previous grants in one generation.
    pub fn set_packages(
        &mut self,
        packages: Vec<saturn_rune::editor::Approved>,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            packages.len() <= saturn_rune::package::MAX_PACKAGES,
            "Too many editor providers"
        );
        if let Some(host) = self.scripts.as_mut() {
            host.set_packages(packages);
        } else {
            self.pending_packages = Some(packages);
        }
        Ok(())
    }

    fn query_available(&self) -> bool {
        self.scripts
            .as_ref()
            .is_some_and(|host| host.providers.contains_key("sql.run"))
    }

    pub fn new(live: bool, bundled: bool) -> Self {
        let config = saturn_base::paths::paths().config;
        let enabled = live
            && !bundled
            && saturn_base::config::load_config(&config).is_ok_and(|c| c.rune_enabled);
        let mut editor = Self {
            script_path: enabled.then(|| config.join("rune/editor.rn")),
            ..Self::default()
        };
        if (!live || bundled)
            && let Err(e) = default_packages().and_then(|items| editor.set_packages(items))
        {
            editor.pane.error = Some(format!("Editor defaults · {e:#}"));
        }
        editor
    }
    pub fn setup(&mut self, wake: Waker) {
        self.wake = Some(wake.clone());
        match syntax::Host::new(wake.clone()) {
            Ok(host) => self.syntax = Some(host),
            Err(error) => self.pane.error = Some(format!("Syntax analysis · {error:#}")),
        }
        let packages = self.pending_packages.take().unwrap_or_default();
        match script::Host::new(self.script_path.clone(), wake, packages) {
            Ok(host) => self.scripts = Some(host),
            Err(error) => self.pane.error = Some(format!("Editor scripts · {error:#}")),
        }
    }
}

pub fn tick(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    let mut dirty = picker::tick(s, now, tx);
    dirty |= script::tick(s, now, tx);
    dirty |= database::poll(s, tx);
    dirty |= recovery::poll(s, now, tx);
    dirty |= syntax::poll(s, now, tx);
    dirty |= language::poll(s, now, tx);
    language::check_files(s, now, tx);
    dirty
}

#[derive(Default)]
struct Pane {
    sample: Option<Samples>,
    registers: record::Shared,
    conventional: bool,
    database: database::Browser,
    language: language::Tools,
    chat: bool,
    path: TextEdit,
    files: Files,
    tabs: Vec<Buffer>,
    selected: usize,
    recent: Vec<String>,
    busy: bool,
    checking: bool,
    refresh_tree: bool,
    error: Option<String>,
    discard: Option<usize>,
    comment: Option<(String, TextEdit)>,
    notes: Vec<String>,
    picker: Option<Picker>,
    leader: Option<Leader>,
    height: f32,
    width: f32,
}

struct Buffer {
    path: String,
    text: TextEdit,
    vim: Vim,
    doc: document::Document,
    journal: Option<recovery::Journal>,
    syntax: Option<syntax::Index>,
    diagnostics: Option<(u64, Vec<syntax::Issue>)>,
    original: String,
    revision: String,
    disk: language::DiskState,
    crlf: bool,
}

fn native_text(contents: String) -> TextEdit {
    let mut text = TextEdit::new(contents)
        .with_return_inserts_newline(true)
        .with_line_home_end(true);
    text.set_caret(0);
    text
}

impl Buffer {
    fn new(path: String, text: &str, revision: String) -> Self {
        let crlf = text.contains("\r\n") && !text.replace("\r\n", "").contains('\n');
        let original = if crlf {
            text.replace("\r\n", "\n")
        } else {
            text.to_owned()
        };
        let text = native_text(original.clone());
        Self {
            doc: document::Document::new(&text),
            journal: None,
            syntax: None,
            diagnostics: None,
            path,
            text,
            original,
            revision,
            disk: language::DiskState::default(),
            crlf,
            vim: Vim::default(),
        }
    }

    fn dirty(&self) -> bool {
        self.original != self.text.text
    }
    fn composing(&self) -> bool {
        self.text.preedit().is_some()
            || self
                .doc
                .other
                .as_ref()
                .is_some_and(|other| other.text.preedit().is_some())
    }

    fn fits_disk(&self) -> bool {
        let text = &self.text.text;
        let limit = saturn_rune::editor::MAX_DOCUMENT;
        text.len() <= limit
            && !text.contains('\0')
            && (!self.crlf || text.bytes().filter(|c| *c == b'\n').count() <= limit - text.len())
    }

    fn serialized(&self) -> String {
        if self.crlf {
            self.text.text.replace('\n', "\r\n")
        } else {
            self.text.text.clone()
        }
    }

    fn go_to(&mut self, line: usize) {
        self.go_to_column(line, 1);
    }

    fn go_to_column(&mut self, line: usize, column: usize) {
        let range = self.text.line_range(line.saturating_sub(1));
        let content = self.text.text[range.clone()].trim_end_matches(['\r','\n']);
        let offset = content.char_indices().nth(column.saturating_sub(1))
            .map_or(content.len(), |(offset, _)| offset);
        self.text.set_caret(range.start + offset);
    }

    fn location(&self) -> String {
        let cursor = self.text.focus;
        let row = self.text.line_of_byte(cursor);
        let col = self.text.text[self.text.line_range(row).start..cursor]
            .chars()
            .count();
        format!("{}:{}", row + 1, col + 1)
    }

    fn snippet(&self) -> Option<String> {
        let text = &self.text;
        let (start, end) = text.range();
        let first = text.line_of_byte(start);
        let last = text.line_of_byte(end.saturating_sub(1).max(start));
        let body = if start == end {
            &text.text[text.line_range(first)]
        } else {
            text.selected()
        };
        if body.len() > 50_000 {
            return None;
        }
        let lines = if first == last {
            (first + 1).to_string()
        } else {
            format!("{}-{}", first + 1, last + 1)
        };
        let changed = if self.dirty() { " (unsaved)" } else { "" };
        Some(format!(
            "{}:{lines}{changed}\n\n```\n{body}\n```\n\n",
            self.path
        ))
    }
}

impl Pane {
    fn toggle_keys(&mut self) {
        self.conventional = !self.conventional;
        for b in &mut self.tabs {
            b.vim.profile(self.conventional);
            if let Some(other) = &mut b.doc.other {
                other.vim.profile(self.conventional);
            }
        }
    }
    fn current(&self) -> Option<&Buffer> {
        self.tabs.get(self.selected)
    }
    fn current_mut(&mut self) -> Option<&mut Buffer> {
        self.tabs.get_mut(self.selected)
    }
    fn focus(&self, tx: &mut Tx) {
        if let Some(tab) = self.current() {
            tx.focus_in(
                if tab.doc.secondary { SECONDARY } else { CODE },
                "input",
                false,
            );
        } else if self.files.visible {
            tx.focus(FILES, false);
        } else {
            tx.focus(HOST, false);
        }
    }

    fn select(&mut self, index: usize, line: Option<usize>, focus: bool, tx: &mut Tx) {
        if self.selected != index {
            self.leader = None;
            if let Some(old) = self.current_mut() {
                old.vim.clear_chord();
            }
        }
        let Some(buffer) = self.tabs.get_mut(index) else {
            return;
        };
        if let Some(line) = line {
            buffer.go_to(line);
        }
        self.language.jump_to_reference(buffer);
        let path = buffer.path.clone();
        buffer.disk.recheck_on_focus();
        self.selected = index;
        self.recent.retain(|name| name != &path);
        self.recent.insert(0, path.clone());
        self.recent.truncate(60);
        self.path.replace_text(path.clone());
        self.files.cursor = path;
        if focus {
            self.focus(tx);
        }
    }

    fn close(&mut self, index: usize, discard: bool, focus: bool, tx: &mut Tx) {
        if self.busy || index >= self.tabs.len() {
            return;
        }
        if !discard && self.tabs[index].composing() {
            self.error = Some("Finish text composition before closing the file.".into());
            return;
        }
        if self.tabs[index].dirty() && !discard {
            self.discard = Some(index);
            if focus {
                tx.focus("editor-cancel-close", false);
            }
            return;
        }
        if let Err(e) = self.tabs[index].flush_draft(true) {
            self.error = Some(format!("Unable to close draft · {e:#}"));
            return;
        }
        self.discard = None;
        self.tabs.remove(index);
        if self.tabs.is_empty() {
            self.selected = 0;
            self.path.replace_text("");
            if focus {
                self.focus(tx);
            }
        } else if index == self.selected {
            self.select(self.tabs.len() - 1, None, focus, tx);
        } else if index < self.selected {
            self.selected -= 1;
        }
    }
}

pub fn open_finder(s: &mut State, grep: bool, tx: &mut Tx) {
    if s.active.is_none() {
        s.notice = Some("Open a thread to search files.".into());
        return;
    }
    open(s, tx);
    picker::show(s, if grep { Pick::Grep } else { Pick::Files }, "", tx);
}

pub fn picker_open(s: &State) -> bool {
    s.editor.pane.picker.is_some()
}

pub fn picker_modal(s: &State, cx: &Cx<State>) -> Option<El> {
    let query = s.editor.pane.picker.as_ref()?;
    let (w, _) = cx.window_size();
    Some(picker::dialog(query, w, &s.theme))
}

/// Switch the active model. In-flight RPCs keep their originating key, so a
/// late save can only acknowledge the snapshot in the checkout that sent it.
pub fn open(s: &mut State, tx: &mut Tx) {
    let owner = s
        .active
        .as_ref()
        .map(|id| (s.machine(id).to_owned(), id.clone()));
    let chat = s
        .active()
        .is_some_and(|session| session.view == SessionView::Chat);
    let editor = &mut s.editor;
    if owner == editor.owner {
        editor.pane.chat = chat;
        return;
    }
    if let Some(old) = editor.owner.take() {
        let mut pane = std::mem::take(&mut editor.pane);
        pane.leader = None;
        pane.picker = None;
        if let Some(tab) = pane.current_mut() {
            tab.vim.clear_chord();
        }
        editor.parked.insert(old, pane);
    }
    let Some(owner) = owner else {
        return;
    };
    editor.owner = Some(owner.clone());
    if let Some(pane) = editor.parked.remove(&owner) {
        editor.pane = pane;
        editor.pane.chat = chat;
        return;
    }
    editor.pane.chat = chat;
    if s.sample {
        editor.pane.sample = Some(Samples::new());
        open_file(s, ".gitignore".into(), None, false, tx);
    } else {
        editor.pane.files.visible = true;
        files::refresh(s, tx);
    }
}

fn request(
    s: &mut State,
    method: &'static str,
    mut params: Value,
    tx: &mut Tx,
    done: impl FnOnce(&mut Pane, Result<Value, String>, bool, &mut Tx) + 'static,
) {
    let Some(owner) = s.editor.owner.clone() else {
        return;
    };
    if let Some(sample) = &mut s.editor.pane.sample {
        let result = sample.call(method, &params);
        done(&mut s.editor.pane, result, true, tx);
        return;
    }
    params["sessionId"] = json!(owner.1);
    let machine = owner.0.clone();
    s.request(&machine, method, params, move |s, result, tx| {
        let live = s.editor.owner.as_ref() == Some(&owner);
        let pane = if live {
            Some(&mut s.editor.pane)
        } else {
            s.editor.parked.get_mut(&owner)
        };
        if let Some(pane) = pane {
            done(pane, result, live, tx);
        }
    });
}

/// Invalidate known buffers after a chat restore or a checkout operation.
/// A parked checkout is checked when the user returns to that exact session.
pub fn refresh(s: &mut State, machine: &str, session: &str, paths: &[String], tx: &mut Tx) {
    let owner = (machine.to_owned(), session.to_owned());
    let editor = &mut s.editor;
    let pane = if editor.owner.as_ref() == Some(&owner) {
        &mut editor.pane
    } else if let Some(pane) = editor.parked.get_mut(&owner) {
        pane
    } else {
        return;
    };
    pane.refresh_tree = true;
    for b in &mut pane.tabs {
        let local = std::path::Path::new(&b.path);
        if paths.is_empty()
            || paths.iter().any(|name| {
                let path = std::path::Path::new(name);
                path == local || (path.is_absolute() && path.ends_with(local))
            })
        {
            b.disk.queued = true;
        }
    }
    tx.request_poll();
}

fn open_path(s: &mut State, tx: &mut Tx) {
    let path = s.editor.pane.path.text.clone();
    open_file(s, path, None, true, tx);
}

/// Open a location from a test result through the active checkout's editor RPC.
pub fn current_path(s: &State) -> Option<&str> {
    s.editor.pane.current().map(|b| b.path.as_str())
}

pub fn open_at(s: &mut State, path: String, line: usize, tx: &mut Tx) {
    open_location(s, path, line, 1, tx);
}

/// Markdown destinations use 1-based Unicode columns, including on a delayed read.
pub(crate) fn open_location(s: &mut State, path: String, line: usize, column: usize, tx: &mut Tx) {
    s.dispatch("open_editor", tx);
    open_file_at(s, path, Some(line), column, true, tx);
}

fn journal_owner(s: &State) -> Option<(SessionKey, String)> {
    if s.sample {
        return None;
    }
    Some((s.editor.owner.clone()?, s.active()?.cwd.clone()))
}

fn revision(value: &Value) -> Option<&str> {
    value["revision"].as_str().filter(|revision| {
        !revision.is_empty() && revision.len() <= 256 && !revision.contains(char::is_control)
    })
}

fn file_text(value: &Value) -> anyhow::Result<(&str, &str)> {
    let Some(text) = value["text"].as_str() else {
        anyhow::bail!("Missing file contents");
    };
    anyhow::ensure!(
        text.len() <= saturn_rune::editor::MAX_DOCUMENT && !text.contains('\0'),
        "Only UTF-8 text files up to 2 MiB can be edited"
    );
    let Some(revision) = revision(value) else {
        anyhow::bail!("Invalid file revision");
    };
    Ok((text, revision))
}

impl Pane {
    fn add_buffer(
        &mut self,
        path: String,
        value: &Value,
        journal: Option<&(SessionKey, String)>,
    ) -> Option<usize> {
        if let Some(index) = self.tabs.iter().position(|tab| tab.path == path) {
            return Some(index);
        }
        let (text, revision) = match file_text(value) {
            Ok(data) => data,
            Err(error) => {
                self.error = Some(error.to_string());
                return None;
            }
        };
        let mut b = Buffer::new(path, text, revision.to_owned());
        b.disk.metadata(value);
        b.vim.recorder.shared = self.registers.clone();
        b.vim.profile(self.conventional);
        if let Some((owner, cwd)) = journal {
            let root = saturn_base::paths::paths().state.join("rune/editor-drafts");
            match recovery::Journal::acquire(&root, owner, cwd, &b) {
                Ok(j) => b.journal = Some(j),
                Err(e) => self.error = Some(format!("Cannot restore draft · {e:#}")),
            }
        }
        self.tabs.push(b);
        Some(self.tabs.len() - 1)
    }
}

fn open_file(s: &mut State, path: String, line: Option<usize>, focus: bool, tx: &mut Tx) {
    open_file_at(s, path, line, 1, focus, tx);
}

fn open_file_at(s: &mut State, path: String, line: Option<usize>, column: usize, focus: bool, tx: &mut Tx) {
    let reveal = move |pane: &mut Pane, index: usize, focus: bool, tx: &mut Tx| {
        pane.select(index, line, focus, tx);
        if column > 1 && let Some(n) = line {
            pane.tabs[index].go_to_column(n, column);
        }
    };
    let pane = &mut s.editor.pane;
    if pane.busy || path.is_empty() {
        return;
    }
    pane.error = None;
    if let Some(index) = pane.tabs.iter().position(|tab| tab.path == path) {
        reveal(pane, index, focus, tx);
        files::reveal(s, &path, tx);
        return;
    }
    pane.busy = true;
    let journal = journal_owner(s);
    files::reveal(s, &path, tx);
    request(
        s,
        "editor.read",
        json!({"path":path}),
        tx,
        move |pane, result, live, tx| {
            pane.busy = false;
            match result {
                Err(error) => pane.error = Some(error),
                Ok(value) => {
                    let Some(index) = pane.add_buffer(path, &value, journal.as_ref()) else {
                        return;
                    };
                    let pending = pane.tabs[index].recovery_pending();
                    reveal(pane, index, focus && live, tx);
                    if pending && live {
                        tx.focus("editor-recovery-restore", false);
                    }
                }
            }
        },
    );
}

fn save(s: &mut State, close: bool, tx: &mut Tx) {
    let pane = &mut s.editor.pane;
    let Some(tab) = pane.current() else {
        return;
    };
    if pane.busy || tab.recovery_pending() {
        return;
    }
    let index = pane.selected;
    if tab.composing() {
        pane.error = Some("Finish text composition before saving.".into());
        return;
    }
    if !tab.dirty() {
        if close {
            pane.close(index, false, true, tx);
        }
        return;
    }
    if !tab.fits_disk() {
        pane.error = Some("Saving requires UTF-8 text up to 2 MiB including line endings.".into());
        return;
    }
    if let Some(reason) = tab.disk.warning() {
        pane.error = Some(reason.into());
        return;
    }
    if tab.disk.queued {
        pane.error = Some(CHECKING_DISK.into());
        return;
    }
    let snapshot = tab.text.text.clone();
    let params = json!({"path":tab.path,"text":tab.serialized(),"revision":tab.revision});
    pane.busy = true;
    pane.error = None;
    request(
        s,
        "editor.save",
        params,
        tx,
        move |pane, result, live, tx| {
            pane.busy = false;
            match result {
                Err(error) => {
                    pane.tabs[index].disk.queued = true;
                    pane.error = Some(error);
                    tx.request_poll();
                }
                Ok(value) => {
                    let Some(revision) = revision(&value) else {
                        pane.error = Some("Invalid response while saving the file".into());
                        return;
                    };
                    let tab = &mut pane.tabs[index];
                    tab.revision = revision.to_owned();
                    tab.disk.accepted();
                    tab.original = snapshot;
                    tab.sync();
                    if !tab.dirty() {
                        tab.doc.events.saved(tab.doc.version);
                    }
                    if let Some(server) = &mut pane.language.server
                        && let Err(e) = server.saved(tab)
                    {
                        pane.error = Some(format!("File saved · language server · {e:#}"));
                    }
                    if let Err(e) = tab.flush_draft(false) {
                        pane.error = Some(format!("File saved, but draft recovery failed · {e:#}"));
                    }
                    if close {
                        pane.close(index, false, live, tx);
                    }
                }
            }
        },
    );
}

fn annotate(s: &mut State, action: Leader, tx: &mut Tx) {
    let pane = &mut s.editor.pane;
    if !pane.chat {
        return;
    }
    let Some(buffer) = pane.current() else {
        return;
    };
    let Some(snippet) = buffer.snippet() else {
        pane.error = Some("Select a smaller range".into());
        return;
    };
    match action {
        Leader::Side => s.dispatch(&format!("side_chat:{snippet}"), tx),
        Leader::Add => crate::chat::insert(s, &snippet, tx),
        Leader::Comment => {
            pane.comment = Some((snippet, TextEdit::default()));
            tx.focus(COMMENT, false);
        }
        _ => {}
    }
}

fn finish_comment(s: &mut State, add: bool, tx: &mut Tx) {
    let pane = &mut s.editor.pane;
    if let Some((snippet, input)) = pane.comment.take()
        && add
    {
        if input.text.trim().is_empty() {
            pane.comment = Some((snippet, input));
            return;
        }
        pane.notes.push(snippet + input.text.trim());
    }
    pane.focus(tx);
}

fn send_notes(s: &mut State, tx: &mut Tx) {
    let pane = &mut s.editor.pane;
    if !pane.notes.is_empty() && pane.chat {
        let text = pane.notes.join("\n\n");
        pane.notes.clear();
        crate::chat::insert(s, &text, tx);
    }
}

/// Common entry point for the workspace registry, editor toolbar and keys.
pub fn action(s: &mut State, action: &str, tx: &mut Tx) -> bool {
    if let Some(id) = saturn_rune::editor::action_id(action) {
        actions::invoke(s, id, tx);
        return true;
    }
    if !matches!(
        action,
        "editor.split"
            | "editor.runQuery"
            | "editor.mode"
            | "editor.connection"
            | "editor.complete"
            | "editor.references"
            | "editor.rename"
            | "editor.codeAction"
            | "editor.diagnostics"
            | "editor.symbols"
            | "editor.commands"
            | "editor.languageServer"
            | "editor.reload"
    ) {
        return false;
    }
    if s.editor
        .pane
        .current()
        .is_some_and(Buffer::recovery_pending)
    {
        return true;
    }
    if s.editor.pane.current().is_none() {
        s.notice = Some("Open a file in the editor first.".into());
        return true;
    }
    match action {
        "editor.split" => {
            s.editor.pane.current_mut().unwrap().toggle_split();
            s.editor.pane.focus(tx);
        }
        "editor.runQuery" | "editor.connection" if !s.editor.query_available() => {
            s.notice = Some("Enable an editor provider for sql.run in Plugins.".into());
        }
        "editor.runQuery" => script::submit(s, script::Intent::command("sql.run")),
        "editor.mode" => {
            s.editor.pane.toggle_keys();
            s.editor.pane.focus(tx);
        }
        "editor.connection" => database::show(s, tx),
        _ => language::action_handler(s, action, tx),
    }
    tx.request_poll();
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switching_checkout_keeps_dirty_text_and_revision_local() {
        let mut s = State::from_options(crate::Options {
            bundled: true,
            ..Default::default()
        });
        let mut tx = Tx::default();
        s.drain(&mut tx);
        let first = s.active.clone().unwrap();
        let other = s
            .sessions
            .iter()
            .find(|row| row.id != first)
            .unwrap()
            .id
            .clone();
        let original = s.editor.pane.current().unwrap().text.text.clone();
        s.editor
            .pane
            .current_mut()
            .unwrap()
            .text
            .insert("private\n");
        s.editor.pane.close(0, false, false, &mut tx);
        assert_eq!(s.editor.pane.discard, Some(0));
        s.editor.pane.discard = None;
        s.open(&other, &mut tx);
        assert_eq!(s.editor.pane.current().unwrap().text.text, original);
        s.open(&first, &mut tx);
        assert!(s.editor.pane.current().unwrap().dirty());
        save(&mut s, true, &mut tx);
        assert!(s.editor.pane.current().is_none());
        open_file(&mut s, ".gitignore".into(), Some(2), false, &mut tx);
        let tab = s.editor.pane.current().unwrap();
        assert!(tab.text.text.starts_with("private\n"));
        assert_eq!(tab.location(), "2:1");
        assert!(!tab.dirty());
    }

    #[test]
    fn conditional_reads_and_saves_reject_binary_or_oversized_content_before_copying() {
        let limit = saturn_rune::editor::MAX_DOCUMENT;
        let mut p = Pane::default();
        for bad in [
            json!({"revision":"invalid","text":"binary\0text"}),
            json!({"revision":"huge","text":"a".repeat(limit+1)}),
            json!({"revision":"".to_owned(),"text":"hello"}),
            json!({"revision":"a".repeat(257),"text":"hello"}),
        ] {
            assert!(p.add_buffer("x".into(), &bad, None).is_none());
        }
        assert!(p.tabs.is_empty());
        let mut b = Buffer::new("x".into(), "\r\n", "1".into());
        b.text.insert(&"a".repeat(limit - 2));
        assert!(b.fits_disk());
        b.text.insert("x");
        assert!(!b.fits_disk());
    }

    #[test]
    fn composition_prevents_saving_and_closing_a_draft_from_either_view() {
        use rune_ui::Ime;
        let mut s = State::from_options(crate::Options {
            bundled: true,
            ..Default::default()
        });
        let mut tx = Tx::default();
        s.drain(&mut tx);
        let b = s.editor.pane.current_mut().unwrap();
        b.text.insert("draft");
        b.sync();
        b.toggle_split();
        b.text.ime(&Ime::Preedit("か".into(), None, vec![]));
        b.activate(true);
        assert!(b.composing());
        save(&mut s, true, &mut tx);
        let p = &mut s.editor.pane;
        assert!(p.error.take().unwrap().contains("composition"));
        assert!(p.current().unwrap().dirty());
        p.close(0, false, false, &mut tx);
        assert!(p.error.take().unwrap().contains("composition"));
        assert!(p.discard.is_none() && p.current().is_some());
    }

    #[test]
    fn lines_keep_original_newlines_and_selection_uses_inclusive_end_line() {
        let mut tab = Buffer::new("x".into(), "foo\r\nbar\r\n", String::new());
        assert_eq!(tab.serialized(), "foo\r\nbar\r\n");
        tab.text.set_selection(0, 4);
        assert!(tab.snippet().unwrap().starts_with("x:1\n"));
        tab.text.set_selection(0, 7);
        assert!(tab.snippet().unwrap().starts_with("x:1-2\n"));
        tab.text.insert("new");
        assert_eq!(tab.serialized(), "new\r\n");
        assert!(tab.snippet().unwrap().contains("(unsaved)"));
    }
}
