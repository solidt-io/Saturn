//! Prepare complete files under Saturn's data root before taking the write lock.
//! Readers see the new rows only after *all* files and search data are installed.
//! Nothing is published by a preview, a bad source row, or an aborted write.
use std::fs;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use anyhow::{Context, ensure};
use rusqlite::TransactionBehavior;
use saturn_base::images::ImageStore;
use saturn_base::protocol::{ChatItem, Project, Session};
use saturn_tools::settle;
use tempfile::TempDir;

use super::{Core, R, carry_key};
use crate::db::Store;

struct Pending {
    session: Session,
    document: PathBuf,
    conversation_start: usize,
}

pub(super) struct Batch {
    temp: TempDir,
    pub images: ImageStore,
    pending: Vec<Pending>,
}

impl Batch {
    pub fn new(data: &Path) -> R<Self> {
        fs::create_dir_all(data)?;
        let temp = tempfile::Builder::new()
            .prefix(".import-")
            .tempdir_in(data)?;
        let images = ImageStore::new(temp.path().join("images"));
        fs::create_dir_all(temp.path().join("imported/t3"))?;
        fs::create_dir(temp.path().join("chats"))?;
        Ok(Self {
            temp,
            images,
            pending: vec![],
        })
    }

    pub fn prepare(
        &mut self,
        mut session: Session,
        project: &Project,
        items: &[ChatItem],
        conversation: &str,
        data: &Path,
    ) -> R<()> {
        let id = session
            .id
            .strip_prefix("t3-")
            .context("missing import identifier")?;
        let document =
            Path::new("imported/t3").join(format!("{}-{id}.md", settle::slug(&session.title)));
        let at = session.settled_at.unwrap_or(session.last_activity);
        let text = settle::imported_markdown(&session, project, at, conversation);
        let conversation_start = text
            .strip_suffix('\n')
            .and_then(|s| s.strip_suffix(conversation))
            .context("Missing imported conversation")?
            .len();
        fs::write(self.temp.path().join(&document), text)?;
        if session.ref_.is_none() {
            let path = self
                .temp
                .path()
                .join("chats")
                .join(format!("{}.json", session.id));
            use std::io::Write;
            let mut file = std::io::BufWriter::new(fs::File::create(path)?);
            serde_json::to_writer(&mut file, items)?;
            file.flush()?;
        }
        if session.settled_at.is_some() {
            session.summary_path = Some(data.join(&document).to_string_lossy().into_owned());
        }
        self.pending.push(Pending {
            session,
            document,
            conversation_start,
        });
        Ok(())
    }

    pub fn commit(self, core: &Core, projects: &[Project]) -> R<()> {
        if self.pending.is_empty() {
            return Ok(());
        }
        let data = &core.paths.data;
        {
            let mut db = core.store.conn();
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            for project in projects {
                ensure!(
                    !tx.prepare_cached("select 1 from projects where id = ?")?
                        .exists([&project.id])?,
                    "The project changed during import"
                );
                Store::write_project(&tx, project)?;
            }
            for Pending {
                session,
                document,
                conversation_start,
            } in &self.pending
            {
                ensure!(
                    tx.prepare_cached("select 1 from projects where id = ?")?
                        .exists([&session.project_id])?,
                    "The project was removed during import"
                );
                ensure!(
                    !tx.prepare_cached("select 1 from sessions where id = ?")?
                        .exists([&session.id])?,
                    "The session changed during import"
                );
                Store::write_session(&tx, session)?;
                let text = fs::read_to_string(self.temp.path().join(document))?;
                let conversation = text
                    .get(*conversation_start..)
                    .context("Missing imported conversation")?;
                Store::write_index(&tx, session, conversation)?;
                if session.ref_.is_none() {
                    tx.execute(
                        "insert into kv (key, value) values (?, ?)",
                        [
                            carry_key(&session.id),
                            data.join(document).to_string_lossy().into_owned(),
                        ],
                    )?;
                }
            }

            // A hard link adds a whole file or fails. It never follows or replaces
            // an existing destination, and lets us identify our own writes on rollback.
            let mut installed = Installed::default();
            for dir in ["chats", "imported/t3", "images"] {
                let staged = self.temp.path().join(dir);
                if staged.is_dir() {
                    installed.publish(data, dir, &staged)?;
                }
            }
            tx.commit()?;
            installed.files.clear();
        }
        for project in projects {
            core.emit("project.changed", project);
        }
        for pending in self.pending {
            core.emit("session.changed", &pending.session);
        }
        Ok(())
    }
}

#[derive(Default)]
struct Installed {
    files: Vec<(PathBuf, PathBuf)>,
}

impl Installed {
    fn publish(&mut self, data: &Path, dir: &str, staged: &Path) -> R<()> {
        let mut dest = data.to_owned();
        for part in Path::new(dir) {
            dest.push(part);
            match fs::DirBuilder::new().mode(0o700).create(&dest) {
                Ok(()) => (),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    ensure!(
                        fs::symlink_metadata(&dest)?.is_dir(),
                        "Not a private directory: {}",
                        dest.display()
                    );
                }
                Err(e) => return Err(e.into()),
            }
        }
        for entry in fs::read_dir(staged)? {
            let entry = entry?;
            let src = entry.path();
            let path = dest.join(entry.file_name());
            fs::set_permissions(&src, std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
            match fs::hard_link(&src, &path) {
                Ok(()) => self.files.push((src, path)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    // A shared image or identical residue after a process crash is reusable.
                    // Refuse to overwrite any local edits, even in an unreferenced file.
                    ensure!(
                        identical(&src, &path),
                        "Will not replace an existing file: {}",
                        path.display()
                    );
                }
                Err(e) => {
                    return Err(e).with_context(|| format!("Cannot install {}", path.display()));
                }
            }
        }
        Ok(())
    }
}

fn identical(src: &Path, dest: &Path) -> bool {
    use std::io::Read;
    let compare = || -> std::io::Result<bool> {
        let existing = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(dest)?;
        let meta = existing.metadata()?;
        if !meta.is_file() || meta.len() != fs::metadata(src)?.len() {
            return Ok(false);
        }
        let mut bytes = vec![];
        existing.take(meta.len() + 1).read_to_end(&mut bytes)?;
        Ok(bytes == fs::read(src)?)
    };
    compare().unwrap_or(false)
}

impl Drop for Installed {
    fn drop(&mut self) {
        for (src, dest) in self.files.iter().rev() {
            if let (Ok(a), Ok(b)) = (fs::metadata(src), fs::symlink_metadata(dest))
                && a.dev() == b.dev()
                && a.ino() == b.ino()
            {
                let _ = fs::remove_file(dest);
            }
        }
    }
}
