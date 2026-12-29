//! Lifecycle subscriptions are read-only and debounced. Send one background
//! snapshot at a time so typing and explicit commands remain responsive.
//! Inactive documents keep anchored marks but never consume a worker slot.
use super::*;
use saturn_rune::editor::Change;
use std::collections::BTreeMap;

#[derive(Default)]
pub(crate) struct Events {
    pub marks: BTreeMap<Call, Vec<Change>>,
    opened: bool,
    changed: Option<u64>,
    cursor: Option<Stamp>,
    saved: Option<u64>,
}

impl Events {
    /// Only a successful editor.save acknowledgement for matching text can
    /// enqueue this event. Reload, undo and draft recovery are not saves.
    pub fn saved(&mut self, version: u64) {
        self.saved = Some(version);
    }

    fn next(&self, registry: &Registry, stamp: Stamp) -> Option<Call> {
        if registry.opened && !self.opened {
            return Some(Call::Opened);
        }
        if registry.saved && self.saved == Some(stamp.version) {
            return Some(Call::Saved);
        }
        if registry.changed && self.changed != Some(stamp.version) {
            return Some(Call::Changed);
        }
        if registry.cursor && self.cursor != Some(stamp.event_key(&Call::Cursor)) {
            return Some(Call::Cursor);
        }
        None
    }

    pub(super) fn received(&mut self, call: &Call, stamp: Stamp) {
        match call {
            Call::Opened => self.opened = true,
            Call::Saved => self.saved = None,
            Call::Changed => self.changed = Some(stamp.version),
            Call::Cursor => self.cursor = Some(stamp.event_key(call)),
            _ => return,
        }
        // A no-op or failed update drops only the matching decoration layer.
        self.marks.remove(call);
    }
}

impl Stamp {
    pub(super) fn event_key(mut self, call: &Call) -> Self {
        self.input_revision = 0;
        if *call != Call::Cursor {
            self.model = 0;
            self.anchor = 0;
            self.focus = 0;
        }
        self
    }
}

#[derive(Default)]
pub(super) struct Scheduler {
    delayed: Option<(Stamp, Call, f64)>,
    running: Option<(Stamp, Call)>,
}

impl Scheduler {
    pub(super) fn finish(&mut self, stamp: Stamp, call: &Call) {
        if let Some((sent, event)) = self.running.as_ref()
            && *sent == stamp
            && call == event
        {
            self.running = None;
        }
    }

    fn ready(&mut self, now: f64, tx: &mut Tx, stamp: Stamp, call: &Call) -> bool {
        let key = stamp.event_key(call);
        if let Some((previous, event, due)) = self.delayed.as_ref()
            && *previous == key
            && event == call
        {
            return now >= *due;
        }
        // File events are discrete. Coalesce only sustained edit/caret traffic.
        if matches!(call, Call::Opened | Call::Saved) {
            return true;
        }
        let due = now + 0.12;
        self.delayed = Some((key, call.clone(), due));
        tx.wake_at(due);
        false
    }
}

impl Host {
    pub(super) fn observe(&mut self, b: &mut Buffer, now: f64, tx: &mut Tx) -> Result<()> {
        let r = &self.registry;
        if !(r.opened || r.saved || r.changed || r.cursor)
            || self.events.running.is_some()
            || b.vim.awaiting
            || b.recovery_pending()
            || b.composing()
            || b.text.text.len() > MAX_DOCUMENT
        {
            return Ok(());
        }
        b.sync();
        let stamp = Stamp::new(self.generation, b);
        let Some(call) = b.doc.events.next(r, stamp) else {
            self.events.delayed = None;
            return Ok(());
        };
        if !self.events.ready(now, tx, stamp, &call) {
            return Ok(());
        }
        self.events.delayed = None;
        self.submit(b, Intent::new(call.clone()))?;
        self.events.running = Some((stamp, call));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor;

    #[test]
    fn cursor_coalesces_events_and_rejects_replaced_selections() {
        let mut b = Buffer::new("x".into(), "abcdef".into(), String::new());
        let registry = Registry {
            opened: true,
            cursor: true,
            changed: true,
            saved: true,
            ..Default::default()
        };
        let mut events = Events::default();
        let initial = Stamp::new(1, &b);
        for call in [Call::Opened, Call::Changed, Call::Cursor] {
            assert_eq!(events.next(&registry, initial), Some(call.clone()));
            events.received(&call, initial);
        }
        assert!(events.next(&registry, initial).is_none());
        let mut tx = Tx::default();
        let mut s = Scheduler::default();
        b.text.set_caret(2);
        let cursor = Stamp::new(1, &b);
        assert_eq!(events.next(&registry, cursor), Some(Call::Cursor));
        assert!(!s.ready(1., &mut tx, cursor, &Call::Cursor));
        b.text.set_selection(1, 3);
        let selected = Stamp::new(1, &b);
        assert!(!s.ready(1.11, &mut tx, selected, &Call::Cursor));
        assert!(!s.ready(1.13, &mut tx, selected, &Call::Cursor));
        assert!(s.ready(1.25, &mut tx, selected, &Call::Cursor));
        assert!(!cursor.accepts(1, &b, &Call::Cursor));
        assert!(cursor.accepts(1, &b, &Call::Changed));
        events.received(&Call::Cursor, selected);
        b.vim.supersede();
        assert!(events.next(&registry, Stamp::new(1, &b)).is_none());
        events.saved(b.doc.version);
        assert_eq!(events.next(&registry, selected), Some(Call::Saved));
        b.text.insert("é");
        b.sync();
        assert!(!selected.accepts(1, &b, &Call::Saved));
        assert_eq!(
            events.next(&registry, Stamp::new(1, &b)),
            Some(Call::Changed)
        );
        b.toggle_split();
        let old_model = Stamp::new(1, &b);
        b.activate(true);
        assert!(!old_model.accepts(1, &b, &Call::Cursor));
        assert!(old_model.accepts(1, &b, &Call::Changed));
    }

    #[test]
    fn real_script_observes_open_change_selection_and_successful_save() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("editor.rn");
        std::fs::write(
            &path,
            r#"
          pub fn setup() {
            editor::on_open(opened);
            editor::on_change(changed);
            editor::on_save(saved);
            editor::on_cursor(cursor);
          }
          pub fn opened(ctx) {editor::decorate([(0,1,"note")])}
          pub fn changed(ctx) {editor::decorate([(1,2,"accent")])}
          pub fn saved(ctx) {editor::decorate([(2,3,"note")])}
          pub fn cursor(ctx) {editor::decorate([(ctx.start,ctx.end,"error")])}
        "#,
        )?;
        let mut s = State::from_options(crate::Options {
            bundled: true,
            ..Default::default()
        });
        let mut tx = Tx::default();
        s.drain(&mut tx);
        let (wake, ready) = mpsc::channel();
        s.editor.scripts = Some(Host::new(
            Some(path),
            Arc::new(move || {
                let _ = wake.send(());
            }),
            vec![],
        )?);
        let mut now = 0.;
        let mut dispatch = |s: &mut State, tx: &mut Tx, until: fn(&Buffer) -> bool| -> Result<()> {
            let start = Instant::now();
            loop {
                now += 0.2;
                tick(s, now, tx);
                if until(s.editor.pane.current().unwrap()) {
                    return Ok(());
                }
                ensure!(
                    start.elapsed() < Duration::from_secs(5),
                    "Observer stalled. {:?} {:?}",
                    s.editor.pane.error,
                    s.editor.scripts.as_ref().unwrap().diagnostic
                );
                let _ = ready.recv_timeout(Duration::from_millis(5));
            }
        };
        dispatch(&mut s, &mut tx, |b| b.doc.events.marks.len() == 3)?;
        let b = s.editor.pane.current_mut().unwrap();
        assert!(!b.doc.events.marks.contains_key(&Call::Saved));
        b.text.set_selection(1, 4);
        dispatch(&mut s, &mut tx, |b| {
            b.doc.events.marks[&Call::Cursor][0] == (1, 4, "error".into())
        })?;
        let b = s.editor.pane.current_mut().unwrap();
        b.text.set_caret(0);
        b.text.insert("new");
        b.sync();
        assert_eq!(b.doc.events.marks[&Call::Opened][0].0, 3);
        assert_eq!(b.doc.events.marks[&Call::Changed][0].0, 4);
        dispatch(&mut s, &mut tx, |b| {
            b.doc.events.marks[&Call::Changed][0].0 == 1
        })?;
        assert!(
            !s.editor
                .pane
                .current()
                .unwrap()
                .doc
                .events
                .marks
                .contains_key(&Call::Saved)
        );
        editor::save(&mut s, false, &mut tx);
        dispatch(&mut s, &mut tx, |b| {
            b.doc.events.marks.contains_key(&Call::Saved)
        })?;
        let b = s.editor.pane.current().unwrap();
        assert_eq!(b.doc.events.marks.len(), 4);
        assert_eq!(b.doc.events.marks[&Call::Saved][0], (2, 3, "note".into()));
        assert!(!b.dirty() && !b.vim.awaiting);
        Ok(())
    }
}
