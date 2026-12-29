//! One journal per open buffer. The visible models keep their own selection,
//! focus, scroll and IME state. Only the active view produces document changes.
use std::collections::{HashMap, VecDeque};

use anyhow::{Result, ensure};
use saturn_rune::editor::{Change, validate_edits};

use super::*;

const HISTORY_BYTES: usize = 8 * 1024 * 1024;
const HISTORY_NODES: usize = 512;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Selection(usize, usize);

impl Selection {
    fn of(t: &TextEdit) -> Self {
        Self(t.anchor, t.focus)
    }
}

struct Splice {
    at: usize,
    before: String,
    after: String,
}

impl Splice {
    /// Rune's native edit stamp gives an exact byte splice for typing,
    /// including multi-byte composition commits. Fall back to a minimal
    /// common-prefix/suffix diff for transactions and external replacements.
    fn between(old: &str, edit: &TextEdit, revision: u64) -> Self {
        let new = &edit.text;
        if let Some(last) = edit
            .last_edit()
            .filter(|last| last.prev_rev == revision && last.new_rev == edit.content_revision())
        {
            let at = last.at as usize;
            if let (Some(before), Some(after)) = (
                old.get(at..at + last.removed as usize),
                new.get(at..at + last.inserted as usize),
            ) {
                return Self {
                    at,
                    before: before.into(),
                    after: after.into(),
                };
            }
        }
        let prefix = old
            .bytes()
            .zip(new.bytes())
            .take_while(|(a, b)| a == b)
            .count();
        let at = old.floor_char_boundary(prefix);
        let suffix = old[at..]
            .bytes()
            .rev()
            .zip(new[at..].bytes().rev())
            .take_while(|(a, b)| a == b)
            .count();
        let suffix = old.len() - old.ceil_char_boundary(old.len() - suffix);
        Self {
            at,
            before: old[at..old.len() - suffix].into(),
            after: new[at..new.len() - suffix].into(),
        }
    }

    fn len(&self) -> usize {
        self.before.len() + self.after.len() + std::mem::size_of::<Self>()
    }

    fn apply(&self, source: &mut String, redo: bool) {
        let (old, new) = if redo {
            (&self.before, &self.after)
        } else {
            (&self.after, &self.before)
        };
        debug_assert_eq!(source.get(self.at..self.at + old.len()), Some(old.as_str()));
        source.replace_range(self.at..self.at + old.len(), new);
    }

    fn anchor(&self, pos: usize, right: bool, redo: bool) -> usize {
        let (old, new) = if redo {
            (self.before.len(), self.after.len())
        } else {
            (self.after.len(), self.before.len())
        };
        if pos < self.at || (pos == self.at && !right) {
            pos
        } else if pos >= self.at + old {
            pos - old + new
        } else if right {
            self.at + new
        } else {
            self.at
        }
    }

    fn adjust(&self, marks: &mut Vec<Change>, events: &mut script::Events, redo: bool) {
        for layer in std::iter::once(marks).chain(events.marks.values_mut()) {
            layer.retain_mut(|(start, end, _)| {
                *start = self.anchor(*start, true, redo);
                *end = self.anchor(*end, false, redo);
                *start < *end
            });
        }
    }
}

struct Version {
    id: u64,
    parent: u64,
    edits: Vec<Splice>,
    before: Selection,
    after: Selection,
}

#[derive(Default)]
struct History {
    nodes: VecDeque<Version>,
    preferred: HashMap<u64, u64>,
    next: u64,
    head: u64,
    bytes: usize,
    merging: bool,
}

impl History {
    fn add(&mut self, edit: Splice, before: Selection, after: Selection) {
        self.bytes += edit.len();
        if self.merging
            && let Some(parent) = self.nodes.back_mut()
            && parent.id == self.head
            && parent.edits.len() < HISTORY_NODES
            && self.bytes <= HISTORY_BYTES
        {
            parent.edits.push(edit);
            parent.after = after;
            return;
        }
        self.next += 1;
        self.preferred.insert(self.head, self.next);
        self.nodes.push_back(Version {
            id: self.next,
            parent: self.head,
            edits: vec![edit],
            before,
            after,
        });
        self.head = self.next;
        while self.nodes.len() > HISTORY_NODES || self.bytes > HISTORY_BYTES {
            let Some(old) = self.nodes.pop_front() else {
                break;
            };
            if self.preferred.get(&old.parent) == Some(&old.id) {
                self.preferred.remove(&old.parent);
            }
            self.bytes -= old.edits.iter().map(Splice::len).sum::<usize>();
        }
    }

    fn advance(
        &mut self,
        text: &mut String,
        redo: bool,
        alternate: bool,
        mut adjust: impl FnMut(&Splice),
    ) -> Option<Selection> {
        self.merging = false;
        if !redo {
            let node = self.nodes.iter().find(|n| n.id == self.head)?;
            for edit in node.edits.iter().rev() {
                edit.apply(text, false);
                adjust(edit);
            }
            self.head = node.parent;
            self.preferred.insert(self.head, node.id);
            return Some(node.before);
        }
        let mut children = self.nodes.iter().filter(|n| n.parent == self.head);
        let preferred = *self.preferred.get(&self.head)?;
        let mut node = children.clone().find(|n| n.id == preferred)?;
        if alternate {
            node = children
                .clone()
                .find(|n| n.id > preferred)
                .or_else(|| children.next())?;
        }
        for edit in &node.edits {
            edit.apply(text, true);
            adjust(edit);
        }
        self.head = node.id;
        Some(node.after)
    }
}

pub(super) struct Linked {
    pub text: TextEdit,
    pub vim: Vim,
}

pub(super) struct Document {
    /// Stable throughout view swaps. Each reopen creates a distinct ID.
    pub id: u64,
    pub version: u64,
    shadow: String,
    native_revision: u64,
    last_selection: Selection,
    history: History,
    pub marks: Vec<Change>,
    pub events: script::Events,
    pub other: Option<Linked>,
    pub secondary: bool,
    pub split: f32,
}

impl Document {
    pub fn new(text: &TextEdit) -> Self {
        Self {
            id: text.model_id(),
            version: 0,
            shadow: text.text.clone(),
            native_revision: text.content_revision(),
            last_selection: Selection::of(text),
            history: History::default(),
            marks: Vec::new(),
            events: script::Events::default(),
            other: None,
            secondary: false,
            split: 0.5,
        }
    }
}

impl Buffer {
    pub(super) fn model(&mut self, secondary: bool) -> Option<&mut TextEdit> {
        if secondary == self.doc.secondary {
            Some(&mut self.text)
        } else {
            self.doc.other.as_mut().map(|view| &mut view.text)
        }
    }

    pub(super) fn toggle_split(&mut self) {
        self.sync();
        if self.doc.other.take().is_some() {
            // Keep the focused selection and source when collapsing.
            self.doc.secondary = false;
        } else {
            let mut text = native_text(self.text.text.clone());
            text.set_selection(self.text.anchor, self.text.focus);
            self.doc.other = Some(Linked {
                text,
                vim: self.vim.linked(),
            });
        }
    }

    pub(super) fn activate(&mut self, secondary: bool) {
        if self.doc.secondary == secondary {
            return;
        }
        self.sync();
        if let Some(other) = self.doc.other.as_mut() {
            self.vim.clear_chord();
            std::mem::swap(&mut self.text, &mut other.text);
            std::mem::swap(&mut self.vim, &mut other.vim);
            self.doc.secondary = secondary;
            self.doc.history.merging = false;
            self.doc.native_revision = self.text.content_revision();
            self.doc.last_selection = Selection::of(&self.text);
        }
    }

    pub(super) fn group(&mut self, merging: bool) {
        self.doc.history.merging = merging;
    }

    pub(super) fn sync(&mut self) -> bool {
        let doc = &mut self.doc;
        let selection = Selection::of(&self.text);
        let before = std::mem::replace(&mut doc.last_selection, selection);
        let revision = std::mem::replace(&mut doc.native_revision, self.text.content_revision());
        if revision == doc.native_revision || doc.shadow == self.text.text {
            if before != selection {
                doc.history.merging = false;
            }
            return false;
        }
        let edit = Splice::between(&doc.shadow, &self.text, revision);
        edit.apply(&mut doc.shadow, true);
        debug_assert_eq!(doc.shadow, self.text.text);
        edit.adjust(&mut doc.marks, &mut doc.events, true);
        doc.history.merging |= self
            .vim
            .recorder
            .started
            .is_some_and(|base| base < doc.version);
        doc.history.add(edit, before, selection);
        doc.version += 1;
        if let Some(other) = doc.other.as_mut() {
            other.text.amend_text(doc.shadow.clone());
            other.vim.cancel_pending();
        }
        true
    }

    pub(super) fn history_step(&mut self, redo: bool, alternate: bool) {
        self.sync();
        let doc = &mut self.doc;
        if let Some(selection) = doc
            .history
            .advance(&mut doc.shadow, redo, alternate, |edit| {
                edit.adjust(&mut doc.marks, &mut doc.events, redo)
            })
        {
            self.text.replace_text(doc.shadow.clone());
            self.text.set_selection(selection.0, selection.1);
            doc.last_selection = selection;
            doc.native_revision = self.text.content_revision();
            if let Some(other) = doc.other.as_mut() {
                other.text.amend_text(doc.shadow.clone());
                other.vim.cancel_pending();
            }
            doc.version += 1;
        }
    }

    pub(super) fn transaction(&mut self, version: u64, changes: &[Change]) -> Result<()> {
        self.sync();
        ensure!(
            version == self.doc.version,
            "File changed before edits arrived"
        );
        ensure!(!self.composing(), "Finish text composition before editing");
        validate_edits(&self.text.text, changes)?;
        self.group(false);
        self.text.undo_group(|t| {
            for (a, b, content) in changes.iter().rev() {
                t.set_selection(*a, *b);
                t.insert(content);
            }
        });
        self.sync();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn buffer() -> Buffer {
        Buffer::new("one".into(), "a🎛️b\nsecond", String::new())
    }

    #[test]
    fn split_follows_document_while_cursors_and_history_stay_independent() {
        let mut b = buffer();
        b.toggle_split();
        b.activate(true);
        b.go_to(2);
        b.sync();
        b.activate(false);
        b.text.insert("æ");
        b.sync();
        assert_eq!(b.text.focus, 2);
        b.activate(true);
        assert_eq!(b.text.focus, b.text.line_range(1).start);
        assert_eq!(b.text.text, "æa🎛️b\nsecond");
        b.history_step(false, false);
        b.activate(false);
        assert_eq!(b.text.text, b.original);
        b.history_step(true, false);
        b.toggle_split();
        assert_eq!(b.text.text, "æa🎛️b\nsecond");
    }

    #[test]
    fn preedit_stays_private_and_commit_is_one_undoable_change() {
        use rune_ui::Ime;
        let mut b = buffer();
        b.toggle_split();
        b.text.ime(&Ime::Preedit("か".into(), None, vec![]));
        assert!(b.text.is_composing());
        assert!(!b.sync());
        assert!(b.transaction(0, &[(0, 0, "x".into())]).is_err());
        assert_eq!(b.doc.other.as_ref().unwrap().text.text, b.original);
        b.text.ime(&Ime::Commit("かな".into()));
        assert!(b.sync());
        assert_eq!(b.doc.version, 1);
        assert!(b.text.text.starts_with("かな"));
        b.activate(true);
        assert!(b.text.text.starts_with("かな"));
        b.history_step(false, false);
        assert_eq!(b.text.text, b.original);
    }

    #[test]
    fn moving_between_typing_bursts_starts_a_new_undo_group() {
        let mut b = buffer();
        for ch in ["a", "b"] {
            b.text.insert(ch);
            assert!(b.sync());
            b.group(true);
        }
        let first = b.text.text.clone();
        b.text.set_caret(0);
        b.sync();
        b.text.insert("!");
        b.sync();
        b.history_step(false, false);
        assert_eq!(b.text.text, first);
        b.history_step(false, false);
        assert_eq!(b.text.text, b.original);
    }

    #[test]
    fn linked_large_document_records_a_small_native_splice() {
        let limit = saturn_rune::editor::MAX_DOCUMENT;
        let mut b = Buffer::new("big".into(), &"🪐\n".repeat((limit - 4) / 5), String::new());
        b.toggle_split();
        b.text.set_caret(b.text.text.len());
        b.text.insert("ø");
        assert!(b.sync());
        assert!(b.doc.history.bytes < 256);
        b.activate(true);
        assert!(b.text.text.ends_with('ø'));
        b.history_step(false, false);
        assert_eq!(b.text.text, b.original);
    }

    #[test]
    fn undo_after_an_edit_preserves_both_future_branches() {
        let mut b = buffer();
        b.text.insert("first");
        b.sync();
        b.history_step(false, false);
        b.text.insert("alternate");
        b.sync();
        b.history_step(false, false);
        b.history_step(true, true);
        assert!(b.text.text.starts_with("first"));
        b.history_step(false, false);
        b.history_step(true, true);
        assert!(b.text.text.starts_with("alternate"));
    }

    #[test]
    fn bounds_checked_transactions_and_marks_follow_edits() {
        let mut b = buffer();
        let base = b.original.clone();
        let p = base.find("second").unwrap();
        let event = saturn_rune::editor::Call::Opened;
        b.doc
            .events
            .marks
            .insert(event.clone(), vec![(p, p + 6, "note".into())]);
        b.doc.marks.push((p, p + 6, "accent".into()));
        let invalid = [(0, 1, "Æ".into()), (2, 3, "x".into())];
        assert!(b.transaction(0, &invalid).is_err());
        assert_eq!(b.text.text, base);
        let edits = [(0, 1, "Æ".into()), (p - 1, p, "!".into())];
        b.transaction(0, &edits).unwrap();
        assert_eq!(b.text.text, "Æ🎛️b!second");
        assert_eq!(b.doc.marks, vec![(p + 1, p + 7, "accent".into())]);
        assert_eq!(
            b.doc.events.marks[&event],
            vec![(p + 1, p + 7, "note".into())]
        );
        assert!(b.transaction(0, &edits).is_err());
        b.history_step(false, false);
        assert_eq!(b.text.text, base);
        assert_eq!(b.doc.marks, vec![(p, p + 6, "accent".into())]);
        assert_eq!(b.doc.events.marks[&event], vec![(p, p + 6, "note".into())]);
        b.history_step(true, false);
        assert_eq!(
            b.doc.events.marks[&event],
            vec![(p + 1, p + 7, "note".into())]
        );
    }
}
