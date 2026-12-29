//! Keep the user's text selections, IME composition and undo stacks when
//! another client adds a sketch or edits an unrelated field.
use super::*;
use saturn_design::Conflict;

impl Editor {
    pub(super) fn composing(&self) -> bool {
        self.html.is_composing()
            || self.css.is_composing()
            || self.purposes.values().any(TextEdit::is_composing)
    }

    pub(super) fn matches(&self, doc: &Document) -> bool {
        self.version == doc.version
            && self.html.text == doc.html
            && self.css.text == doc.css
            && self.strokes == doc.strokes
            && self
                .purposes
                .iter()
                .filter(|(_, edit)| !edit.text.is_empty())
                .map(|(key, value)| (key, &value.text))
                .eq(doc.purposes.iter())
    }

    fn set(&mut self, doc: Document) {
        fn set_text(edit: &mut TextEdit, text: String) -> bool {
            if edit.text == text {
                return false;
            }
            let point = |i: usize| text.floor_char_boundary(i.min(text.len()));
            let (anchor, focus) = (point(edit.anchor), point(edit.focus));
            edit.replace_text(text);
            edit.set_selection(anchor, focus);
            true
        }
        self.version = doc.version;
        let html = set_text(&mut self.html, doc.html);
        let css = set_text(&mut self.css, doc.css);
        if html || css {
            self.preview = Preview::parse(&self.html.text, &self.css.text);
        }
        self.strokes = doc.strokes;
        for (key, edit) in &mut self.purposes {
            if !doc.purposes.contains_key(key) && !edit.text.is_empty() {
                set_text(edit, String::new());
            }
        }
        for (key, value) in doc.purposes {
            match self.purposes.get_mut(&key) {
                Some(edit) => {
                    set_text(edit, value);
                }
                None => {
                    self.purposes.insert(key, field(value));
                }
            }
        }
        self.sync_purposes();
    }
}

impl Draft {
    pub(super) fn conflict(&self) -> Option<&Conflict> {
        self.conflict.as_deref()
    }

    fn adopt(&mut self, base: Document, merged: Document) {
        self.base = base;
        self.edit.set(merged);
        self.conflict = None;
        self.dirty = self.proposal.is_some() || !self.edit.matches(&self.base);
    }

    pub(super) fn saved(&mut self, doc: Document) {
        self.proposal = None;
        self.adopt(doc.clone(), doc);
    }

    pub(super) fn update(&mut self, doc: Document) -> bool {
        if self.conflict.is_some() {
            return false;
        }
        if !self.dirty {
            self.saved(doc);
            return true;
        }
        match Document::reconcile(&self.base, &self.edit.document(), &doc) {
            Ok(merged) => {
                self.adopt(doc, merged);
                true
            }
            Err(conflict) => {
                self.conflict = Some(conflict);
                false
            }
        }
    }
}

pub(super) fn resolve(s: &mut State, keep_local: bool) {
    let board = &mut s.design;
    let Some(draft) = board.draft_mut() else {
        return;
    };
    let Some(conflict) = draft.conflict.take() else {
        return;
    };
    match conflict.choose(keep_local) {
        Err(next) => draft.conflict = Some(next),
        Ok((base, doc)) => {
            draft.adopt(base, doc);
            board.error = None;
            // Another writer may have published while these choices were
            // displayed. Confirm the latest base before the next write.
            board.next = 0.;
            refresh(s);
        }
    }
}
