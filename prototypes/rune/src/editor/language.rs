//! Native editor commands, tree-backed fallbacks and an opt-in language
//! server session. UI actions never write to disk. A workspace edit is first
//! staged against the opened revisions and confirmed in a native preview.
mod client;
mod controls;
mod edits;
mod reload;
mod server;
mod stage;

use super::*;
use anyhow::{Context, Result, bail, ensure};
use client::{Launch, Provider};
use edits::{Changes, FileEdits, Lines};
use saturn_rune::editor::Change;
use server::Server;
use std::{collections::BTreeSet, ops::Range, path::Path};

pub(super) use controls::dialog;
pub(super) use reload::{DiskState, check_files};
pub(super) use server::poll;

const RENAME: &str = "editor-rename";
const OPEN_SERVER: &str = "editor-start-server";
const APPLY: &str = "editor-apply-edits";

pub(super) struct Choice {
    pub label: String,
    operation: Operation,
}

enum Operation {
    Builtin(&'static str),
    Rune(String),
    Go(usize),
    Reference(String, Value),
    Insert(FileEdits),
    Preview(Vec<FileEdits>),
    Stage(Changes),
}

impl Choice {
    fn new(label: impl Into<String>, operation: Operation) -> Self {
        Self {
            label: label.into(),
            operation,
        }
    }
}

enum Dialog {
    Launch(Launch),
    Rename(Box<TextEdit>),
    Changes(Vec<FileEdits>),
    Reload(reload::Disk),
}

#[derive(Default)]
pub(super) struct Tools {
    pub server: Option<Server>,
    dialog: Option<Dialog>,
    staged: Option<stage::Staged>,
    jump: Option<(String, Value)>,
}

impl Tools {
    pub fn modal(&self) -> bool {
        self.dialog.is_some()
    }
    pub fn status(&self) -> Option<String> {
        self.server.as_ref().map(Server::status)
    }
    pub fn jump_to_reference(&mut self, b: &mut Buffer) {
        if let Some((path, position)) = self.jump.take()
            && path == b.path
            && let Ok(at) = Lines::new(&b.text.text).byte(&position)
        {
            b.text.set_caret(at);
        }
    }
}

impl Buffer {
    pub(super) fn issues(&self) -> impl Iterator<Item = &syntax::Issue> {
        self.diagnostics
            .as_ref()
            .filter(|(version, _)| *version == self.doc.version)
            .into_iter()
            .flat_map(|(_, items)| items.iter())
            .chain(
                self.syntax()
                    .into_iter()
                    .flat_map(|tree| tree.issues.iter()),
            )
    }

    fn identifier(&self) -> Range<usize> {
        let at = self.modal_cursor();
        let text = &self.text.text;
        let start = text[..at]
            .char_indices()
            .rev()
            .take_while(|(_, ch)| identifier(*ch))
            .last()
            .map_or(at, |(i, _)| i);
        let end = at
            + text[at..]
                .find(|ch| !identifier(ch))
                .unwrap_or(text.len() - at);
        start..end
    }

    fn words(&self) -> impl Iterator<Item = Range<usize>> + '_ {
        let text = &self.text.text;
        let mut start = 0;
        text.match_indices(|ch| !identifier(ch))
            .chain(std::iter::once((text.len(), "")))
            .filter_map(move |(end, separator)| {
                let range = start..end;
                start = end + separator.len();
                (!range.is_empty() && range.len() <= 256).then_some(range)
            })
    }

    fn local_references(&self) -> Result<Vec<Range<usize>>> {
        let name = &self.text.text[self.identifier()];
        ensure!(!name.is_empty(), "Place the cursor on a name");
        let matches = self
            .words()
            .filter(|range| {
                &self.text.text[range.clone()] == name
                    && self
                        .syntax()
                        .is_none_or(|tree| tree.identifier(range.clone()))
            })
            .take(513)
            .collect::<Vec<_>>();
        ensure!(
            !matches.is_empty(),
            "No matching identifiers in this buffer"
        );
        ensure!(
            matches.len() <= 512,
            "More than 512 references. Use a smaller file."
        );
        Ok(matches)
    }

    fn local_completions(&self) -> Vec<Choice> {
        let range = self.identifier();
        let prefix = &self.text.text[range.start..self.modal_cursor()];
        let current = &self.text.text[range.clone()];
        let mut words = BTreeSet::new();
        for token in self.words() {
            let item = &self.text.text[token];
            if item != current && item.starts_with(prefix) && item.len() >= 2 {
                words.insert(item);
                if words.len() >= 150 {
                    break;
                }
            }
        }
        words
            .into_iter()
            .map(|name| {
                Choice::new(
                    name,
                    Operation::Insert(FileEdits::for_buffer(
                        self,
                        vec![(range.start, range.end, name.to_string())],
                    )),
                )
            })
            .collect()
    }

    fn local_actions(&self) -> Vec<Choice> {
        let mut changes = vec![];
        let text = &self.text.text;
        let mut offset = 0;
        for line in text.split('\n') {
            let trimmed = line.trim_end();
            if trimmed != line {
                changes.push((offset + trimmed.len(), offset + line.len(), String::new()));
                if changes.len() > 512 {
                    break;
                }
            }
            offset += line.len() + 1;
        }
        let mut actions = vec![];
        let mut add = |name: &str, changes: Vec<Change>| {
            actions.push(Choice::new(
                name,
                Operation::Preview(vec![FileEdits::for_buffer(self, changes)]),
            ))
        };
        if !changes.is_empty() && changes.len() <= 512 {
            add("Trim trailing whitespace", changes);
        }
        if !text.is_empty() && !text.ends_with('\n') {
            add(
                "Insert final newline",
                vec![(text.len(), text.len(), "\n".into())],
            );
        }
        let (start, end) = self.text.range();
        if start < end {
            add(
                "Uppercase selection",
                vec![(start, end, text[start..end].to_uppercase())],
            );
            add(
                "Lowercase selection",
                vec![(start, end, text[start..end].to_lowercase())],
            );
        }
        actions
    }
}

fn identifier(ch: char) -> bool {
    ch.is_alphanumeric() || matches!(ch, '_' | '$')
}

enum Method {
    Complete,
    References,
    Rename(String),
    Actions,
}

fn ask(s: &mut State, method: Method, tx: &mut Tx) -> Result<()> {
    let pane = &mut s.editor.pane;
    let b = &mut pane.tabs[pane.selected];
    b.sync();
    ensure!(
        b.text.preedit().is_none(),
        "Finish text composition before running a command"
    );
    if let Some(server) = &mut pane.language.server
        && server.supports(b)
    {
        return server.ask(b, method, tx);
    }
    let (title, items) = match method {
        Method::Complete => ("Complete from buffer", b.local_completions()),
        Method::References => {
            let choices = b
                .local_references()?
                .into_iter()
                .map(|r| {
                    let line = b.text.line_of_byte(r.start);
                    let label = b.text.text[b.text.line_range(line)]
                        .trim()
                        .chars()
                        .take(120)
                        .collect::<String>();
                    Choice::new(format!("{}   {label}", line + 1), Operation::Go(r.start))
                })
                .collect();
            ("Name matches in this file", choices)
        }
        Method::Rename(name) => {
            let edits = b
                .local_references()?
                .into_iter()
                .map(|r| (r.start, r.end, name.clone()))
                .collect();
            let files = vec![FileEdits::for_buffer(b, edits)];
            return preview(pane, files, tx);
        }
        Method::Actions => ("Buffer actions", b.local_actions()),
    };
    picker::menu(s, title, items, tx);
    Ok(())
}

pub(super) fn choose(s: &mut State, choice: Choice, tx: &mut Tx) -> Result<()> {
    let pane = &mut s.editor.pane;
    match choice.operation {
        Operation::Builtin(id) => {
            action(s, id, tx);
        }
        Operation::Rune(id) => script::submit(s, script::Intent::command(&id)),
        Operation::Go(at) => {
            let b = pane.current_mut().context("No active buffer")?;
            ensure!(b.text.text.is_char_boundary(at), "Target changed");
            b.text.set_caret(at);
        }
        Operation::Reference(path, position) => {
            let line = position["line"].as_u64().context("No reference line")? as usize;
            pane.language.jump = Some((path.clone(), position));
            open_file(s, path, Some(line.saturating_add(1)), true, tx);
        }
        Operation::Insert(files) => edits::apply(pane, &[files])?,
        Operation::Preview(files) => preview(pane, files, tx)?,
        Operation::Stage(changes) => stage::start(s, changes, tx)?,
    }
    tx.request_poll();
    Ok(())
}

fn preview(pane: &mut Pane, files: Vec<FileEdits>, tx: &mut Tx) -> Result<()> {
    ensure!(!files.is_empty(), "No changes to apply");
    pane.language.dialog = Some(Dialog::Changes(files));
    tx.focus(APPLY, false);
    Ok(())
}

fn prompt(s: &mut State, tx: &mut Tx) -> Result<()> {
    let pane = &mut s.editor.pane;
    if pane.language.server.take().is_some() {
        for b in &mut pane.tabs {
            b.diagnostics = None;
        }
        pane.focus(tx);
        return Ok(());
    }
    let local = std::env::var_os("SATURN_URL").is_none_or(|raw| {
        let Ok(url) = url::Url::parse(&raw.to_string_lossy()) else {
            return false;
        };
        matches!(url.scheme(), "ws" | "wss")
            && match url.host() {
                Some(url::Host::Ipv4(addr)) => addr.is_loopback(),
                Some(url::Host::Ipv6(addr)) => addr.is_loopback(),
                _ => false,
            }
    });
    ensure!(
        !s.sample
            && local
            && s.editor
                .owner
                .as_ref()
                .is_some_and(|(key, _)| key.is_empty()),
        "Use a local session on the default daemon to start a language server"
    );
    let provider = Provider::for_path(&pane.current().context("No active file")?.path)
        .context("No language server registered for this file type")?;
    let root = Path::new(&s.active().context("No active session")?.cwd);
    let launch = Launch::resolve(provider, root)?;
    launch.uri(&s.editor.pane.current().unwrap().path)?;
    s.editor.pane.language.dialog = Some(Dialog::Launch(launch));
    tx.focus("editor-server-cancel", false);
    Ok(())
}

fn launch(s: &mut State, tx: &mut Tx) -> Result<()> {
    let Some(Dialog::Launch(launch)) = s.editor.pane.language.dialog.take() else {
        return Ok(());
    };
    let wake = s.editor.wake.clone().context("Editor has not started")?;
    s.editor.pane.language.server = Some(Server::start(launch, wake)?);
    s.editor.pane.focus(tx);
    Ok(())
}

fn submit_rename(s: &mut State, tx: &mut Tx) -> Result<()> {
    let Some(Dialog::Rename(input)) = s.editor.pane.language.dialog.take() else {
        return Ok(());
    };
    let name = input.text.trim();
    ensure!(
        !name.is_empty() && name.len() <= 256 && name.chars().all(identifier),
        "Enter a single valid name"
    );
    s.editor.pane.focus(tx);
    ask(s, Method::Rename(name.to_owned()), tx)
}

fn accept(s: &mut State, tx: &mut Tx) -> Result<()> {
    let pane = &mut s.editor.pane;
    if let Some(Dialog::Changes(files)) = pane.language.dialog.take() {
        edits::apply(pane, &files)?;
        pane.focus(tx);
        tx.request_poll();
    }
    Ok(())
}

fn process(s: &mut State, action: &str, tx: &mut Tx) -> Result<()> {
    let b = s.editor.pane.current().context("Open a file")?;
    match action {
        "editor.reload" => reload::request_reload(s, tx)?,
        "editor.complete" => ask(s, Method::Complete, tx)?,
        "editor.references" => ask(s, Method::References, tx)?,
        "editor.codeAction" => ask(s, Method::Actions, tx)?,
        "editor.rename" => {
            let mut input = TextEdit::new(&b.text.text[b.identifier()]);
            input.set_selection(0, input.text.len());
            s.editor.pane.language.dialog = Some(Dialog::Rename(Box::new(input)));
            tx.focus(RENAME, false);
        }
        "editor.symbols" => {
            let index = b
                .syntax()
                .context("No syntax tree available for this file")?;
            let symbols = index
                .symbols
                .iter()
                .map(|symbol| {
                    let line = b.text.line_of_byte(symbol.at) + 1;
                    Choice::new(
                        format!("{line}   {}", symbol.title),
                        Operation::Go(symbol.at),
                    )
                })
                .collect();
            picker::menu(s, "Document symbols", symbols, tx);
        }
        "editor.diagnostics" => {
            let choices = b
                .issues()
                .map(|issue| {
                    let line = b.text.line_of_byte(issue.span.start) + 1;
                    Choice::new(
                        format!("{line}   {}", issue.message),
                        Operation::Go(issue.span.start),
                    )
                })
                .collect();
            picker::menu(s, "Problems", choices, tx);
        }
        "editor.languageServer" => prompt(s, tx)?,
        "editor.commands" => {
            let mut items = vec![];
            for (id, label) in [
                ("editor.split", "Toggle linked view"),
                ("editor.mode", "Switch conventional and modal keys"),
                ("editor.complete", "Complete name"),
                ("editor.references", "Find references"),
                ("editor.rename", "Rename"),
                ("editor.codeAction", "Code actions"),
                ("editor.symbols", "Go to symbol"),
                ("editor.diagnostics", "Show problems"),
                (
                    "editor.languageServer",
                    if s.editor.pane.language.server.is_some() {
                        "Stop language server"
                    } else {
                        "Start language server"
                    },
                ),
                ("editor.connection", "SQLite connection"),
                ("editor.runQuery", "Run SQL selection or statement"),
                ("editor.reload", "Compare or reload from disk"),
            ] {
                if matches!(id, "editor.connection" | "editor.runQuery")
                    && !s.editor.query_available()
                {
                    continue;
                }
                items.push(Choice::new(label, Operation::Builtin(id)));
            }
            if let Some(host) = &s.editor.scripts {
                for (id, label) in &host.registry.commands {
                    if id == "sql.run" {
                        continue;
                    }
                    items.push(Choice::new(
                        format!("{label}   ·   {id}"),
                        Operation::Rune(id.clone()),
                    ));
                }
            }
            picker::menu(s, "Editor commands", items, tx);
        }
        _ => bail!("Unknown editor action"),
    }
    Ok(())
}

pub(super) fn action_handler(s: &mut State, action: &str, tx: &mut Tx) {
    if let Err(e) = process(s, action, tx) {
        s.editor.pane.error = Some(format!("{e:#}"));
    }
}

fn reply(s: &mut State, kind: Method, data: Value, tx: &mut Tx) -> Result<()> {
    let pane = &s.editor.pane;
    let b = pane.current().context("No active buffer")?;
    let launch = pane
        .language
        .server
        .as_ref()
        .context("Language server stopped")?
        .launch();
    match kind {
        Method::Complete => {
            let lines = Lines::new(&b.text.text);
            let prefix = b.identifier().start..b.modal_cursor();
            let choices = data
                .get("items")
                .unwrap_or(&data)
                .as_array()
                .into_iter()
                .flatten()
                .take(200)
                .filter_map(|item| {
                    let name = item["label"].as_str()?;
                    let detail = item["detail"]
                        .as_str()
                        .unwrap_or("")
                        .chars()
                        .take(60)
                        .collect::<String>();
                    let edits = edits::completion(&lines, item, prefix.clone()).ok()?;
                    Some(Choice::new(
                        format!("{name}  {detail}"),
                        Operation::Insert(FileEdits::for_buffer(b, edits)),
                    ))
                })
                .collect();
            picker::menu(s, "Completions", choices, tx);
        }
        Method::References => {
            let choices = data
                .as_array()
                .into_iter()
                .flatten()
                .take(512)
                .filter_map(|item| {
                    let path = launch.relative(item["uri"].as_str()?).ok()?;
                    let start = &item["range"]["start"];
                    let line = start["line"].as_u64()?.checked_add(1)?;
                    let col = start["character"].as_u64()?.checked_add(1)?;
                    Some(Choice::new(
                        format!("{path}:{line}:{col}"),
                        Operation::Reference(path, start.clone()),
                    ))
                })
                .collect();
            picker::menu(s, "References in this checkout", choices, tx);
        }
        Method::Rename(_) => stage::start(s, edits::workspace(launch, &data)?, tx)?,
        Method::Actions => {
            let mut actions = b.local_actions();
            for item in data.as_array().into_iter().flatten().take(100) {
                if !item["disabled"].is_null() || !item["command"].is_null() {
                    continue;
                }
                if let Some(label) = item["title"].as_str()
                    && let Ok(changes) = edits::workspace(launch, &item["edit"])
                {
                    actions.push(Choice::new(label, Operation::Stage(changes)));
                }
            }
            picker::menu(s, "Code actions", actions, tx);
        }
    }
    Ok(())
}
