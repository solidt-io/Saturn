//! One versioned Markdown library per private project, All projects or Hub.
//! The source is captured at request time, including on asynchronous saves.
use super::*;
use rune_ui::{Key, KeyEvent};
use serde::{Deserialize, Serialize};
use spaces::Scope;
use std::collections::BTreeSet;

#[cfg(not(target_arch = "wasm32"))]
#[path = "docs/files.rs"]
mod files;
#[cfg(target_arch = "wasm32")]
#[path = "../../../../clients/spaces/src/documents.rs"]
mod files;
#[cfg(target_arch = "wasm32")]
pub(super) use files::{reset as clear_picker, watch_import};
#[path = "docs/sample.rs"]
mod sample;
#[path = "docs/ui.rs"]
mod ui;
#[path = "docs/keyboard.rs"]
mod keyboard;
pub(super) fn command(s: &mut State, action: &str, tx: &mut Tx) -> bool {
    keyboard::command(s, action, tx)
}
pub(super) use sample::Memory;
pub(super) use ui::render;

const MAX_BODY: usize = 256 * 1024;
const MAX_TITLE: usize = 512;

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub(super) struct Page {
    id: u64,
    version: u64,
    parent: Option<u64>,
    task: Option<String>,
    title: String,
    body: String,
}

impl Page {
    fn validate(&self) -> Result<()> {
        ensure!(
            !self.title.trim().is_empty() && self.title.len() <= MAX_TITLE,
            "Enter a title up to 512 bytes."
        );
        ensure!(
            self.body.len() <= MAX_BODY && !self.body.contains('\0'),
            "Enter Markdown text up to 256 KiB."
        );
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct Revision {
    version: u64,
    updated: i64,
    author: Option<String>,
    title: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct Entry {
    id: u64,
    parent: Option<u64>,
    task: Option<String>,
    #[serde(flatten)]
    revision: Revision,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Response {
    pages: Vec<Entry>,
    page: Option<Page>,
    history: Vec<Revision>,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "lowercase")]
enum Request {
    List { query: Option<String> },
    Read { id: u64, version: Option<u64> },
    Save { page: Page },
    Remove { id: u64, version: u64 },
}

#[derive(Default)]
pub(super) struct Docs(HashMap<Scope, Library>);

impl Docs {
    pub fn clear_team(&mut self) {
        self.0.retain(|source, _| !source.shared());
    }
}

#[derive(Clone)]
enum Target {
    Read(u64, Option<u64>),
    Create(Page),
    Close,
    Back(Option<String>),
    Import,
    Filter(Option<String>),
}

enum Dialog {
    Discard(Target),
    Delete,
    Parent,
    Task,
    Link,
    Import,
    Export,
    Template,
    Proposal(String, Page),
}

#[derive(Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Read,
    Write,
    Split,
    Preview,
}

#[derive(Default)]
struct Library {
    index: Vec<Entry>,
    page: Option<Page>,
    history: Vec<Revision>,
    title: TextEdit,
    body: TextEdit,
    task: Option<String>,
    parent: Option<u64>,
    mode: Mode,
    dialog: Option<Dialog>,
    sidebar: bool,
    revisions: bool,
    restored: bool,
    conflict: bool,
    search: TextEdit,
    search_after: Option<f64>,
    first_g: Option<f64>,
    focus_results: bool,
    results: Option<Vec<Entry>>,
    filter: Option<String>,
    folded: BTreeSet<u64>,
    path: TextEdit,
    error: Option<String>,
    pending: Option<u64>,
    pending_write: bool,
}

fn library(s: &State) -> Option<&Library> {
    s.pages.docs.0.get(&Scope::current(s))
}

fn current(s: &mut State) -> &mut Library {
    let source = Scope::current(s);
    s.pages.docs.0.entry(source).or_default()
}

impl Library {
    fn reset_search(&mut self) {
        self.search.clear();
        self.focus_results = false;
        self.search_after = None;
        self.results = None;
    }
    fn select(&mut self, page: Option<Page>, history: Vec<Revision>) {
        self.title = TextEdit::new(page.as_ref().map_or("", |p| &p.title));
        self.body =
            TextEdit::new(page.as_ref().map_or("", |p| &p.body)).with_return_inserts_newline(true);
        self.parent = page.as_ref().and_then(|p| p.parent);
        self.task = page.as_ref().and_then(|p| p.task.clone());
        self.mode = if page.as_ref().is_some_and(|p| p.id == 0) {
            Mode::Write
        } else {
            Mode::Read
        };
        self.page = page;
        self.history = history;
        self.conflict = false;
        self.restored = false;
        self.error = None;
        self.dialog = None;
        self.revisions = false;
        self.sidebar = false;
        let mut current = self.parent;
        for _ in 0..self.index.len() {
            let Some(id) = current else {
                break;
            };
            self.folded.remove(&id);
            current = self
                .index
                .iter()
                .find(|p| p.id == id)
                .and_then(|p| p.parent);
        }
    }
    fn draft(&self) -> Option<Page> {
        let page = self.page.as_ref()?;
        Some(Page {
            id: page.id,
            version: page.version,
            parent: self.parent,
            task: self.task.clone(),
            title: self.title.text.clone(),
            body: self.body.text.clone(),
        })
    }
    fn dirty(&self) -> bool {
        self.page.as_ref().is_some_and(|p| {
            p.id == 0
                || self.restored
                || self.title.text != p.title
                || self.body.text != p.body
                || self.task != p.task
                || self.parent != p.parent
        })
    }
    fn latest(&self) -> Option<&Entry> {
        let id = self.page.as_ref()?.id;
        self.index.iter().find(|entry| entry.id == id)
    }
    fn historical(&self) -> bool {
        self.page
            .as_ref()
            .zip(self.latest())
            .is_some_and(|(p, item)| p.version < item.revision.version)
    }
    fn complete(&mut self, req: Request, result: Result<Response, String>) {
        self.pending = None;
        self.pending_write = false;
        let reply = match result {
            Ok(data) => data,
            Err(error) => {
                if matches!(req,Request::Save{ref page} if page.id!=0) {
                    self.conflict = true;
                }
                self.error = Some(error);
                return;
            }
        };
        self.error = None;
        if let Request::List { query: Some(query) } = &req {
            if self.search.text.trim() == query {
                self.results = Some(reply.pages);
            }
            return;
        }
        self.index = reply.pages;
        match req {
            Request::List { .. } => {
                if self.dirty() && self.historical() {
                    self.conflict = true;
                }
            }
            Request::Remove { .. } => {
                self.reset_search();
                self.select(None, vec![]);
            }
            Request::Save { .. } | Request::Read { .. } => {
                if let Some(page) = reply.page {
                    if matches!(req, Request::Save { .. }) {
                        self.reset_search();
                        if page.task != self.filter {
                            self.filter = None;
                        }
                    }
                    self.select(Some(page), reply.history);
                    self.revisions = self.historical();
                } else {
                    self.error = Some("Server returned no document.".into());
                }
            }
        }
    }
}

/// Don't clear a deep link while its document is still loading.
#[cfg(target_arch = "wasm32")]
pub(super) fn visible_page(s: &State) -> Option<Option<u64>> {
    if !active(s) {
        return Some(None);
    }
    let d = library(s)?;
    (!d.pending_write).then(|| d.page.as_ref().map(|p| p.id).filter(|id| *id != 0))
}

pub(super) fn active(s: &State) -> bool {
    spaces::docs_active(s)
}

fn request(s: &mut State, req: Request, tx: &mut Tx) {
    let source = Scope::current(s);
    let params = json!(req);
    s.pages.next += 1;
    let token = s.pages.next;
    let d = current(s);
    if d.pending_write {
        return;
    }
    d.pending = Some(token);
    // A selected page read can replace the editor, so keep the active
    // form fixed until that reply arrives. Search leaves the draft live.
    d.pending_write = !matches!(req, Request::List { .. });
    d.error = None;
    let selected = source.clone();
    spaces::send(s, &source, params, true, tx, move |s, result, tx| {
        let Some(d) = s
            .pages
            .docs
            .0
            .get_mut(&selected)
            .filter(|d| d.pending == Some(token))
        else {
            return;
        };
        let response = result.and_then(|v| {
            serde_json::from_value(v).map_err(|e| format!("Invalid document reply. {e}"))
        });
        let scroll = matches!(req, Request::Read { .. } | Request::Save { .. });
        let focus = std::mem::take(&mut d.focus_results)
            && matches!(&req, Request::List { query: Some(q) } if d.search.text.trim() == q)
            && response.is_ok() && tx.focused() == Some("doc-search");
        d.complete(req, response);
        if focus && active(s) && Scope::current(s) == selected {
            keyboard::focus_first(current(s), tx);
        }
        if scroll && active(s) && Scope::current(s) == selected {
            tx.scroll_to_instant("docs-preview", 0., 0.);
        }
    });
}

/// The first list reply is unnecessary when opening a shared permalink.
pub(super) fn open_initial(s: &mut State, id: u64, tx: &mut Tx) {
    navigate(s, Target::Read(id, None), tx);
}
pub(super) fn load(s: &mut State, tx: &mut Tx) {
    request(s, Request::List { query: None }, tx)
}
pub(super) fn dirty(s: &State) -> bool {
    library(s).is_some_and(Library::dirty)
}

pub(super) fn enter(s: &mut State, filter: Option<String>, tx: &mut Tx) {
    if dirty(s) && filter.is_none() {
        load(s, tx);
        return;
    }
    navigate(s, Target::Filter(filter), tx);
}

fn navigate(s: &mut State, target: Target, tx: &mut Tx) {
    let d = current(s);
    if d.pending_write {
        return;
    }
    if d.dirty() {
        d.dialog = Some(Dialog::Discard(target));
        return;
    }
    follow(s, target, tx);
}

fn follow(s: &mut State, target: Target, tx: &mut Tx) {
    let d = current(s);
    d.pending = None;
    d.dialog = None;
    match target {
        Target::Read(id, version) => request(s, Request::Read { id, version }, tx),
        Target::Create(mut page) => {
            page.task = d.filter.clone();
            d.select(Some(page), vec![]);
            tx.focus("doc-title", false);
        }
        Target::Import => {
            d.path.clear();
            d.dialog = Some(Dialog::Import);
            #[cfg(not(target_arch = "wasm32"))]
            tx.focus("doc-path", false);
            #[cfg(target_arch = "wasm32")]
            {
                files::reset();
                tx.focus("doc-browse", false);
            }
        }
        Target::Close => d.select(None, vec![]),
        Target::Filter(filter) => {
            d.select(None, vec![]);
            d.reset_search();
            d.filter = filter;
            load(s, tx);
        }
        Target::Back(task) => {
            d.select(None, vec![]);
            d.filter = None;
            spaces::back(s, task, tx);
        }
    }
}

pub(crate) fn open_link(s: &mut State, id: u64, tx: &mut Tx) {
    if !active(s) || !spaces::docs_enabled(s) {
        return;
    }
    if current(s).index.iter().any(|e| e.id == id) {
        open_initial(s, id, tx)
    } else {
        current(s).error = Some(
            "This link does not resolve in this library. Refresh to check for new pages.".into(),
        );
    }
}

fn save(s: &mut State, copy: bool, tx: &mut Tx) {
    let d = current(s);
    if d.mode == Mode::Read || d.pending_write || d.dialog.is_some() {
        return;
    }
    let Some(mut page) = d.draft() else { return };
    page.title = page.title.trim().into();
    if copy {
        page.id = 0;
        page.version = 0;
        page.parent = None;
        page.title
            .truncate(page.title.floor_char_boundary(MAX_TITLE - 7));
        page.title.push_str(" (copy)");
    }
    if let Err(e) = page.validate() {
        d.error = Some(e.to_string());
        return;
    }
    request(s, Request::Save { page }, tx);
}

fn refresh(s: &mut State, tx: &mut Tx) {
    if let Some(id) = current(s).page.as_ref().map(|p| p.id).filter(|id| *id != 0) {
        navigate(s, Target::Read(id, None), tx);
    } else {
        load(s, tx);
    }
}

fn restore(s: &mut State, tx: &mut Tx) {
    let d = current(s);
    let Some(entry) = d.latest().cloned() else {
        return;
    };
    let Some(page) = d.page.as_mut() else {
        return;
    };
    page.version = entry.revision.version;
    page.parent = entry.parent;
    d.parent = entry.parent;
    d.mode = Mode::Write;
    d.restored = true;
    d.revisions = false;
    tx.focus("doc-body", false);
}

fn schedule_search(s: &mut State, tx: &mut Tx) {
    let d = current(s);
    d.results = None;
    d.focus_results = false;
    d.search_after = (!d.search.text.trim().is_empty()).then(|| tx.clock() + 0.18);
    if let Some(deadline) = d.search_after {
        tx.wake_at(deadline);
    }
}

pub(super) fn tick(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    if !active(s) {
        return false;
    }
    let Some(d) = library(s) else { return false };
    if let Some(deadline) = d.search_after {
        if now < deadline {
            tx.wake_at(deadline);
        } else if !d.pending_write {
            search(s, tx);
            return true;
        }
    }
    false
}

fn search(s: &mut State, tx: &mut Tx) {
    current(s).search_after = None;
    let query = current(s).search.text.trim().to_owned();
    if query.len() > 512 {
        current(s).error = Some("Use a shorter search query.".into());
        return;
    }
    if query.is_empty() {
        current(s).reset_search();
        return;
    }
    request(s, Request::List { query: Some(query) }, tx);
}

fn format_selection(s: &mut State, tx: &mut Tx, before: &str, after: &str, fill: &str) {
    let body = &mut current(s).body;
    let start = body.range().0 + before.len();
    let text = if body.selected().is_empty() {
        fill
    } else {
        body.selected()
    };
    let end = start + text.len();
    let value = format!("{before}{text}{after}");
    body.insert(&value);
    body.set_selection(start, end);
    tx.focus("doc-body", false);
}

fn dismiss(s: &mut State) {
    current(s).dialog = None;
}

pub(super) fn key(s: &mut State, event: &KeyEvent, tx: &mut Tx, normal: bool) -> bool {
    let Some(d) = library(s) else {
        return false;
    };
    if d.dialog.is_some() {
        if event.key == Key::Escape {
            dismiss(s);
            return true;
        }
        return false;
    }
    if !d.pending_write
        && matches!(d.mode, Mode::Write | Mode::Split)
        && tx.focused() == Some("doc-body")
        && !event.mods.shift
        && !event.mods.alt
        && (event.is_command('b') || event.is_command('i'))
    {
        let marker = if event.is_command('b') { "**" } else { "*" };
        format_selection(s, tx, marker, marker, "text");
        return true;
    }
    if event.is_command('s') {
        save(s, false, tx);
        return true;
    }
    if event.is_command('f') {
        current(s).sidebar = true;
        tx.focus("doc-search", false);
        return true;
    }
    normal && keyboard::key(s, event, tx)
}

fn tasks(s: &State) -> Vec<(String, String)> {
    spaces::link_targets(s)
}

pub(super) fn can_propose(s: &State) -> bool {
    library(s).is_some_and(|d| {
        d.page.is_some() && !d.pending_write && !d.historical() && d.dialog.is_none()
    })
}

pub(super) fn for_action(s: &State) -> Option<Page> {
    if !can_propose(s) {
        return None;
    }
    library(s)?.draft()
}

pub(super) fn propose(s: &mut State, label: String, base: Page, result: Value) -> Result<()> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Patch {
        title: Option<String>,
        body: Option<String>,
    }
    ensure!(
        for_action(s).as_ref() == Some(&base),
        "The page changed while the command was running."
    );
    let patch: Patch = serde_json::from_value(result)?;
    ensure!(
        patch.title.is_some() || patch.body.is_some(),
        "No document change proposed"
    );
    let mut next = base;
    if let Some(title) = patch.title {
        next.title = title;
    }
    if let Some(body) = patch.body {
        next.body = body;
    }
    next.validate()?;
    current(s).dialog = Some(Dialog::Proposal(label, next));
    Ok(())
}
