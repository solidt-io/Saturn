//! Reload through the owning daemon, preserving an undo path to the exact
//! local edits. Changing the comparison revision always needs a user decision
//! if both sides changed.
use super::*;

#[derive(Default)]
pub(crate) struct DiskState {
    pub queued: bool,
    pub read_only: bool,
    conditional: bool,
    due: f64,
    compared: Option<String>,
    pub unavailable: Option<String>,
}

impl DiskState {
    pub fn warning(&self) -> Option<&'static str> {
        if self.unavailable.is_some() {
            Some("File unavailable. Your buffer stays open. Check the original file before saving.")
        } else if self.compared.is_some() && self.read_only {
            Some("Read-only file changed on disk. Compare before reloading your edits.")
        } else if self.compared.is_some() {
            Some("File changed on disk. Compare it with your edits before saving.")
        } else if self.read_only {
            Some("Read-only file. Edits stay in your buffer until write access is restored.")
        } else {
            None
        }
    }

    pub fn accepted(&mut self) {
        self.compared = None;
        self.unavailable = None;
    }

    pub fn metadata(&mut self, value: &Value) {
        if let Some(read_only) = value["readOnly"].as_bool() {
            self.read_only = read_only;
            self.conditional = true;
        }
    }
}

pub(super) struct Disk {
    pub document: u64,
    pub version: u64,
    pub text: String,
    pub revision: String,
    pub crlf: bool,
}

impl Disk {
    fn read(b: &Buffer, result: Value) -> Result<Self> {
        let (raw, revision) = file_text(&result)?;
        let revision = revision.to_owned();
        let crlf = raw.contains("\r\n") && !raw.replace("\r\n", "").contains('\n');
        Ok(Self {
            document: b.doc.id,
            version: b.doc.version,
            revision,
            crlf,
            text: if crlf {
                raw.replace("\r\n", "\n")
            } else {
                raw.to_owned()
            },
        })
    }

    fn apply(self, b: &mut Buffer, keep: bool) -> Result<()> {
        b.sync();
        ensure!(
            b.doc.id == self.document && b.doc.version == self.version,
            "The buffer changed while comparing"
        );
        ensure!(!b.composing(), "Finish text composition before reloading");
        if !keep && self.text != b.text.text {
            let at = self.text.floor_char_boundary(b.text.focus);
            b.group(false);
            b.text.replace_text(self.text.clone());
            b.text.set_caret(at);
            b.sync();
            b.vim.cancel_pending();
        }
        b.original = self.text;
        b.revision = self.revision;
        b.crlf = self.crlf;
        b.disk.accepted();
        b.flush_draft(false)
    }

    pub fn first_difference(&self, b: &Buffer) -> String {
        let mut disk = self.text.split('\n');
        let mut current = b.text.text.split('\n');
        let mut line = 0;
        loop {
            line += 1;
            let (left, right) = (disk.next(), current.next());
            if left.is_none() && right.is_none() {
                return "The current text matches the disk contents.".into();
            }
            if left != right {
                let show = |s: Option<&str>| s.unwrap_or("∅").chars().take(100).collect::<String>();
                return format!(
                    "First change on line {line}\nDisk    {}\nBuffer  {}",
                    show(left),
                    show(right)
                );
            }
        }
    }
}

pub(super) fn request_reload(s: &mut State, tx: &mut Tx) -> Result<()> {
    let pane = &mut s.editor.pane;
    ensure!(!pane.busy, "Wait for the previous editor request");
    let b = pane.current_mut().context("Open a file")?;
    b.sync();
    let id = b.doc.id;
    let path = b.path.clone();
    pane.busy = true;
    pane.error = None;
    request(
        s,
        "editor.read",
        json!({"path":path}),
        tx,
        move |pane, response, live, tx| {
            pane.busy = false;
            if !live {
                return;
            }
            let result = (|| -> Result<()> {
                let Some(b) = pane.current_mut().filter(|b| b.doc.id == id) else {
                    return Ok(());
                };
                let value = response.map_err(|error| {
                    b.disk.unavailable = Some(error.clone());
                    anyhow::Error::msg(error)
                })?;
                b.sync();
                b.disk.metadata(&value);
                let disk = Disk::read(b, value)?;
                b.disk.unavailable = None;
                b.disk.compared = (b.revision != disk.revision).then(|| disk.revision.clone());
                if b.dirty() && b.text.text != disk.text {
                    pane.language.dialog = Some(Dialog::Reload(disk));
                    tx.focus("editor-server-cancel", false);
                } else {
                    disk.apply(b, false)?;
                    pane.focus(tx);
                }
                Ok(())
            })();
            if let Err(e) = result {
                pane.error = Some(format!("{e:#}"));
            }
            tx.request_poll();
        },
    );
    Ok(())
}

pub(super) fn resolve(s: &mut State, tx: &mut Tx, keep: bool) -> Result<()> {
    let pane = &mut s.editor.pane;
    if let Some(Dialog::Reload(disk)) = pane.language.dialog.take() {
        disk.apply(pane.current_mut().context("Target file closed")?, keep)?;
        pane.focus(tx);
        tx.request_poll();
    }
    Ok(())
}

const CHECK_INTERVAL: f64 = 4.;

impl DiskState {
    pub fn recheck_on_focus(&mut self) {
        self.due = 0.;
    }
}

fn can_check(b: &Buffer) -> bool {
    !b.recovery_pending() && !b.composing() && !b.vim.awaiting
}

fn reconcile(b: &mut Buffer, result: Value, checked: &str) -> Result<()> {
    b.sync();
    b.disk.metadata(&result);
    b.disk.unavailable = None;
    if result["unchanged"].as_bool() == Some(true) {
        ensure!(
            result["revision"].as_str() == Some(checked),
            "Invalid disk revision"
        );
        if checked == b.revision {
            b.disk.compared = None;
        }
        return Ok(());
    }
    let disk = Disk::read(b, result)?;
    if disk.revision == b.revision {
        b.disk.compared = None;
        return Ok(());
    }
    if b.dirty() && b.text.text != disk.text {
        // Keep only the compared revision. The explicit Compare dialog
        // always fetches a fresh copy. We never cache a second 2 MiB file.
        b.disk.compared = Some(disk.revision);
        return Ok(());
    }
    disk.apply(b, false)
}

/// One conditional request at a time for the visible file or an explicitly
/// invalidated document. Old daemons that lack conditional reads are checked
/// only on user actions. Never fetch the current checkout through another host.
pub(crate) fn check_files(s: &mut State, now: f64, tx: &mut Tx) {
    if s.editor.owner.is_none() {
        return;
    }
    if std::mem::take(&mut s.editor.pane.refresh_tree) {
        files::refresh(s, tx);
    }
    let visible = s.page.is_empty()
        && !s.ui.home
        && !s.sample
        && crate::view::panel_keys(s)
            .iter()
            .any(|key| key == saturn_client::panes::EDITOR);
    let pane = &mut s.editor.pane;
    if pane.busy || pane.checking || pane.discard.is_some() || pane.language.modal() {
        return;
    }
    let selected = pane.selected;
    let index = pane
        .tabs
        .iter()
        .position(|b| b.disk.queued && can_check(b))
        .unwrap_or(selected);
    let Some(b) = pane.tabs.get_mut(index) else {
        return;
    };
    if !can_check(b) {
        return;
    }
    if !b.disk.queued && (!visible || !b.disk.conditional) {
        return;
    }
    if !b.disk.queued && b.disk.due > now {
        tx.wake_at(b.disk.due);
        return;
    }
    pane.checking = true;
    b.disk.queued = false;
    b.disk.due = now + CHECK_INTERVAL;
    let id = b.doc.id;
    let base = b.revision.clone();
    let checked = b.disk.compared.clone().unwrap_or_else(|| base.clone());
    let params = json!({"path":b.path,"revision":checked});
    request(
        s,
        "editor.read",
        params,
        tx,
        move |pane, response, _, tx| {
            pane.checking = false;
            tx.request_poll();
            let defer = pane.busy || pane.discard.is_some() || pane.language.modal();
            let Some(b) = pane.tabs.iter_mut().find(|b| b.doc.id == id) else {
                return;
            };
            if defer || b.revision != base || b.disk.queued || !can_check(b) {
                b.disk.queued = true;
                return;
            }
            let previous_warning = b.disk.warning();
            let result = response
                .map_err(anyhow::Error::msg)
                .and_then(|value| reconcile(b, value, &checked));
            if let Err(e) = result {
                b.disk.unavailable = Some(format!("{e:#}").chars().take(360).collect());
            }
            if pane.error.as_deref() == Some(CHECKING_DISK)
                || (previous_warning.is_some()
                    && pane.error.as_deref() == previous_warning
                    && previous_warning != b.disk.warning())
            {
                pane.error = None;
            }
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn external_reload_is_undoable_and_never_replaces_a_dirty_split() -> Result<()> {
        let mut b = Buffer::new("x".into(), "before", "r1".into());
        b.toggle_split();
        reconcile(
            &mut b,
            json!({"text":"first","revision":"r2","readOnly":false}),
            "r1",
        )?;
        assert_eq!(b.text.text, "first");
        assert_eq!(b.doc.other.as_ref().unwrap().text.text, "first");
        assert!(!b.dirty() && b.disk.warning().is_none());
        b.activate(true);
        b.history_step(false, false);
        assert!(b.dirty());
        assert_eq!(b.text.text, "before");
        reconcile(
            &mut b,
            json!({"text":"second","revision":"r3","readOnly":false}),
            "r2",
        )?;
        assert_eq!((b.revision.as_str(), b.original.as_str()), ("r2", "first"));
        assert_eq!(b.text.text, "before");
        assert_eq!(b.doc.other.as_ref().unwrap().text.text, "before");
        assert_eq!(b.disk.compared.as_deref(), Some("r3"));
        reconcile(
            &mut b,
            json!({"revision":"r3","unchanged":true,"readOnly":true}),
            "r3",
        )?;
        assert!(b.disk.read_only && b.disk.warning().unwrap().contains("Read-only"));
        assert!(reconcile(&mut b, json!({"revision":"wrong","unchanged":true}), "r3").is_err());
        let next = Disk::read(&b, json!({"text":"second","revision":"r3"}))?;
        next.apply(&mut b, true)?;
        assert_eq!((b.revision.as_str(), b.original.as_str()), ("r3", "second"));
        assert!(b.dirty() && b.disk.compared.is_none());
        assert_eq!(b.text.text, "before");
        reconcile(
            &mut b,
            json!({"revision":"r3","unchanged":true,"readOnly":false}),
            "r3",
        )?;
        assert!(b.disk.warning().is_none());
        Ok(())
    }

    #[test]
    fn session_refresh_only_invalidates_the_requested_owner_and_path() {
        let mut s = State::from_options(crate::Options {
            bundled: true,
            ..Default::default()
        });
        let mut tx = Tx::default();
        s.drain(&mut tx);
        let (machine, id) = s.editor.owner.clone().unwrap();
        let other = s
            .sessions
            .iter()
            .find(|row| row.id != id)
            .unwrap()
            .id
            .clone();
        let current = s.editor.pane.current().unwrap().path.clone();
        let sample = s.editor.pane.sample.as_mut().unwrap();
        sample
            .call(
                "editor.save",
                &json!({"path":current,"text":"agent","revision":"1"}),
            )
            .unwrap();
        refresh(&mut s, "another-host", &id, &[], &mut tx);
        refresh(&mut s, &machine, &id, &["other".into()], &mut tx);
        assert!(!s.editor.pane.current().unwrap().disk.queued);
        s.open(&other, &mut tx);
        refresh(&mut s, &machine, &id, &[current], &mut tx);
        let parked = &s.editor.parked[&(machine.clone(), id.clone())];
        assert!(parked.current().unwrap().disk.queued);
        assert!(!s.editor.pane.current().unwrap().disk.queued);
        check_files(&mut s, 1., &mut tx);
        assert_ne!(s.editor.pane.current().unwrap().text.text, "agent");
        s.open(&id, &mut tx);
        check_files(&mut s, 2., &mut tx);
        assert_eq!(s.editor.pane.current().unwrap().text.text, "agent");
        let b = s.editor.pane.current_mut().unwrap();
        b.text.insert("dirty");
        b.disk.unavailable = Some("gone".into());
        save(&mut s, false, &mut tx);
        assert!(
            s.editor
                .pane
                .error
                .as_deref()
                .is_some_and(|e| e.contains("unavailable"))
        );
        let sample = s.editor.pane.sample.as_mut().unwrap();
        let read = sample
            .call("editor.read", &json!({"path":".gitignore"}))
            .unwrap();
        assert_eq!(read["text"], "agent");
    }

    #[test]
    fn comparing_a_changed_file_keeps_both_versions_and_the_newline_format() -> Result<()> {
        let mut b = Buffer::new("x".into(), "before", "r1".into());
        b.text.insert("mine ");
        b.sync();
        let response = json!({"text":"theirs\r\n","revision":"r2"});
        let disk = Disk::read(&b, response.clone())?;
        assert!(disk.first_difference(&b).contains("theirs"));
        b.text.insert("new ");
        assert!(disk.apply(&mut b, false).is_err());
        let disk = Disk::read(&b, response)?;
        disk.apply(&mut b, false)?;
        assert_eq!(b.serialized(), "theirs\r\n");
        assert!(!b.dirty());
        b.history_step(false, false);
        assert_eq!(b.text.text, "mine new before");
        assert_eq!(b.revision, "r2");
        assert!(b.dirty());
        Ok(())
    }
}
