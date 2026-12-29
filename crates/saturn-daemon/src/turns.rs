//! Per-turn working tree deltas. Only dirty files need an in-memory baseline.
//! Clean files come from the original commit, even if HEAD moved during the turn.
use crate::core::Core;
use anyhow::{Result, ensure};
use saturn_base::protocol::{ChatItem, Session};
use saturn_chat::log::ChatEvent;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::Path,
    process::Command,
    sync::Mutex,
    time::Instant,
};

#[derive(Default)]
pub struct Turns(Mutex<HashMap<String, Pending>>);
struct Pending {
    start: Instant,
    plan: bool,
    reply: Option<String>,
    busy: bool,
    before: Option<Snapshot>,
}
struct Snapshot {
    cwd: String,
    head: String,
    dirty: BTreeMap<String, Option<Vec<u8>>>,
    excluded: BTreeSet<String>,
}
fn names(cwd: &str, head: &str) -> Result<BTreeSet<String>> {
    let mut paths = BTreeSet::new();
    for args in [
        vec![
            "diff",
            "--relative",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
            "--name-only",
            "-z",
            head,
            "--",
            ".",
        ],
        vec![
            "ls-files",
            "--others",
            "--exclude-standard",
            "-z",
            "--",
            ".",
        ],
    ] {
        for name in crate::changes::git(cwd, &args)?.split_terminator('\0') {
            ensure!(paths.len() < 500, "Too many working tree changes");
            paths.insert(name.to_string());
        }
    }
    Ok(paths)
}
fn read(cwd: &str, name: &str) -> Result<Option<Vec<u8>>> {
    use std::io::Read;
    // Workspace previews are on demand. Turn history is automatic and
    // persistent, so keep common credential files out of those records.
    for part in Path::new(name).components() {
        let std::path::Component::Normal(part) = part else {
            anyhow::bail!("Invalid path")
        };
        let lower = part.to_string_lossy().to_lowercase();
        ensure!(
            !matches!(
                lower.as_str(),
                ".git"
                    | ".ssh"
                    | ".aws"
                    | ".npmrc"
                    | ".netrc"
                    | "id_rsa"
                    | "id_ed25519"
                    | "credentials.json"
                    | "auth.json"
            ) && !lower.starts_with(".env")
                && !lower.ends_with(".pem")
                && !lower.ends_with(".key"),
            "Skipped private file"
        );
    }
    let root = Path::new(cwd).canonicalize()?;
    let path = root.join(name);
    if !path.try_exists()? {
        return Ok(None);
    }
    ensure!(
        path.symlink_metadata()?.is_file() && path.canonicalize()?.starts_with(&root),
        "Unsupported path"
    );
    let mut data = Vec::new();
    std::fs::File::open(path)?
        .take(262145)
        .read_to_end(&mut data)?;
    ensure!(
        data.len() <= 262144 && !data.contains(&0) && std::str::from_utf8(&data).is_ok(),
        "Binary or large file"
    );
    Ok(Some(data))
}
impl Snapshot {
    fn capture(cwd: &str) -> Result<Self> {
        let head = match crate::changes::git(cwd, &["rev-parse", "--verify", "HEAD"]) {
            Ok(id) => id.trim().to_owned(),
            Err(_) => {
                // In an unborn repository Git recognizes the empty tree without
                // writing an object or touching the index.
                crate::changes::git(cwd, &["hash-object", "-t", "tree", "--stdin"])?
                    .trim()
                    .to_owned()
            }
        };
        let mut dirty = BTreeMap::new();
        let mut excluded = BTreeSet::new();
        let mut bytes = 0;
        for path in names(cwd, &head)? {
            let Ok(data) = read(cwd, &path) else {
                excluded.insert(path);
                continue;
            };
            bytes += data.as_ref().map_or(0, Vec::len);
            ensure!(bytes <= 8 * 1024 * 1024, "Working tree too large");
            dirty.insert(path, data);
        }
        Ok(Self {
            cwd: cwd.into(),
            head,
            dirty,
            excluded,
        })
    }
    fn diff(mut self) -> Result<Value> {
        let mut paths = names(&self.cwd, &self.head)?;
        paths.extend(self.dirty.keys().cloned());
        let dir = tempfile::tempdir()?;
        let mut files = Vec::new();
        let mut size = 0;
        let mut skipped = 0;
        for path in paths {
            if self.excluded.contains(&path) {
                skipped += 1;
                continue;
            }
            let Ok(after) = read(&self.cwd, &path) else {
                skipped += 1;
                continue;
            };
            let before = if let Some(value) = self.dirty.remove(&path) {
                value
            } else {
                let spec = format!("{}:./{}", self.head, path);
                if crate::changes::git(&self.cwd, &["cat-file", "-e", &spec]).is_ok() {
                    let Ok(text) = crate::changes::git(&self.cwd, &["cat-file", "blob", &spec])
                    else {
                        skipped += 1;
                        continue;
                    };
                    if text.contains('\0') {
                        skipped += 1;
                        continue;
                    }
                    Some(text.into_bytes())
                } else {
                    None
                }
            };
            if before == after {
                continue;
            }
            if size >= 512 * 1024 || files.len() >= 100 {
                skipped += 1;
                continue;
            }
            std::fs::write(
                dir.path().join("before"),
                before.as_deref().unwrap_or_default(),
            )?;
            std::fs::write(
                dir.path().join("after"),
                after.as_deref().unwrap_or_default(),
            )?;
            let result = Command::new("git")
                .current_dir(dir.path())
                .args([
                    "diff",
                    "--no-index",
                    "--no-ext-diff",
                    "--no-textconv",
                    "--no-color",
                    "--",
                    "before",
                    "after",
                ])
                .output()?;
            ensure!(
                matches!(result.status.code(), Some(0 | 1)),
                "Unable to compare files"
            );
            let body = String::from_utf8_lossy(&result.stdout);
            let patch = body
                .find("\n@@ ")
                .map(|i| body[i + 1..].strip_suffix('\n').unwrap_or(&body[i + 1..]))
                .unwrap_or("");
            let added = patch.lines().filter(|l| l.starts_with('+')).count();
            let removed = patch.lines().filter(|l| l.starts_with('-')).count();
            size += patch.len();
            files.push(json!({"before":before.as_deref().map(fingerprint),"after":after.as_deref().map(fingerprint),"path":path,"added":added,"removed":removed,"patch":patch,"created":before.is_none(),"deleted":after.is_none()}));
        }
        Ok(json!({"total":files.len(),"files":files,"skipped":skipped}))
    }
}
impl Turns {
    pub fn begin(&self, s: &Session, plan: bool) {
        let before = Snapshot::capture(&s.cwd).ok();
        self.0.lock().unwrap().insert(
            s.id.clone(),
            Pending {
                start: Instant::now(),
                plan,
                reply: None,
                busy: false,
                before,
            },
        );
    }
    pub fn cancel(&self, id: &str) {
        self.0.lock().unwrap().remove(id);
    }
    pub fn observe(&self, c: &Core, event: &ChatEvent) {
        let sid = event.session_id();
        let pending = {
            let mut active = self.0.lock().unwrap();
            let Some(turn) = active.get_mut(sid) else {
                return;
            };
            match event {
                ChatEvent::Item {
                    item: ChatItem::Assistant { id, .. },
                    ..
                } => {
                    turn.reply = Some(id.clone());
                    return;
                }
                ChatEvent::Status { busy: true, .. } => {
                    turn.busy = true;
                    return;
                }
                ChatEvent::Status { busy: false, .. } if turn.busy => active.remove(sid).unwrap(),
                _ => return,
            }
        };
        let Some(reply) = pending.reply else { return };
        let ms = pending.start.elapsed().as_millis() as u64;
        let changes = pending.before.and_then(|snapshot| snapshot.diff().ok());
        let key = format!("turns:{sid}");
        let mut records = history(c, sid);
        records.retain(|v| v["id"] != reply);
        records.push(json!({"id":reply,"plan":pending.plan,"ms":ms,"changes":changes}));
        let mut size = 0;
        for entry in records.iter_mut().rev() {
            size += entry["changes"].to_string().len();
            if size > 4 * 1024 * 1024 {
                entry["changes"] = Value::Null;
            }
        }
        if records.len() > 200 {
            records.drain(..records.len() - 200);
        }
        c.store.set(&key, &json!(records).to_string());
    }
}
pub fn history(c: &Core, id: &str) -> Vec<Value> {
    c.store
        .get(&format!("turns:{id}"))
        .and_then(|v| serde_json::from_str(&v).ok())
        .unwrap_or_default()
}

fn fingerprint(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(bytes))
}

#[derive(serde::Deserialize, Clone)]
pub struct Restore {
    pub id: String,
    message: String,
    path: String,
    redo: bool,
}

// Apply only the stored hunk, to an isolated scratch file. Never pass a
// client-provided patch to Git or write through a symlink.
pub fn restore(c: &Core, a: Restore) -> Result<Value> {
    use std::io::Write;
    let s = c.session(&a.id)?;
    ensure!(
        !s.archived && !c.chat.busy(&a.id) && s.access != saturn_base::protocol::Access::Readonly,
        "Open an idle, writable chat first"
    );
    let records = history(c, &a.id);
    let record = records
        .iter()
        .find(|r| r["id"] == a.message)
        .ok_or_else(|| anyhow::anyhow!("Turn unavailable"))?;
    let file = record["changes"]["files"]
        .as_array()
        .and_then(|files| files.iter().find(|f| f["path"] == a.path))
        .ok_or_else(|| anyhow::anyhow!("Change unavailable"))?;
    let (from, to) = if a.redo {
        ("before", "after")
    } else {
        ("after", "before")
    };
    ensure!(
        file.get(from).is_some()
            && file.get(to).is_some()
            && !file["deleted"].as_bool().unwrap_or(true),
        "This change cannot be restored"
    );
    let root = Path::new(&s.cwd).canonicalize()?;
    ensure!(
        Path::new(&a.path)
            .components()
            .all(|v| matches!(v,std::path::Component::Normal(n) if n!=".git")),
        "Invalid change path"
    );
    let path = root.join(&a.path);
    ensure!(
        path.parent().unwrap().canonicalize()? == path.parent().unwrap(),
        "Folder moved since this turn"
    );
    let current = read(&s.cwd, &a.path)?;
    ensure!(
        json!(current.as_deref().map(fingerprint)) == file[from],
        "File changed since this turn. Your newer edits were kept."
    );
    let dir = tempfile::tempdir()?;
    let scratch = dir.path().join("content");
    std::fs::write(&scratch, current.as_deref().unwrap_or_default())?;
    let patch = file["patch"].as_str().unwrap_or_default();
    if !patch.is_empty() {
        let mut command = Command::new("git");
        command
            .current_dir(dir.path())
            .args(["apply", "--no-index", "--whitespace=nowarn"]);
        if !a.redo {
            command.arg("--reverse");
        }
        std::fs::write(
            dir.path().join("edit.patch"),
            format!("--- a/content\n+++ b/content\n{patch}\n"),
        )?;
        ensure!(
            command.arg("edit.patch").output()?.status.success(),
            "Could not apply the recorded change"
        );
    }
    let bytes = std::fs::read(scratch)?;
    if file[to].is_null() {
        ensure!(
            bytes.is_empty() && file["created"] == true && !a.redo,
            "Invalid file removal"
        );
        ensure!(
            crate::changes::git(
                &s.cwd,
                &[
                    "ls-files",
                    "--others",
                    "--exclude-standard",
                    "-z",
                    "--",
                    &a.path
                ]
            )? == format!("{}\0", a.path),
            "File is now tracked or ignored. Kept it."
        );
        ensure!(
            read(&s.cwd, &a.path)? == current,
            "File changed during restore"
        );
        std::fs::remove_file(path)?;
    } else {
        ensure!(
            file[to] == fingerprint(&bytes),
            "Original contents could not be verified"
        );
        if let Some(original) = current {
            crate::editor::access(
                &s.cwd,
                crate::editor::FileRequest {
                    session_id: a.id,
                    path: a.path,
                    text: Some(String::from_utf8(bytes)?),
                    revision: Some(fingerprint(&original)),
                },
                true,
            )?;
        } else {
            let mut tmp = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
            tmp.write_all(&bytes)?;
            tmp.persist_noclobber(path)?;
        }
    }
    Ok(json!(true))
}

pub fn save_plan(s: &Session, filename: &str, text: &str) -> Result<Value> {
    use std::io::Write;
    ensure!(
        !s.archived && s.access != saturn_base::protocol::Access::Readonly,
        "Open a writable chat first"
    );
    let stem = filename.strip_suffix(".md").unwrap_or("");
    ensure!(
        !stem.is_empty()
            && stem.len() <= 240
            && stem.chars().all(|ch| ch.is_alphanumeric() || ch == '-'),
        "Invalid plan filename"
    );
    ensure!(
        !text.trim().is_empty() && text.len() <= 512 * 1024,
        "Empty or oversized plan"
    );
    let dir = Path::new(&s.cwd).canonicalize()?;
    let mut tmp = tempfile::NamedTempFile::new_in(&dir)?;
    tmp.write_all(text.as_bytes())?;
    tmp.persist_noclobber(dir.join(filename))
        .map_err(|e| e.error)?;
    Ok(json!(filename))
}

#[derive(serde::Deserialize)]
pub struct Rewind {
    id: String,
    messages: Vec<String>,
    #[serde(default)]
    redo: bool,
    #[serde(default, rename = "branchBefore")]
    branch_before: Option<String>,
}

// Optional combined operation. Keep the chat lock through both changes
// even when the requesting client disconnects. Older callers get the
// original count response and retain the independent redo operation.
pub fn rewind(c: &Core, request: Rewind, guard: &tokio::sync::MutexGuard<'_, ()>) -> Result<Value> {
    let Rewind { id, messages, redo, branch_before } = request;
    let Some(prompt) = branch_before else {
        return rewind_files(c, id, messages, redo);
    };
    let s = c.session(&id)?;
    ensure!(
        !redo && !s.archived && s.driver.is_some() && s.parent_id.is_none()
            && s.view == saturn_base::protocol::SessionView::Chat
            && s.access != saturn_base::protocol::Access::Readonly,
        "Choose a writable main chat"
    );
    let chat = c.chat.cached(&id).ok_or_else(|| anyhow::anyhow!("Open the conversation first"))?;
    let records = history(c, &id);
    ensure!(
        chat.ready && !chat.busy && chat.approvals.is_empty()
            && saturn_base::checkpoint::before(&chat.items, records.iter(), &prompt)
                .is_some_and(|range| range.messages == messages),
        "The selected turns changed. Review them again."
    );
    let count = rewind_files(c, id.clone(), messages.clone(), false)?;
    match c.branch_chat_locked(&id, &prompt, true, guard) {
        Ok(branch) => Ok(json!({"restored":count,"session":branch})),
        Err(failure) => {
            if let Err(rollback) = rewind_files(c, id, messages, true) {
                anyhow::bail!("Could not branch ({failure}) or restore all files ({rollback}). Review this workspace before retrying.");
            }
            Err(failure)
        }
    }
}

// A range must still be the suffix that was shown at confirmation time.
// Validate the entire revision chain before applying the first change.
fn rewind_files(c: &Core, id: String, messages: Vec<String>, redo: bool) -> Result<Value> {
    let s = c.session(&id)?;
    let records = history(c, &id);
    ensure!(
        !messages.is_empty() && messages.len() <= records.len(),
        "No saved checkpoint"
    );
    let range = &records[records.len() - messages.len()..];
    let chat = c
        .chat
        .cached(&id)
        .ok_or_else(|| anyhow::anyhow!("Open the conversation first"))?;
    ensure!(
        !chat.busy
            && chat.approvals.is_empty()
            && chat.items.last().map(ChatItem::id) == messages.last().map(String::as_str),
        "Conversation changed. Review the latest turn first."
    );
    let mut ops = Vec::new();
    for (record, message) in range.iter().zip(messages) {
        let changes = &record["changes"];
        ensure!(
            record["id"] == message && changes["skipped"] == 0,
            "Incomplete or stale checkpoint"
        );
        let files = changes["files"]
            .as_array()
            .ok_or_else(|| anyhow::anyhow!("Missing file history"))?;
        for file in files {
            ensure!(
                file["deleted"] == false
                    && file.get("before").is_some()
                    && file.get("after").is_some(),
                "Unsupported file change"
            );
            let path = file["path"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("Missing path"))?
                .to_owned();
            ops.push((
                Restore {
                    id: id.clone(),
                    message: message.clone(),
                    path,
                    redo,
                },
                file,
            ));
        }
    }
    ensure!(
        !ops.is_empty() && ops.len() <= 200,
        "Select a range with 1 to 200 file changes"
    );
    if !redo {
        ops.reverse();
    }
    let mut hashes = HashMap::new();
    let (from, to) = if redo {
        ("before", "after")
    } else {
        ("after", "before")
    };
    for (op, file) in &ops {
        if !hashes.contains_key(&op.path) {
            hashes.insert(
                op.path.clone(),
                json!(read(&s.cwd, &op.path)?.as_deref().map(fingerprint)),
            );
        }
        ensure!(
            hashes[&op.path] == file[from],
            "{} changed outside the selected turns. No changes applied.",
            op.path
        );
        hashes.insert(op.path.clone(), file[to].clone());
    }
    for (i, (op, _)) in ops.iter().enumerate() {
        if let Err(error) = restore(c, op.clone()) {
            let mut failed = Vec::new();
            for (prev, _) in ops[..i].iter().rev() {
                if restore(
                    c,
                    Restore {
                        redo: !redo,
                        ..prev.clone()
                    },
                )
                .is_err()
                {
                    failed.push(prev.path.clone());
                }
            }
            ensure!(
                failed.is_empty(),
                "Restore failed. Check these files after rollback: {}",
                failed.join(", ")
            );
            return Err(error);
        }
    }
    Ok(json!(hashes.len()))
}
