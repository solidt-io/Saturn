mod mapping;

use super::motion::line_count;
use super::{
    motion::{lines, motion, selection, step},
    *,
};
use super::{
    record::{Recorder, Stroke},
    script::Intent,
};
use anyhow::{Result, ensure};
use saturn_rune::editor::{Call, Effect, Registry};
use std::{ops::Range, sync::Arc};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Leader {
    Root,
    Search,
    Chat,
    Tree,
    FocusFiles,
    FocusCode,
    Files,
    Recent,
    Grep,
    Word,
    Buffers,
    Lines,
    Save,
    Close,
    Side,
    Add,
    Comment,
    Notes,
    Window,
    Tools,
    Run(&'static str),
}

#[derive(Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Normal,
    Insert,
    Visual {
        anchor: usize,
        head: usize,
        lines: bool,
    },
    Command(String),
    Custom(String),
}

#[derive(Default)]
pub(super) struct Vim {
    mode: Mode,
    register: String,
    linewise: bool,
    preferred: Option<usize>,
    search: String,
    pending: String,
    mapping: String,
    count: usize,
    multiplied: usize,
    conventional: bool,
    pub(super) recorder: Recorder,
    pub(super) input_revision: u64,
    pub(super) awaiting: bool,
    pub(super) intent: Option<Intent>,
    registry: Arc<Registry>,
}

impl Vim {
    pub(super) fn linked(&self) -> Self {
        let mut vim = Self {
            registry: self.registry.clone(),
            ..Self::default()
        };
        vim.recorder.shared = self.recorder.shared.clone();
        vim.profile(self.conventional);
        vim
    }

    pub(super) fn profile(&mut self, conventional: bool) {
        self.conventional = conventional;
        self.cancel_pending();
        self.mode = if conventional {
            Mode::Insert
        } else {
            Mode::Normal
        };
    }

    pub(super) fn mode_name(&self) -> &str {
        match &self.mode {
            Mode::Normal => "normal",
            Mode::Insert => "insert",
            Mode::Visual { .. } => "visual",
            Mode::Command(_) => "command",
            Mode::Custom(name) => name,
        }
    }

    pub(super) fn rebind(&mut self, registry: &Arc<Registry>) {
        if !Arc::ptr_eq(&self.registry, registry) && !self.mapping.is_empty() {
            self.clear_chord();
        }
        self.registry = registry.clone();
        if let Mode::Custom(mode) = &self.mode
            && !registry.bindings.keys().any(|(m, _)| m == mode)
        {
            self.mode = Mode::Normal;
        }
    }

    fn is_operator(&self, key: &str) -> bool {
        matches!(key, "d" | "y" | "c") || self.registry.operators.contains(key)
    }

    // A newer key or editor command supersedes any unfinished Rune
    // request, including requests whose cursor has not moved (e.g. Esc).
    pub(super) fn supersede(&mut self) {
        self.input_revision = self.input_revision.wrapping_add(1);
        if std::mem::take(&mut self.awaiting) || self.recorder.started.is_some() {
            self.recorder.abort();
        }
    }

    pub(super) fn clear_chord(&mut self) {
        self.supersede();
        self.mapping.clear();
        self.intent = None;
        self.multiplied = 0;
        self.recorder.abort();
        self.count = 0;
        self.pending.clear();
        self.preferred = None;
    }

    pub(super) fn cancel_pending(&mut self) {
        self.clear_chord();
        if matches!(self.mode, Mode::Visual { .. }) {
            self.mode = Mode::Normal;
        }
    }

    pub(super) fn block(&self) -> bool {
        self.mode == Mode::Normal
    }
    pub(super) fn status(&self, t: &Appearance) -> (&str, String, u32) {
        if let Some(name) = self.recorder.recording() {
            return (
                "RECORD",
                format!("Recording @{name}   ·   q to stop"),
                t.error,
            );
        }
        match &self.mode {
            Mode::Custom(mode) => (mode, "Esc  Normal".into(), t.accent),
            Mode::Insert if self.conventional => {
                ("TEXT", "Click TEXT for modal keys".into(), t.working)
            }
            Mode::Normal => {
                let hint = if self.pending.is_empty() && self.mapping.is_empty() && self.count == 0
                {
                    "Space  Commands".to_owned()
                } else {
                    format!(
                        "{}{}",
                        if self.count == 0 {
                            String::new()
                        } else {
                            self.count.to_string()
                        },
                        if self.mapping.is_empty() {
                            &self.pending
                        } else {
                            &self.mapping
                        }
                    )
                };
                ("NORMAL", hint, t.accent)
            }
            Mode::Insert => ("INSERT", "Esc  Normal".into(), t.idle),
            Mode::Visual { lines, .. } => (
                if *lines { "VISUAL LINE" } else { "VISUAL" },
                "Esc  Normal".into(),
                t.waiting,
            ),
            Mode::Command(input) => (
                if input.starts_with(':') {
                    "COMMAND"
                } else {
                    "SEARCH"
                },
                input.clone(),
                t.working,
            ),
        }
    }
}

impl Pane {
    fn choices(&self, leader: Leader) -> Vec<(&'static str, &'static str, Leader)> {
        use Leader::*;
        let mut items = vec![];
        match leader {
            Root => {
                items.extend([("e", "Toggle file tree", Tree), ("s", "Search", Search)]);
                if self.current().is_some() {
                    items.extend([
                        (" ", "Switch buffer", Buffers),
                        ("/", "Find line", Lines),
                        ("w", "Save", Save),
                        ("x", "Close buffer", Close),
                        ("l", "Editor tools", Tools),
                    ]);
                    if self.chat {
                        items.push(("a", "Chat", Chat));
                    }
                }
            }
            Search => {
                items.extend([
                    ("f", "Find files", Files),
                    ("g", "Search in files", Grep),
                    (".", "Recent files", Recent),
                ]);
                if self.current().is_some() {
                    items.push(("w", "Word under cursor", Word));
                }
            }
            Chat => {
                items.extend([
                    ("v", "Add to chat", Add),
                    ("c", "Comment", Comment),
                    ("s", "Ask in side chat", Side),
                ]);
                if !self.notes.is_empty() {
                    items.push(("m", "Send notes to draft", Notes));
                }
            }
            Tools => items.extend([
                (" ", "Commands", Run("editor.commands")),
                ("s", "Symbols", Run("editor.symbols")),
                ("d", "Problems", Run("editor.diagnostics")),
                ("c", "Complete", Run("editor.complete")),
                ("r", "References", Run("editor.references")),
                ("n", "Rename", Run("editor.rename")),
                ("a", "Code actions", Run("editor.codeAction")),
                ("l", "Language server", Run("editor.languageServer")),
                ("b", "Database", Run("editor.connection")),
                ("q", "Run SQL", Run("editor.runQuery")),
                ("v", "Split", Run("editor.split")),
            ]),
            Window => items.extend([
                ("h", "Focus files", FocusFiles),
                ("l", "Focus editor", FocusCode),
            ]),
            _ => {}
        }
        items
    }
}

impl Buffer {
    fn find(&mut self, reverse: bool) {
        let needle = &self.vim.search;
        if needle.is_empty() {
            return;
        }
        let text = &self.text.text;
        let cursor = self.text.focus;
        let found = if reverse {
            text[..cursor].rfind(needle).or_else(|| text.rfind(needle))
        } else {
            let start = step(&self.text, cursor, true);
            text[start..]
                .find(needle)
                .map(|pos| pos + start)
                .or_else(|| text.find(needle))
        };
        if let Some(pos) = found {
            self.text.set_caret(pos);
        }
    }

    fn select_range(&mut self, range: Range<usize>, reversed: bool) {
        if reversed {
            self.text.set_selection(range.end, range.start);
        } else {
            self.text.set_selection(range.start, range.end);
        }
    }

    fn replace(&mut self, range: Range<usize>, content: &str, cursor: usize) {
        self.text.set_selection(range.start, range.end);
        self.text.insert(content);
        self.text.set_caret(cursor);
    }

    fn operator(&mut self, operation: &str, mut range: Range<usize>, linewise: bool) {
        if self.vim.registry.operators.contains(operation) {
            self.vim.intent = Some(Intent {
                range: Some(range),
                ..Intent::new(Call::Operator(operation.into()))
            });
            return;
        }
        let text = &self.text;
        self.vim.linewise = linewise;
        self.vim.register = text.text[range.clone()].to_owned();
        self.vim.recorder.shared.write(
            self.vim.recorder.named.take(),
            self.vim.register.clone(),
            linewise,
            operation == "y",
        );
        self.vim.mode = Mode::Normal;
        self.vim.preferred = None;
        if operation == "y" {
            self.select_range(range.start..range.start, false);
            return;
        }
        let mut replacement = "";
        if operation == "c" {
            self.vim.mode = Mode::Insert;
            if linewise && self.vim.register.ends_with('\n') {
                replacement = "\n";
            }
        } else if linewise
            && range.start > 0
            && range.end == text.text.len()
            && !self.vim.register.ends_with('\n')
        {
            range.start -= 1;
        }
        let start = range.start;
        self.replace(range, replacement, start);
    }

    fn paste(&mut self, after: bool, count: usize) {
        let Some((selected, linewise)) = self
            .vim
            .recorder
            .shared
            .read(self.vim.recorder.named.take())
        else {
            return;
        };
        self.vim.register = selected;
        self.vim.linewise = linewise;
        if self.vim.register.is_empty() && !self.vim.linewise {
            return;
        }
        let text = &self.text;
        let cursor = text.focus;
        let row = text.line_of_byte(cursor);
        let mut source = self.vim.register.clone();
        let mut at = cursor;
        let mut prefix = false;
        if self.vim.linewise {
            if after && row + 1 == line_count(text) {
                at = text.text.len();
                source = format!("\n{}", source.strip_suffix('\n').unwrap_or(&source));
                prefix = true;
            } else {
                at = text.line_range(row + usize::from(after)).start;
                if !source.ends_with('\n') {
                    source.push('\n');
                }
            }
        } else if after && cursor < text.line_range(row).end {
            at = step(text, cursor, true);
        }
        // Keep counted pastes within the same 2 MiB limit as editor.save.
        if source
            .len()
            .saturating_mul(count)
            .saturating_add(text.text.len())
            > 2 * 1024 * 1024
        {
            return;
        }
        let source = source.repeat(count);
        let cursor = if self.vim.linewise {
            at + usize::from(prefix)
        } else {
            at + source
                .grapheme_indices(true)
                .next_back()
                .map(|(i, _)| i)
                .unwrap_or_default()
        };
        self.replace(at..at, &source, cursor);
    }

    pub(super) fn modal_cursor(&self) -> usize {
        if let Mode::Visual { head, .. } = self.vim.mode {
            self.text.text.floor_char_boundary(head)
        } else {
            self.text.focus
        }
    }

    fn object(&mut self, operator: &str, range: Range<usize>) {
        if !operator.is_empty() {
            self.operator(operator, range, false);
        } else if range.is_empty() {
            self.text.set_caret(range.start);
            self.vim.mode = Mode::Normal;
        } else {
            self.vim.mode = Mode::Visual {
                anchor: range.start,
                head: step(&self.text, range.end, false),
                lines: false,
            };
            self.select_range(range, false);
        }
    }

    pub(super) fn apply_effect(&mut self, intent: Intent, effect: Effect) -> Result<()> {
        self.sync();
        let before = self.doc.version;
        match effect {
            Effect::Select(range) => {
                ensure!(
                    self.text.text.get(range.clone()).is_some(),
                    "Invalid object range"
                );
                self.object(&intent.operator, range);
            }
            Effect::Move(target) => {
                ensure!(self.text.text.is_char_boundary(target), "Invalid motion");
                let cursor = self.modal_cursor();
                if !intent.operator.is_empty() {
                    self.operator(
                        &intent.operator,
                        cursor.min(target)..cursor.max(target),
                        false,
                    );
                } else if let Mode::Visual {
                    anchor,
                    head,
                    lines,
                } = &mut self.vim.mode
                {
                    *head = target;
                    let anchor = *anchor;
                    let range = selection(&self.text, anchor, target, *lines);
                    self.select_range(range, target < anchor);
                } else {
                    self.text.set_caret(target);
                }
            }
            Effect::Mode(mode) => match mode.as_str() {
                "insert" => self.vim.mode = Mode::Insert,
                "normal" => self.vim.mode = Mode::Normal,
                "visual" => {
                    let head = self.modal_cursor();
                    self.object("", selection(&self.text, head, head, false));
                }
                _ => self.vim.mode = Mode::Custom(mode),
            },
            Effect::Edit(changes) => {
                self.transaction(before, &changes)?;
                if matches!(intent.call, Call::Operator(_))
                    || matches!(self.vim.mode, Mode::Visual { .. })
                {
                    self.vim.mode = Mode::Normal;
                }
            }
            Effect::Decorate(marks) if intent.call.observer() => {
                self.doc.events.marks.insert(intent.call.clone(), marks);
            }
            Effect::Decorate(marks) => self.doc.marks = marks,
            Effect::None => (),
            Effect::Query(_) => anyhow::bail!("A query requires the connection dialog"),
        }
        if !intent.call.observer() {
            self.finish_stroke(before, true);
            if self.vim.intent.is_none() {
                self.advance_replay();
            }
        }
        Ok(())
    }

    fn finish_stroke(&mut self, before: u64, remember: bool) {
        self.sync();
        if self.vim.intent.is_some()
            || !self.vim.pending.is_empty()
            || !self.vim.mapping.is_empty()
            || self.vim.count > 0
            || self.vim.recorder.named.is_some()
        {
            return;
        }
        if matches!(self.vim.mode, Mode::Insert) {
            self.vim.recorder.inserting.get_or_insert(before);
            self.group(before != self.doc.version);
        } else {
            self.vim
                .recorder
                .complete(remember && before != self.doc.version);
        }
    }

    fn normal(&mut self, key: &str) {
        self.sync();
        self.group(false);
        let before = self.doc.version;
        if self.vim.pending == "q" || self.vim.pending == "@" {
            let recording = std::mem::take(&mut self.vim.pending) == "q";
            let count = std::mem::take(&mut self.vim.count);
            self.vim.recorder.complete(false);
            if let Some(name) = key.chars().next().filter(|_| key.len() == 1) {
                if recording {
                    self.vim.recorder.begin(name);
                } else if self.vim.recorder.started.is_none() {
                    self.vim.recorder.play(Some(name), count, before);
                    self.advance_replay();
                }
            }
            return;
        }
        if self.vim.pending.is_empty()
            && self.vim.mapping.is_empty()
            && matches!(self.vim.mode, Mode::Normal)
            && matches!(key, "q" | "@" | ".")
        {
            if self.vim.recorder.started.is_some() {
                return;
            }
            self.vim.recorder.complete(false);
            if key == "q" && self.vim.recorder.recording().is_some() {
                self.vim.recorder.finish();
            } else if key == "." {
                let count = std::mem::take(&mut self.vim.count);
                self.vim.recorder.play(None, count, before);
                self.advance_replay();
            } else {
                self.vim.pending = key.into();
            }
            return;
        }
        self.vim.recorder.push(Stroke::Key(key.into()));
        if self.vim.pending == "\"" {
            self.vim.pending.clear();
            self.vim.recorder.named = key.chars().next().filter(|c| {
                key.len() == 1 && (c.is_ascii_alphanumeric() || matches!(c, '_' | '"'))
            });
            return;
        }
        self.normal_inner(key);
        self.finish_stroke(before, key != "u");
    }

    fn advance_replay(&mut self) {
        while let Some(stroke) = self.vim.recorder.next() {
            match stroke {
                Stroke::Key(k) => self.normal(&k),
                Stroke::Insert(key) if matches!(self.vim.mode, Mode::Insert) => {
                    self.text.key(&key, None);
                    self.sync();
                }
                Stroke::Escape => self.escape(),
                _ => {
                    self.vim.recorder.abort();
                    break;
                }
            }
            if self.vim.intent.is_some() {
                // Replay resumes after the worker validates the effect.
                // The host rejects external effects before any database access.
                break;
            }
        }
    }

    fn normal_inner(&mut self, key: &str) {
        if self.vim.pending.is_empty() && self.vim.mapped(key) {
            return;
        }
        if self.vim.pending != "r"
            && key.len() == 1
            && let Some(n) = key.chars().next().and_then(|c| c.to_digit(10))
            && (n != 0 || self.vim.count > 0)
        {
            self.vim.count = (self.vim.count * 10 + n as usize).min(100_000);
            return;
        }
        if self.vim.pending.is_empty() {
            if matches!(self.vim.mode, Mode::Custom(_)) {
                return;
            }
            if self.vim.is_operator(key) && self.text.selected().is_empty() {
                self.vim.multiplied = std::mem::take(&mut self.vim.count);
                self.vim.pending = key.to_string();
                return;
            }
            if matches!(key, "g" | "r" | "\"") {
                self.vim.pending = key.to_string();
                return;
            }
        }
        if matches!(key, "i" | "a")
            && (self.vim.is_operator(&self.vim.pending)
                || self.vim.pending.is_empty() && matches!(self.vim.mode, Mode::Visual { .. }))
        {
            self.vim.pending.push_str(key);
            return;
        }
        let pending = std::mem::take(&mut self.vim.pending);
        let mut count = std::mem::take(&mut self.vim.count);
        let multiplier = std::mem::take(&mut self.vim.multiplied);
        if multiplier > 0 {
            count = (count.max(1).saturating_mul(multiplier)).min(100_000);
        }
        if pending.ends_with(['i', 'a']) {
            let around = pending.ends_with('a');
            let operation = &pending[..pending.len() - 1];
            if self.vim.registry.objects.contains(key) {
                self.vim.intent = Some(Intent {
                    operator: operation.into(),
                    count,
                    around,
                    ..Intent::new(Call::Object(key.into()))
                });
            } else if let Some(range) = self
                .syntax()
                .and_then(|idx| idx.object(self.modal_cursor(), key, count, around))
                .or_else(|| motion::object(&self.text, self.modal_cursor(), key, count, around))
            {
                self.object(operation, range);
            }
            return;
        }
        if pending.is_empty() && self.vim.registry.operators.contains(key) {
            let (start, end) = self.text.range();
            self.operator(key, start..end, false);
            return;
        }
        if self.vim.registry.motions.contains(key)
            && (pending.is_empty() || self.vim.is_operator(&pending))
        {
            self.vim.intent = Some(Intent {
                operator: pending,
                count,
                ..Intent::new(Call::Motion(key.into()))
            });
            return;
        }
        let times = count.max(1);
        let text = &self.text;
        let (a, b) = text.range();
        let selected = a..b;
        let cursor = if let Mode::Visual { head, .. } = self.vim.mode {
            text.text.floor_char_boundary(head)
        } else {
            text.focus
        };
        let row = text.line_of_byte(cursor);
        let first = text.line_range(row).start;
        let end = text.line_range(row).end;
        let key = if pending == "g" && key == "g" {
            "gg"
        } else {
            key
        };
        if pending == "r" {
            if key.chars().count() == 1 && cursor < end {
                let to = forward(text, cursor, end, times);
                let content = key.repeat(times.min(text.text[cursor..to].graphemes(true).count()));
                self.replace(cursor..to, &content, cursor + content.len() - key.len());
            }
            return;
        }
        if key == pending && self.vim.is_operator(key) {
            self.operator(key, lines(text, row, row + times - 1), true);
            return;
        }
        if let Some(target) = motion(text, cursor, key, count, &mut self.vim.preferred) {
            if self.vim.is_operator(&pending) {
                let linewise = matches!(key, "j" | "k" | "G" | "gg");
                let range = if linewise || matches!(key, "e" | "E" | "$" | "end") {
                    selection(text, cursor, target, linewise)
                } else {
                    cursor.min(target)..cursor.max(target)
                };
                self.operator(&pending, range, linewise);
            } else if let Mode::Visual {
                anchor,
                head,
                lines,
            } = &mut self.vim.mode
            {
                *head = target;
                let anchor = text.text.floor_char_boundary(*anchor);
                let range = selection(text, anchor, target, *lines);
                self.select_range(range, target < anchor);
            } else {
                self.select_range(target..target, false);
            }
            return;
        }
        if !pending.is_empty() {
            return;
        }
        match key {
            "i" | "I" | "a" | "A" => {
                let at = match key {
                    "I" => motion(text, cursor, "^", 1, &mut None).unwrap_or(first),
                    "A" => end,
                    "a" if cursor < end => step(text, cursor, true),
                    _ => cursor,
                };
                self.select_range(at..at, false);
                self.vim.mode = Mode::Insert;
            }
            "o" | "O" => {
                let at = if key == "o" { end } else { first };
                let indent: String = text.text[text.line_range(row)]
                    .chars()
                    .take_while(|c| c.is_whitespace())
                    .collect();
                let content = if key == "o" {
                    format!("\n{indent}")
                } else {
                    format!("{indent}\n")
                };
                self.replace(
                    at..at,
                    &content,
                    at + indent.len() + usize::from(key == "o"),
                );
                self.vim.mode = Mode::Insert;
            }
            "v" | "V" => {
                let lines = key == "V";
                if matches!(self.vim.mode,Mode::Visual{lines:old,..} if old==lines) {
                    self.vim.mode = Mode::Normal;
                    self.select_range(cursor..cursor, false);
                } else {
                    self.vim.mode = Mode::Visual {
                        anchor: cursor,
                        head: cursor,
                        lines,
                    };
                    self.select_range(selection(text, cursor, cursor, lines), false);
                }
            }
            "y" | "d" | "c" | "x" | "delete" | "s" if !selected.is_empty() => {
                let linewise = matches!(self.vim.mode, Mode::Visual { lines: true, .. });
                self.operator(if key == "s" { "c" } else { key }, selected, linewise);
            }
            "x" | "delete" | "s" if cursor < end => {
                self.operator(
                    if key == "s" { "c" } else { "d" },
                    cursor..forward(text, cursor, end, times),
                    false,
                );
            }
            "X" if cursor > first => self.operator("d", step(text, cursor, false)..cursor, false),
            "D" | "C" => self.operator(if key == "D" { "d" } else { "c" }, cursor..end, false),
            "Y" => self.operator("y", lines(text, row, row + times - 1), true),
            "p" | "P" => self.paste(key == "p", times),
            "u" => self.history_step(false, false),
            "n" | "N" => self.find(key == "N"),
            ":" | "/" | "?" => self.vim.mode = Mode::Command(key.into()),
            _ => {}
        }
    }
}

fn forward(text: &TextEdit, mut pos: usize, end: usize, count: usize) -> usize {
    for _ in 0..count {
        if pos >= end {
            break;
        }
        pos = step(text, pos, true);
    }
    pos
}

pub(super) fn command(s: &mut State, action: Leader, tx: &mut Tx) {
    use Leader::*;
    let pane = &mut s.editor.pane;
    pane.leader = None;
    match action {
        Root | Search | Chat | Window | Tools => pane.leader = Some(action),
        Run(id) => {
            super::action(s, id, tx);
        }
        Tree => files::toggle(s, !s.editor.pane.files.visible, tx),
        FocusFiles => files::toggle(s, true, tx),
        FocusCode => pane.focus(tx),
        Files => picker::show(s, Pick::Files, "", tx),
        Recent => picker::show(s, Pick::Recent, "", tx),
        Grep => picker::show(s, Pick::Grep, "", tx),
        Buffers => picker::show(s, Pick::Buffers, "", tx),
        Lines => picker::show(s, Pick::Lines, "", tx),
        Word => {
            let word = pane
                .current()
                .and_then(|b| {
                    let mut words = b.text.text.unicode_word_indices();
                    words
                        .find(|(i, word)| *i <= b.text.focus && b.text.focus < *i + word.len())
                        .map(|(_, word)| word.to_owned())
                })
                .unwrap_or_default();
            picker::show(s, Pick::Grep, &word, tx);
        }
        Save => save(s, false, tx),
        Close => pane.close(pane.selected, false, true, tx),
        Side | Add | Comment => annotate(s, action, tx),
        Notes => send_notes(s, tx),
    }
}

pub(super) fn guide(p: &Pane, t: &Appearance) -> Option<El> {
    mapping::guide(p, p.leader, t)
}

pub(super) fn key(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    let registry = s.editor.scripts.as_ref().map(|host| host.registry.clone());
    let pane = &mut s.editor.pane;
    if pane.picker.is_some()
        || pane.discard.is_some()
        || pane.current().is_some_and(Buffer::recovery_pending)
        || pane.language.modal()
    {
        return false;
    }
    let code = tx.focus_within(CODE) || tx.focus_within(SECONDARY);
    if code && let Some(tab) = pane.current_mut() {
        tab.activate(tx.focus_within(SECONDARY));
        if let Some(registry) = registry {
            tab.vim.rebind(&registry);
        }
        tab.vim.supersede();
        if tab.text.preedit().is_some() {
            return false;
        }
    }
    if code {
        let shortcut = match event.key {
            Key::Enter if event.mods.cmd => Some("editor.runQuery"),
            Key::Function(2) => Some("editor.rename"),
            Key::Function(12) if event.mods.shift => Some("editor.references"),
            Key::Command('.') => Some("editor.codeAction"),
            Key::Command('\\') => Some("editor.split"),
            Key::Command('o') if event.mods.shift => Some("editor.symbols"),
            _ if event.is_command(' ') => Some("editor.complete"),
            _ => None,
        };
        if let Some(id) = shortcut {
            return action(s, id, tx);
        }
    }
    if let Key::Command(ch) = event.key {
        let action = match ch {
            'z' if code => {
                if let Some(tab) = pane.current_mut() {
                    tab.history_step(event.mods.shift, false);
                }
                return true;
            }
            's' if !event.mods.shift => Leader::Save,
            'p' if !event.mods.shift => Leader::Files,
            'b' => Leader::Tree,
            'h' => Leader::FocusFiles,
            'l' => Leader::FocusCode,
            'w' if code => Leader::Window,
            'r' if !event.mods.shift && code && pane.current().is_some_and(|b| b.vim.block()) => {
                if let Some(b) = pane.current_mut() {
                    b.history_step(true, false);
                }
                return true;
            }
            _ => return false,
        };
        command(s, action, tx);
        return true;
    }
    if tx.focus_within(PATH) || tx.focus_within(COMMENT) {
        if event.key == Key::Escape {
            if tx.focus_within(COMMENT) {
                finish_comment(s, false, tx);
            } else {
                pane.focus(tx);
            }
            return true;
        }
        return false;
    }
    let key = match &event.key {
        Key::Text(text) => text.as_str(),
        Key::Enter => "enter",
        Key::Escape => "escape",
        Key::Backspace => "backspace",
        Key::Delete => "delete",
        Key::Left => "left",
        Key::Right => "right",
        Key::Up => "up",
        Key::Down => "down",
        Key::Home => "home",
        Key::End => "end",
        _ => return false,
    };
    if let Some(leader) = pane.leader.take() {
        if code && mapping::leader_key(s, leader, key, tx) {
            return true;
        }
        if let Some((_, _, action)) = s
            .editor
            .pane
            .choices(leader)
            .into_iter()
            .find(|&(k, _, _)| k == key)
        {
            command(s, action, tx);
        }
        return true;
    }
    let tree = tx.focus_within(FILES);
    let editor = tx.focused() == Some(HOST);
    if !code && !tree && !editor {
        return false;
    }
    if key == " "
        && (!code
            || pane
                .current()
                .is_none_or(|b| b.vim.mapping.is_empty() && b.vim.pending.is_empty()))
        && (!code
            || pane
                .current()
                .is_none_or(|b| !matches!(b.vim.mode, Mode::Insert | Mode::Command(_))))
    {
        command(s, Leader::Root, tx);
        return true;
    }
    if tree {
        return files::key(s, key, tx);
    }
    if !code {
        return false;
    }
    let Some(tab) = pane.current_mut() else {
        return false;
    };
    if key == "escape" {
        tab.escape();
        return true;
    }
    match &mut tab.vim.mode {
        Mode::Insert => {
            if !tab.vim.conventional {
                tab.vim.recorder.push(Stroke::Insert(event.clone()));
            }
            return false;
        }
        Mode::Command(input) => match key {
            "enter" => {
                let command = std::mem::take(input);
                tab.vim.mode = Mode::Normal;
                ex(s, &command, tx);
            }
            "backspace" => {
                input.pop();
                if input.is_empty() {
                    tab.vim.mode = Mode::Normal;
                }
            }
            _ if matches!(event.key, Key::Text(_)) => input.push_str(key),
            _ => {}
        },
        _ => {
            tab.normal(key);
            if let Some(intent) = tab.vim.intent.take() {
                script::submit(s, intent);
            }
            tx.request_poll();
        }
    }
    true
}

impl Buffer {
    fn escape(&mut self) {
        self.sync();
        self.group(false);
        let insertion = self.vim.recorder.inserting;
        self.vim.recorder.push(Stroke::Escape);
        self.vim
            .recorder
            .complete(insertion.is_some_and(|version| version != self.doc.version));
        self.vim.multiplied = 0;
        self.vim.count = 0;
        self.vim.pending.clear();
        self.vim.mapping.clear();
        self.vim.preferred = None;
        if self.vim.conventional && matches!(self.vim.mode, Mode::Insert) {
            self.text.set_caret(self.text.focus);
            return;
        }
        let mode = std::mem::take(&mut self.vim.mode);
        let cursor = self.text.focus;
        let at = match mode {
            Mode::Visual { head, .. } => self.text.text.floor_char_boundary(head),
            Mode::Insert if !self.text.text[..cursor].ends_with('\n') => {
                step(&self.text, cursor, false)
            }
            _ => cursor,
        };
        self.text.set_caret(at);
    }
}

fn ex(s: &mut State, cmd: &str, tx: &mut Tx) {
    let pane = &mut s.editor.pane;
    let index = pane.selected;
    let len = pane.tabs.len();
    match cmd {
        ":split" | ":vsplit" | ":vs" => {
            pane.tabs[index].toggle_split();
            pane.focus(tx);
        }
        ":keys" => pane.toggle_keys(),
        ":query" => {
            action(s, "editor.runQuery", tx);
        }
        ":db" => {
            action(s, "editor.connection", tx);
        }
        ":reload" | ":edit!" | ":e!" => {
            action(s, "editor.reload", tx);
        }
        ":Lsp" => {
            action(s, "editor.languageServer", tx);
        }
        ":commands" => {
            action(s, "editor.commands", tx);
        }
        ":rename" => {
            action(s, "editor.rename", tx);
        }
        ":refs" => {
            action(s, "editor.references", tx);
        }
        ":symbols" => {
            action(s, "editor.symbols", tx);
        }
        ":actions" => {
            action(s, "editor.codeAction", tx);
        }
        ":problems" => {
            action(s, "editor.diagnostics", tx);
        }
        _ if cmd.starts_with(":Rune ") => script::submit(s, Intent::command(cmd[6..].trim())),
        ":redo" => pane.tabs[index].history_step(true, false),
        ":branch" => pane.tabs[index].history_step(true, true),
        ":w" => save(s, false, tx),
        ":wq" | ":x" => save(s, true, tx),
        ":q" | ":bd" => pane.close(index, false, true, tx),
        ":q!" | ":bd!" => pane.close(index, true, true, tx),
        ":bn" | ":bnext" => pane.select((index + 1) % len, None, true, tx),
        ":bp" | ":bprev" => pane.select((index + len - 1) % len, None, true, tx),
        ":e" | ":edit" => picker::show(s, Pick::Files, "", tx),
        _ if cmd.starts_with(":e ") => open_file(s, cmd[3..].trim().to_owned(), None, true, tx),
        _ if cmd.starts_with('/') || cmd.starts_with('?') => {
            let tab = &mut pane.tabs[index];
            if cmd.len() > 1 {
                tab.vim.search = cmd[1..].into();
            }
            tab.find(cmd.starts_with('?'));
        }
        _ => {
            if let Ok(line) = cmd[1..].parse() {
                pane.tabs[index].go_to(line);
            } else {
                pane.error = Some(format!("Unknown command: {cmd}"));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn operators_use_character_boundaries_changelines_and_undo() {
        let mut b = Buffer::new("x".into(), "æble\n🪐 saturn\nend\n", String::new());
        for key in ["j", "x"] {
            b.normal(key);
        }
        assert_eq!(b.text.text, "æble\n saturn\nend\n");
        b.normal("u");
        assert_eq!(b.text.text, "æble\n🪐 saturn\nend\n");
        for key in ["g", "g", "2", "d", "d"] {
            b.normal(key);
        }
        assert_eq!(b.text.text, "end\n");
        assert!(b.vim.linewise);
        b.normal("p");
        assert_eq!(b.text.text, "end\næble\n🪐 saturn\n");
        for key in ["g", "g", "v", "l"] {
            b.normal(key);
        }
        assert_eq!(b.text.selected(), "en");
        b.text.insert("æ");
        b.normal("l");
        b.escape();
        assert!(b.text.text.is_char_boundary(b.text.focus));
    }
}

#[cfg(test)]
mod composition {
    use super::*;
    use saturn_rune::editor::{Script, Snapshot};

    fn scripted(b: &mut Buffer, script: &Script, keys: &str) -> Result<()> {
        b.vim.rebind(&Arc::new(script.registry().clone()));
        for key in keys.chars() {
            b.normal(&key.to_string());
            while let Some(intent) = b.vim.intent.take() {
                let (start, end) = intent
                    .range
                    .clone()
                    .map(|r| (r.start, r.end))
                    .unwrap_or_else(|| b.text.range());
                let snapshot = Snapshot {
                    text: b.text.text.clone(),
                    start,
                    end,
                    cursor: b.modal_cursor(),
                    count: intent.count,
                    around: intent.around,
                    ..Default::default()
                };
                let effect = script.run(&intent.call, snapshot)?;
                b.apply_effect(intent, effect)?;
            }
        }
        Ok(())
    }

    #[test]
    fn statement_select_yank_delete_repeat_and_undo_work_on_unsaved_sql() -> Result<()> {
        let script = Script::compile(include_str!("../../../../packages/rune/saturn.sql/editor.rn"))?;
        let mut b = Buffer::new("x.sql".into(), "select 1;", String::new());
        b.text.set_caret(b.text.text.len());
        b.text.insert("\nselect 'å;';\nselect 3;");
        b.go_to(2);
        b.sync();
        scripted(&mut b, &script, "vis")?;
        assert_eq!(b.text.selected(), "select 'å;';");
        scripted(&mut b, &script, "y")?;
        assert_eq!(b.vim.register, "select 'å;';");
        scripted(&mut b, &script, "\"ayis")?;
        assert_eq!(
            b.vim.recorder.shared.read(Some('a')).unwrap().0,
            "select 'å;';"
        );
        scripted(&mut b, &script, "dis")?;
        assert_eq!(b.text.text, "select 1;\n\nselect 3;");
        scripted(&mut b, &script, ".")?;
        assert_eq!(b.text.text, "select 1;\n\n");
        b.normal("u");
        assert_eq!(b.text.text, "select 1;\n\nselect 3;");
        b.normal("u");
        assert_eq!(b.text.text, "select 1;\nselect 'å;';\nselect 3;");
        Ok(())
    }

    #[test]
    fn recorded_counted_rune_object_with_register_is_one_repeatable_edit() -> Result<()> {
        let script = Script::compile(include_str!("../../../../packages/rune/saturn.sql/editor.rn"))?;
        let original = "a;b;c;d;e;f;g;h;";
        let mut b = Buffer::new("x.sql".into(), original, String::new());
        scripted(&mut b, &script, "qa\"b2disq")?;
        assert_eq!(b.text.text, "c;d;e;f;g;h;");
        assert_eq!(b.vim.recorder.shared.read(Some('b')).unwrap().0, "a;b;");
        scripted(&mut b, &script, "2@a")?;
        assert_eq!(b.text.text, "g;h;");
        assert_eq!(b.vim.recorder.shared.read(Some('b')).unwrap().0, "e;f;");
        b.normal("u");
        assert_eq!(b.text.text, "c;d;e;f;g;h;");
        scripted(&mut b, &script, ".")?;
        assert_eq!(b.text.text, "e;f;g;h;");
        b.normal("u");
        b.normal("u");
        assert_eq!(b.text.text, original);
        Ok(())
    }

    #[test]
    fn chord_mappings_replay_edits_and_retain_mode_scope() -> Result<()> {
        let script = Script::compile(
            r#"
            pub fn setup() {
                editor::command("mark","Mark",mark);
                editor::command("flag","Flag",flag);
                editor::command("enter","Enter",enter);
                editor::map("normal","Qx","mark");
                editor::map("visual","Qx","flag");
                editor::map("normal","Qq","enter");
                editor::map("review","Øx","mark");
                editor::map("normal","<leader>sq","mark");
            }
            pub fn mark(ctx) { editor::edit([(0,0,if ctx.count == 2 {"2"} else {"+"})]) }
            pub fn flag(ctx) { editor::edit([(ctx.start,ctx.end,"⚑")]) }
            pub fn enter(ctx) {editor::mode("review")}
        "#,
        )?;
        let mut b = Buffer::new("x".into(), "abc", String::new());
        scripted(&mut b, &script, "qa2Qxq")?;
        assert_eq!(b.text.text, "2abc");
        scripted(&mut b, &script, "2@a")?;
        assert_eq!(b.text.text, "222abc");
        scripted(&mut b, &script, "u.")?;
        assert_eq!(b.text.text, "22abc");
        scripted(&mut b, &script, "uuggvQx")?;
        assert_eq!(b.text.text, "⚑bc");
        assert_eq!(b.vim.mode_name(), "normal");
        scripted(&mut b, &script, "u sqQqØx")?;
        assert_eq!(b.vim.mode_name(), "review");
        assert_eq!(b.text.text, "++abc");
        b.escape();
        scripted(&mut b, &script, "2Q")?;
        assert_eq!(b.vim.continuations(None).len(), 2);
        b.normal("d");
        assert!(b.vim.mapping.is_empty() && b.vim.pending.is_empty());
        assert_eq!(b.vim.count, 0);
        b.normal("Q");
        b.escape();
        assert!(b.vim.mapping.is_empty());
        b.normal("Q");
        b.vim.rebind(&Arc::default());
        assert!(b.vim.mapping.is_empty());
        Ok(())
    }

    #[test]
    fn script_operator_consumes_builtin_motion_and_custom_object() -> Result<()> {
        let script = Script::compile(
            r#"
            pub fn setup() {
                editor::operator("U", replace);
                editor::text_object("t", span);
                editor::motion("J", jump);
                editor::command("enter","Go review",review);
                editor::map("normal","Q","enter");
                editor::map("review","h","enter");
            }
            pub fn replace(ctx) { editor::edit([(ctx.start,ctx.end,"⚡")]) }
            pub fn span(ctx) { (0,3) }
            pub fn jump(ctx) { ctx.cursor + 3 }
            pub fn review(ctx) {editor::mode("review")}
        "#,
        )?;
        let mut b = Buffer::new("a".into(), "one two", String::new());
        scripted(&mut b, &script, "Uit")?;
        assert_eq!(b.text.text, "⚡ two");
        scripted(&mut b, &script, "uUw")?;
        assert_eq!(b.text.text, "⚡two");
        scripted(&mut b, &script, "udJ")?;
        assert_eq!(b.text.text, " two");
        scripted(&mut b, &script, "Q")?;
        assert_eq!(b.vim.mode_name(), "review");
        b.escape();
        assert_eq!(b.vim.mode_name(), "normal");
        Ok(())
    }

    #[test]
    fn registers_counts_and_macro_repeat_keep_a_single_undo_group() {
        let mut b = Buffer::new("file".into(), "a b c d e f g h", String::new());
        for key in ["\"", "a", "2", "d", "2", "w"] {
            b.normal(key);
        }
        assert_eq!(b.text.text, "e f g h");
        assert_eq!(b.vim.recorder.shared.read(Some('a')).unwrap().0, "a b c d ");
        b.normal("u");
        for key in ["q", "a", "d", "w", "q", "2", "@", "a"] {
            b.normal(key);
        }
        assert_eq!(b.text.text, "d e f g h");
        b.normal("u");
        assert_eq!(b.text.text, "b c d e f g h");
        b.normal(".");
        assert_eq!(b.text.text, "c d e f g h");
        for key in ["\"", "a", "P"] {
            b.normal(key);
        }
        assert_eq!(b.text.text, "a b c d c d e f g h");
    }

    #[test]
    fn repeat_insertion_and_grapheme_safe_objects() {
        let mut b = Buffer::new("f".into(), "[e\u{301}👩‍💻] saturn", String::new());
        for key in ["d", "i", "["] {
            b.normal(key);
        }
        assert_eq!(b.text.text, "[] saturn");
        b.normal("i");
        let event = KeyEvent {
            key: Key::Text("å".into()),
            mods: Default::default(),
        };
        b.vim.recorder.push(Stroke::Insert(event.clone()));
        b.text.key(&event, None);
        b.escape();
        assert_eq!(b.text.text, "[å] saturn");
        b.normal(".");
        assert_eq!(b.text.text, "[åå] saturn");
        b.normal("u");
        assert_eq!(b.text.text, "[å] saturn");
    }
}
