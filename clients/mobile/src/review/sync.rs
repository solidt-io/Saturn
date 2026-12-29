//! While the tablet is showing a live canvas, use a conditional read.
//! A foreground save, project switch, unsubmitted note or new gesture
//! takes precedence over a delayed poll.
use super::*;

impl Sheet {
    pub(super) fn synchronize(&mut self, doc: Document) {
        if doc.version <= self.base.version || self.editing.is_some() || self.pending.is_some() {
            return;
        }
        match Document::reconcile(&self.base, &self.doc, &doc) {
            Ok(merged) => self.adopt(doc, merged),
            Err(conflict) => {
                self.pending = Some(conflict);
                self.conflict = true;
            }
        }
    }

    fn adopt(&mut self, base: Document, doc: Document) {
        if self.doc.html != doc.html || self.doc.css != doc.css {
            self.preview = Preview::parse(&doc.html, &doc.css);
        }
        self.base = base;
        self.doc = doc;
        self.conflict = false;
    }

    pub fn resolve(&mut self, keep_local: bool) {
        let Some(conflict) = self.pending.take() else {
            return;
        };
        match conflict.choose(keep_local) {
            Ok((base, doc)) => self.adopt(base, doc),
            Err(next) => self.pending = Some(next),
        }
    }
}

impl Review {
    fn accepts_poll(&self) -> bool {
        self.item == Item::Live
            && !self.busy
            && self.pen.is_empty()
            && self.confirm.is_none()
            && self
                .sheet
                .as_ref()
                .is_some_and(|sheet| sheet.editing.is_none() && !sheet.conflict)
    }
}

impl State {
    pub fn poll_review(&mut self, now: f64, tx: &mut Tx) -> bool {
        if self.page != Page::Review || self.hidden || self.offline {
            self.review.sync = None;
            self.review.next = None;
            return false;
        }
        if self.review.owner != self.machine {
            self.review.stash();
            self.review.sync = None;
            self.page = Page::Sessions;
            return true;
        }
        if !self
            .current()
            .is_some_and(|state| state.connection == Connection::Ready)
        {
            self.review.sync = None;
            self.review.next = None;
            return false;
        }
        if !self.review.accepts_poll() || self.review.sync.is_some() {
            return false;
        }
        let due = self.review.next.get_or_insert(now + 3.);
        if *due > now {
            tx.wake_at(*due);
            return false;
        }
        let Some(machine) = self.machine.clone() else {
            return false;
        };
        let (Some(client), Some(jobs)) = (self.owner(&machine), &self.jobs) else {
            return false;
        };
        let Some(sheet) = self.review.sheet.as_ref() else {
            return false;
        };
        let version = sheet.base.version;
        let params = json!({"projectId":self.review.project,"version":version});
        let ticket = Uuid::new_v4();
        self.review.sync = Some(ticket);
        self.review.next = None;
        let target = machine.clone();
        jobs.run(
            async move {
                let doc: Option<Document> = get(&client, &machine, "design.read", params).await?;
                if let Some(value) = &doc {
                    validate(value)?;
                }
                Ok(doc)
            },
            move |s, result: ClientResult<Option<Document>>| {
                let board = &mut s.review;
                if board.sync != Some(ticket) {
                    return;
                }
                board.sync = None;
                if s.page != Page::Review
                    || s.machine.as_ref() != Some(&target)
                    || s.hidden
                    || s.offline
                    || !board.accepts_poll()
                {
                    return;
                }
                let Some(sheet) = board
                    .sheet
                    .as_mut()
                    .filter(|sheet| sheet.base.version == version)
                else {
                    return;
                };
                match result {
                    Ok(doc) => {
                        board.sync_error = None;
                        if let Some(doc) = doc {
                            sheet.synchronize(doc);
                        }
                    }
                    Err(error) => board.sync_error = Some(error.to_string()),
                }
            },
        );
        false
    }
}
