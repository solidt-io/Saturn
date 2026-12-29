//! Incremental parsing off the frame thread. A response belongs to a concrete
//! document revision. A stale parse cannot reintroduce deleted diagnostics.
use super::*;
use anyhow::{Context, Result};
use std::{
    ops::{ControlFlow, Range},
    sync::mpsc::{self, Receiver, SyncSender},
    time::{Duration, Instant},
};
use tree_sitter::{InputEdit, Language, ParseOptions, Parser, Point, Tree};

#[derive(Clone, Debug)]
pub(super) struct Issue {
    pub span: Range<usize>,
    pub message: String,
    pub error: bool,
    pub raw: Option<Value>,
}

pub(super) struct Symbol {
    pub title: String,
    pub at: usize,
}

pub(super) struct Index {
    pub version: u64,
    pub symbols: Vec<Symbol>,
    pub issues: Vec<Issue>,
    tree: Tree,
}

fn function(kind: &str) -> bool {
    matches!(
        kind,
        "function_item"
            | "function_declaration"
            | "function_definition"
            | "method_definition"
            | "method_declaration"
            | "arrow_function"
            | "function_expression"
    )
}
fn class(kind: &str) -> bool {
    matches!(
        kind,
        "struct_item"
            | "enum_item"
            | "trait_item"
            | "impl_item"
            | "mod_item"
            | "class_declaration"
            | "class_definition"
            | "struct_specifier"
            | "type_declaration"
            | "interface_declaration"
            | "type_alias_declaration"
    )
}

impl Index {
    fn new(version: u64, text: &str, tree: Tree) -> Self {
        let mut symbols = vec![];
        let mut issues = vec![];
        let mut at = tree.walk();
        'visit: loop {
            let item = at.node();
            let kind = item.kind();
            if (function(kind)
                || class(kind)
                || matches!(
                    kind,
                    "const_item"
                        | "type_item"
                        | "function_signature_item"
                        | "create_table"
                        | "create_view"
                        | "statement"
                        | "lexical_declaration"
                        | "variable_declaration"
                ))
                && symbols.len() < 1024
            {
                let name = item.child_by_field_name("name").unwrap_or(item);
                if let Some(raw) = text.get(name.byte_range()).and_then(|s| s.lines().next()) {
                    let title = raw.trim().chars().take(100).collect();
                    symbols.push(Symbol {
                        title,
                        at: name.start_byte(),
                    });
                }
            }
            if (item.is_error() || item.is_missing()) && issues.len() < 128 {
                let span = item.byte_range();
                if let Some(raw) = text.get(span.clone()) {
                    let message = if item.is_missing() {
                        format!("Missing {kind}")
                    } else {
                        format!(
                            "Unexpected {}",
                            raw.chars().take(48).collect::<String>().trim()
                        )
                    };
                    issues.push(Issue {
                        span,
                        message,
                        error: true,
                        raw: None,
                    });
                }
            }
            if at.goto_first_child() {
                continue;
            }
            while !at.goto_next_sibling() {
                if !at.goto_parent() {
                    break 'visit;
                }
            }
        }
        drop(at);
        Self {
            version,
            symbols,
            issues,
            tree,
        }
    }

    pub fn object(
        &self,
        cursor: usize,
        key: &str,
        count: usize,
        around: bool,
    ) -> Option<Range<usize>> {
        let mut node = self
            .tree
            .root_node()
            .named_descendant_for_byte_range(cursor, cursor)?;
        let mut remaining = count.max(1);
        loop {
            let matches = match key {
                "f" => function(node.kind()),
                "c" => class(node.kind()),
                "n" => true,
                _ => return None,
            };
            if matches {
                remaining -= 1;
                if remaining == 0 {
                    if around {
                        return Some(node.byte_range());
                    }
                    return Some(
                        node.child_by_field_name("body")
                            .unwrap_or(node)
                            .byte_range(),
                    );
                }
            }
            node = node.parent()?;
        }
    }

    pub fn identifier(&self, range: Range<usize>) -> bool {
        self.tree
            .root_node()
            .named_descendant_for_byte_range(range.start, range.end)
            .is_some_and(|node| {
                node.byte_range() == range
                    && (node.kind().ends_with("identifier")
                        || matches!(node.kind(), "field_name" | "property_name" | "type_name"))
            })
    }
}

fn language(path: &str) -> Option<Language> {
    let ext = path.rsplit_once('.')?.1;
    let lang = match ext {
        "rs" => tree_sitter_rust::LANGUAGE,
        "c" | "h" => tree_sitter_c::LANGUAGE,
        "py" | "pyi" => tree_sitter_python::LANGUAGE,
        "js" | "jsx" | "mjs" | "cjs" => tree_sitter_javascript::LANGUAGE,
        "ts" | "mts" | "cts" => tree_sitter_typescript::LANGUAGE_TYPESCRIPT,
        "tsx" => tree_sitter_typescript::LANGUAGE_TSX,
        "json" => tree_sitter_json::LANGUAGE,
        "go" => tree_sitter_go::LANGUAGE,
        "sql" => tree_sitter_sequel::LANGUAGE,
        _ => return None,
    };
    Some(lang.into())
}

fn point(source: &str, at: usize) -> Point {
    let prefix = &source[..at];
    Point {
        row: prefix.bytes().filter(|c| *c == b'\n').count(),
        column: at - prefix.rfind('\n').map_or(0, |i| i + 1),
    }
}

fn changed(old: &str, new: &str) -> InputEdit {
    let start_byte = old.floor_char_boundary(
        old.bytes()
            .zip(new.bytes())
            .take_while(|(a, b)| a == b)
            .count(),
    );
    let suffix = old[start_byte..]
        .bytes()
        .rev()
        .zip(new[start_byte..].bytes().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let old_end_byte = old.ceil_char_boundary(old.len() - suffix);
    let new_end_byte = new.len() - (old.len() - old_end_byte);
    InputEdit {
        start_byte,
        old_end_byte,
        new_end_byte,
        start_position: point(old, start_byte),
        old_end_position: point(old, old_end_byte),
        new_end_position: point(new, new_end_byte),
    }
}

struct Job {
    id: u64,
    version: u64,
    language: Language,
    text: String,
}

#[derive(Default)]
struct Analyzer {
    parser: Parser,
    last: Option<(u64, String, Tree)>,
}

impl Analyzer {
    fn parse(&mut self, job: Job) -> Result<Index> {
        self.parser.set_language(&job.language)?;
        let previous = self.last.take().and_then(|(id, text, mut tree)| {
            if id != job.id {
                return None;
            }
            tree.edit(&changed(&text, &job.text));
            Some(tree)
        });
        let start = Instant::now();
        let mut progress = |_: &tree_sitter::ParseState| {
            if start.elapsed() > Duration::from_millis(650) {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        };
        let options = ParseOptions::new().progress_callback(&mut progress);
        let source = job.text.as_bytes();
        let tree = self.parser.parse_with_options(
            &mut |offset, _| source.get(offset..).unwrap_or_default(),
            previous.as_ref(),
            Some(options),
        );
        if tree.is_none() {
            self.parser.reset();
        }
        let tree = tree.context("Syntax analysis exceeded its time budget")?;
        let index = Index::new(job.version, &job.text, tree.clone());
        self.last = Some((job.id, job.text, tree));
        Ok(index)
    }
}

pub(super) struct Host {
    tx: SyncSender<Job>,
    rx: Receiver<(u64, u64, Result<Index>)>,
    observed: Option<(u64, u64)>,
    due: Option<f64>,
}

impl Host {
    pub fn new(wake: Waker) -> Result<Self> {
        let (tx, requests) = mpsc::sync_channel::<Job>(1);
        let (responses, rx) = mpsc::sync_channel(2);
        std::thread::Builder::new()
            .name("saturn-syntax".into())
            .spawn(move || {
                let mut analyzer = Analyzer::default();
                while let Ok(job) = requests.recv() {
                    let target = (job.id, job.version, analyzer.parse(job));
                    if responses.send(target).is_err() {
                        break;
                    }
                    wake()
                }
            })?;
        Ok(Self {
            tx,
            rx,
            observed: None,
            due: None,
        })
    }
}

impl Buffer {
    pub(super) fn syntax(&self) -> Option<&Index> {
        self.syntax
            .as_ref()
            .filter(|index| index.version == self.doc.version)
    }
}

pub(super) fn poll(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    let Some(host) = &mut s.editor.syntax else {
        return false;
    };
    let pane = &mut s.editor.pane;
    let mut dirty = false;
    while let Ok((id, version, result)) = host.rx.try_recv() {
        if let Some(b) = pane.current_mut()
            && b.doc.id == id
            && b.doc.version == version
        {
            match result {
                Ok(index) => b.syntax = Some(index),
                Err(e) => pane.error = Some(e.to_string()),
            }
            dirty = true;
        }
    }
    let Some(b) = pane.current() else {
        return dirty;
    };
    let active = Some((b.doc.id, b.doc.version));
    if host.observed != active {
        host.observed = active;
        host.due = None;
        if b.syntax().is_none() && language(&b.path).is_some() {
            host.due = Some(now + 0.12);
            tx.wake_at(now + 0.12);
        }
    }
    if host.due.is_some_and(|due| now >= due)
        && let Some(language) = language(&b.path)
    {
        host.due = None;
        if b.text.text.len() <= saturn_rune::editor::MAX_DOCUMENT
            && host
                .tx
                .try_send(Job {
                    id: b.doc.id,
                    version: b.doc.version,
                    language,
                    text: b.text.text.clone(),
                })
                .is_err()
        {
            host.due = Some(now + 0.1);
            tx.wake_at(now + 0.1);
        }
    }
    dirty
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn incremental_tree_preserves_unicode_ranges_and_reports_broken_syntax() -> Result<()> {
        let mut analyzer = Analyzer::default();
        let parse = |text: &str, version| Job {
            id: 1,
            version,
            language: language("x.rs").unwrap(),
            text: text.to_owned(),
        };
        let bad = analyzer.parse(parse("fn dårligt( {", 1))?;
        assert!(!bad.issues.is_empty());
        let source = "fn øvelse() {\n let æble = 1;\n}";
        let good = analyzer.parse(parse(source, 2))?;
        assert!(good.issues.is_empty());
        let pos = source.find("æble").unwrap();
        assert_eq!(&source[good.object(pos, "f", 1, true).unwrap()], source);
        assert!(good.identifier(pos..pos + "æble".len()));
        assert_eq!(good.symbols[0].title, "øvelse");
        Ok(())
    }

    #[test]
    fn every_shipped_grammar_can_be_loaded() -> Result<()> {
        let mut analyzer = Analyzer::default();
        for (i, path) in [
            "a.ts", "a.tsx", "a.js", "a.py", "a.sql", "a.rs", "a.c", "a.go", "a.json",
        ]
        .iter()
        .enumerate()
        {
            analyzer.parse(Job {
                id: i as u64,
                version: 0,
                language: language(path).unwrap(),
                text: String::new(),
            })?;
        }
        Ok(())
    }
}
