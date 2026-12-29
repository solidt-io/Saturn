//! Window-local draft recovery. A per-document lease keeps two windows from
//! overwriting one another. Only Saturn's private state directory is touched.
//! Recovery always needs a human decision, even if the base revision matches.
use super::*;
use anyhow::{Context, Result, ensure};
use saturn_rune::editor::MAX_DOCUMENT;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
    thread::JoinHandle,
};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Header {
    format: u8,
    base: String,
    caret: usize,
}

struct Draft {
    header: Header,
    text: String,
}

impl Draft {
    fn new(b: &Buffer) -> Self {
        Self {
            header: Header {
                format: 1,
                base: b.revision.clone(),
                caret: b.text.focus,
            },
            text: b.text.text.clone(),
        }
    }

    fn from_file(path: &Path) -> Result<Option<Self>> {
        match path.symlink_metadata() {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
            Ok(m) => ensure!(m.is_file(), "Recovery entry must be a regular file"),
        }
        let mut contents = String::new();
        File::open(path)?
            .take((MAX_DOCUMENT + 2048) as u64)
            .read_to_string(&mut contents)?;
        let (header, text) = contents
            .split_once('\n')
            .context("Missing recovery header")?;
        ensure!(header.len() <= 1024, "Invalid recovery header");
        let header: Header = serde_json::from_str(header)?;
        ensure!(
            header.format == 1
                && header.base.len() <= 256
                && text.len() <= MAX_DOCUMENT
                && !text.contains('\0')
                && text.is_char_boundary(header.caret),
            "Damaged editor draft"
        );
        Ok(Some(Self {
            header,
            text: text.to_owned(),
        }))
    }

    fn store(&self, path: &Path) -> Result<()> {
        ensure!(
            self.text.len() <= MAX_DOCUMENT,
            "Draft exceeds the 2 MiB limit"
        );
        let mut file =
            tempfile::NamedTempFile::new_in(path.parent().context("No recovery directory")?)?;
        serde_json::to_writer(&mut file, &self.header)?;
        file.write_all(b"\n")?;
        file.write_all(self.text.as_bytes())?;
        file.as_file().sync_all()?;
        file.persist(path)?;
        Ok(())
    }
}

fn clear(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

pub(super) struct Journal {
    _lease: File,
    path: PathBuf,
    offer: Option<Draft>,
    observed: Option<u64>,
    due: Option<f64>,
    pending: Option<JoinHandle<Result<()>>>,
}

impl Journal {
    pub fn acquire(root: &Path, owner: &SessionKey, cwd: &str, b: &Buffer) -> Result<Self> {
        fs::create_dir_all(root)?;
        ensure!(
            root.symlink_metadata()?.is_dir(),
            "Recovery directory must be local"
        );
        let mut digest = Sha256::new();
        for part in [&owner.0[..], &owner.1, cwd, &b.path] {
            digest.update((part.len() as u64).to_le_bytes());
            digest.update(part.as_bytes());
        }
        let prefix = format!("{:x}", digest.finalize());
        let mut slots: Vec<_> = (0..32)
            .map(|index| {
                let path = root.join(format!("{prefix}-{index}.draft"));
                let modified = path.symlink_metadata().ok().and_then(|m| m.modified().ok());
                (path, modified)
            })
            .collect();
        slots.sort_by_key(|(_, time)| std::cmp::Reverse(*time));
        for (path, _) in slots {
            let lock_path = path.with_extension("lock");
            if let Ok(meta) = lock_path.symlink_metadata() {
                ensure!(meta.is_file(), "Invalid recovery lease");
            }
            let lease = File::options()
                .create(true)
                .truncate(false)
                .read(true)
                .write(true)
                .open(lock_path)?;
            if let Err(error) = lease.try_lock() {
                match error {
                    fs::TryLockError::WouldBlock => continue,
                    fs::TryLockError::Error(e) => return Err(e.into()),
                }
            }
            let mut offer = Draft::from_file(&path)?;
            if offer.as_ref().is_some_and(|d| d.text == b.original) {
                clear(&path)?;
                offer = None;
            }
            return Ok(Self {
                _lease: lease,
                path,
                offer,
                observed: Some(b.doc.version),
                due: None,
                pending: None,
            });
        }
        anyhow::bail!("All draft slots are in use");
    }

    fn finish(&mut self) -> Result<()> {
        if let Some(handle) = self.pending.take() {
            handle
                .join()
                .map_err(|_| anyhow::anyhow!("Recovery worker stopped"))??;
        }
        Ok(())
    }

    fn flush(&mut self, draft: Option<Draft>) -> Result<()> {
        if self.offer.is_some() {
            return Ok(());
        }
        self.due = None;
        self.finish()?;
        if let Some(draft) = draft {
            draft.store(&self.path)
        } else {
            clear(&self.path)
        }
    }
}

impl Drop for Journal {
    fn drop(&mut self) {
        // Release the lease only after the final rename has finished.
        let _ = self.finish();
    }
}

impl Buffer {
    pub(super) fn recovery_pending(&self) -> bool {
        self.journal.as_ref().is_some_and(|j| j.offer.is_some())
    }

    pub(super) fn flush_draft(&mut self, discard: bool) -> Result<()> {
        if self.journal.is_none() || self.recovery_pending() {
            return Ok(());
        }
        let draft = (!discard && self.dirty()).then(|| Draft::new(self));
        let journal = self.journal.as_mut().unwrap();
        journal.observed = Some(self.doc.version);
        journal.flush(draft)
    }

    fn update_draft(&mut self, now: f64, tx: &mut Tx, wake: &Waker) -> Result<()> {
        let version = self.doc.version;
        let Some(journal) = &mut self.journal else {
            return Ok(());
        };
        if journal.offer.is_some() {
            return Ok(());
        }
        if journal
            .pending
            .as_ref()
            .is_some_and(JoinHandle::is_finished)
        {
            journal.finish()?;
        }
        if journal.observed != Some(version) {
            journal.observed = Some(version);
            journal.due = Some(now + 0.35);
            tx.wake_at(now + 0.35);
        }
        if journal.pending.is_some() || !journal.due.is_some_and(|due| now >= due) {
            return Ok(());
        }
        journal.due = None;
        let path = journal.path.clone();
        let wake = wake.clone();
        let draft = self.dirty().then(|| Draft::new(self));
        let handle = std::thread::Builder::new()
            .name("saturn-editor-draft".into())
            .spawn(move || {
                let result = if let Some(draft) = draft {
                    draft.store(&path)
                } else {
                    clear(&path)
                };
                wake();
                result
            })?;
        self.journal.as_mut().unwrap().pending = Some(handle);
        tx.wake_at(now + 0.1);
        Ok(())
    }

    fn recover(&mut self, restore: bool) -> Result<()> {
        let Some(journal) = self.journal.as_mut() else {
            return Ok(());
        };
        let Some(draft) = journal.offer.take() else {
            return Ok(());
        };
        if !restore {
            if let Err(error) = clear(&journal.path) {
                journal.offer = Some(draft);
                return Err(error);
            }
        } else {
            self.text.replace_text(draft.text);
            self.text.set_caret(draft.header.caret);
            self.sync();
        }
        Ok(())
    }
}

pub(super) fn poll(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    let Some(wake) = &s.editor.wake else {
        return false;
    };
    let mut dirty = false;
    for pane in s
        .editor
        .parked
        .values_mut()
        .chain(std::iter::once(&mut s.editor.pane))
    {
        for b in &mut pane.tabs {
            if let Err(error) = b.update_draft(now, tx, wake) {
                pane.error = Some(format!("Draft recovery · {error:#}"));
                dirty = true;
            }
        }
    }
    dirty
}

impl Drop for Pane {
    fn drop(&mut self) {
        for b in &mut self.tabs {
            if let Err(e) = b.flush_draft(false) {
                eprintln!("Could not flush editor draft: {e:#}");
            }
        }
    }
}

fn decide(s: &mut State, tx: &mut Tx, restore: bool) {
    let pane = &mut s.editor.pane;
    if let Some(b) = pane.current_mut()
        && let Err(e) = b.recover(restore)
    {
        pane.error = Some(e.to_string());
    }
    pane.focus(tx);
    tx.request_poll();
}

pub(super) fn dialog(p: &Pane, t: &Appearance) -> Option<El> {
    let b = p.current()?;
    let draft = b.journal.as_ref()?.offer.as_ref()?;
    let msg = if b.revision == draft.header.base {
        "The file on disk is unchanged. Restoring opens the draft as unsaved edits."
    } else {
        "The file changed on disk. Restoring keeps the current file on disk. Save only after reviewing both versions. Undo shows the disk version."
    };
    let cancel = |s: &mut State, tx: &mut Tx| {
        let p = &mut s.editor.pane;
        p.close(p.selected, false, true, tx);
    };
    let choice =
        |key: &str, title: &str| view::button(key, title, t).child(label(title, 12., 600., t.text));
    Some(
        col()
            .key("editor-recovery-shade")
            .pin(Some(0.), Some(0.), Some(0.), Some(0.))
            .center()
            .fill(rune_ui::Color::BLACK.alpha(0.65))
            .child(
                col()
                    .key("editor-recovery")
                    .role("dialog")
                    .label("Recover unsaved edits")
                    .modal_tx(true, cancel)
                    .w(410.)
                    .max_w(p.width.max(260.))
                    .radius(14.)
                    .padding(16.)
                    .gap(10.)
                    .fill(c(t.elevated))
                    .border(1., c(t.border))
                    .child(label("Recover unsaved edits?", 15., 700., t.text))
                    .child(mono(&b.path, 12., t.muted).ellipsis("…"))
                    .child(label(msg, 13., 400., t.muted).wrap())
                    .child(
                        row()
                            .w_full()
                            .flex_wrap()
                            .gap(6.)
                            .child(choice("editor-recovery-later", "Later").on_press(cancel))
                            .child(
                                choice("editor-recovery-discard", "Discard draft")
                                    .on_press(|s: &mut State, tx: &mut Tx| decide(s, tx, false)),
                            )
                            .child(
                                choice("editor-recovery-restore", "Restore draft")
                                    .fill(c(t.selected))
                                    .on_press(|s: &mut State, tx: &mut Tx| decide(s, tx, true)),
                            ),
                    ),
            ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    fn open(root: &Path, id: &str, revision: &str) -> Result<Buffer> {
        let mut b = Buffer::new("x.rs".into(), "original", revision.into());
        b.journal = Some(Journal::acquire(
            root,
            &(id.into(), "session".into()),
            "/work",
            &b,
        )?);
        Ok(b)
    }

    #[test]
    fn recovers_one_window_only_and_undo_reveals_current_disk() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let mut first = open(root, "a", "r1")?;
        first.text.insert("æ👩‍💻");
        first.flush_draft(false)?;
        let mut other = open(root, "a", "r1")?;
        assert!(!other.recovery_pending());
        other.text.insert("other");
        other.flush_draft(false)?;
        drop(first);
        assert!(!open(root, "b", "r1")?.recovery_pending());
        let mut resumed = open(root, "a", "r2")?;
        assert!(resumed.recovery_pending());
        resumed.recover(true)?;
        assert_eq!(resumed.text.text, "æ👩‍💻original");
        assert_eq!(resumed.revision, "r2");
        assert!(resumed.dirty());
        resumed.history_step(false, false);
        assert_eq!(resumed.text.text, "original");
        resumed.flush_draft(false)?;
        drop(resumed);
        assert!(!open(root, "a", "r2")?.recovery_pending());
        drop(other);
        let mut old = open(root, "a", "r2")?;
        old.recover(false)?;
        drop(old);
        assert!(!open(root, "a", "r2")?.recovery_pending());
        Ok(())
    }
}
