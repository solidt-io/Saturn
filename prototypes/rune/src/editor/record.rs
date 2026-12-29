//! Registers are shared by tabs and linked views of the same session only.
//! Replay is a bounded queue. It pauses for scripted objects and never
//! replays external effects such as opening a connection or executing SQL.
use super::*;
use std::{cell::RefCell, collections::VecDeque, rc::Rc};

const MAX_KEYS: usize = 512;
const MAX_INPUT: usize = 64 * 1024;
const MAX_REGISTERS: usize = 8 * 1024 * 1024;

#[derive(Clone, Debug)]
pub(super) enum Stroke {
    Key(String),
    Insert(KeyEvent),
    Escape,
}

#[derive(Default, Clone)]
struct Sequence {
    strokes: Vec<Stroke>,
    bytes: usize,
}

impl Sequence {
    fn push(&mut self, stroke: &Stroke) {
        self.bytes = self.bytes.saturating_add(match stroke {
            Stroke::Key(s)
            | Stroke::Insert(KeyEvent {
                key: Key::Text(s), ..
            }) => s.len(),
            _ => 1,
        });
        if self.strokes.len() < MAX_KEYS && self.bytes <= MAX_INPUT {
            self.strokes.push(stroke.clone());
        } else {
            // Never play a truncated destructive operation.
            self.bytes = MAX_INPUT + 1;
            self.strokes.clear();
        }
    }
}

#[derive(Default)]
struct Registers {
    text: VecDeque<(char, String, bool)>,
    macros: HashMap<char, Sequence>,
    previous_macro: Option<char>,
}

#[derive(Default, Clone)]
pub(super) struct Shared(Rc<RefCell<Registers>>);

impl Shared {
    pub fn write(&self, named: Option<char>, text: String, lines: bool, yank: bool) {
        let mut registers = self.0.borrow_mut();
        if named == Some('_') || text.len() > MAX_REGISTERS / 3 {
            return;
        }
        let defaults = ['"', if yank { '0' } else { '1' }];
        for name in defaults
            .into_iter()
            .chain(named.filter(|name| !defaults.contains(name)))
        {
            let key = name.to_ascii_lowercase();
            let previous = registers
                .text
                .iter()
                .position(|(id, _, _)| *id == key)
                .and_then(|index| registers.text.remove(index));
            let mut value = String::new();
            if name.is_ascii_uppercase()
                && let Some((_, old, _)) = previous
            {
                value = old;
            }
            if value.len() + text.len() > MAX_REGISTERS / 3 {
                continue;
            }
            value.push_str(&text);
            registers.text.push_front((key, value, lines));
        }
        let mut used = registers
            .text
            .iter()
            .map(|(_, text, _)| text.len())
            .sum::<usize>();
        while used > MAX_REGISTERS
            && let Some((_, evicted, _)) = registers.text.pop_back()
        {
            used -= evicted.len();
        }
    }

    pub fn read(&self, named: Option<char>) -> Option<(String, bool)> {
        let named = named.unwrap_or('"').to_ascii_lowercase();
        self.0
            .borrow()
            .text
            .iter()
            .find(|(id, _, _)| *id == named)
            .map(|(_, value, lines)| (value.clone(), *lines))
    }
}

#[derive(Default)]
pub(super) struct Recorder {
    pub shared: Shared,
    pub named: Option<char>,
    recording: Option<(char, Sequence)>,
    candidate: Sequence,
    repeat: Sequence,
    queue: VecDeque<Stroke>,
    pub started: Option<u64>,
    pub inserting: Option<u64>,
}

impl Recorder {
    pub fn recording(&self) -> Option<char> {
        self.recording.as_ref().map(|(name, _)| *name)
    }

    pub fn begin(&mut self, name: char) {
        if self.started.is_none() && name.is_ascii_lowercase() {
            self.recording = Some((name, Sequence::default()));
        }
    }

    pub fn finish(&mut self) {
        if let Some((name, seq)) = self.recording.take() {
            self.shared.0.borrow_mut().macros.insert(name, seq);
        }
    }

    pub fn push(&mut self, key: Stroke) {
        if self.started.is_some() {
            return;
        }
        self.candidate.push(&key);
        if let Some((_, seq)) = &mut self.recording {
            seq.push(&key);
        }
    }

    pub fn complete(&mut self, changed: bool) {
        let sequence = std::mem::take(&mut self.candidate);
        if changed && self.started.is_none() {
            self.repeat = sequence;
        }
        self.named = None;
        self.inserting = None;
    }

    pub fn play(&mut self, name: Option<char>, count: usize, version: u64) {
        if self.started.is_some() {
            return;
        }
        let mut registers = self.shared.0.borrow_mut();
        let sequence = if let Some(mut name) = name {
            if name == '@' {
                let Some(previous) = registers.previous_macro else {
                    return;
                };
                name = previous;
            }
            registers.previous_macro = Some(name);
            let Some(sequence) = registers.macros.get(&name) else {
                return;
            };
            sequence
        } else {
            &self.repeat
        };
        let count = count.max(1);
        if sequence.strokes.is_empty()
            || count.saturating_mul(sequence.strokes.len()) > MAX_KEYS
            || count.saturating_mul(sequence.bytes) > MAX_INPUT
        {
            return;
        }
        for _ in 0..count {
            self.queue.extend(sequence.strokes.iter().cloned());
        }
        self.started = Some(version);
    }

    pub fn next(&mut self) -> Option<Stroke> {
        let item = self.queue.pop_front();
        if item.is_none() {
            self.started = None
        }
        item
    }

    pub fn abort(&mut self) {
        self.queue.clear();
        self.started = None;
        self.complete(false);
    }
}
