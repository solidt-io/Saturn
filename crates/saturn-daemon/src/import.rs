//! Brings the threads of T3 Code over as sessions. T3's own data is only read.
mod batch;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use anyhow::Context;
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use saturn_base::git::current_branch;
use saturn_base::images::ImageStore;
use saturn_base::paths::home;
use saturn_base::protocol::*;
use saturn_chat::claude::{claude_transcript, projects_dir};
use saturn_chat::detect::{codex_home, codex_rollout};
use serde_json::Value;

use crate::core::{Core, R};
use crate::util::{exists, id, now, title_from};

struct Thread {
    title: String,
    agent: String,
    driver: Option<ChatDriver>,
    ref_: Option<String>,
    model: Option<String>,
    effort: Option<Effort>,
    access: Access,
    branch: Option<String>,
    worktree: Option<String>,
    settled_at: Option<i64>,
    created_at: i64,
    updated_at: i64,
    items: Vec<ChatItem>,
}

// Source identifiers become filesystem components (including native CLI history paths).
// Leave room for the title prefix and extension in filesystems with a 255-byte limit.
fn safe_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 192
        && !matches!(id, "." | "..")
        && !id.contains(['/', '\\', ':'])
        && !id.contains(char::is_control)
}

fn text(v: &Value) -> Option<String> {
    v.as_str().filter(|s| !s.is_empty()).map(str::to_string)
}

fn ms(v: &Value) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(v.as_str()?)
        .ok()
        .map(|d| d.timestamp_millis())
}

/// T3 names an attachment's file after its id and its kind.
fn attached(a: &Value, dir: &Path, store: Option<&ImageStore>) -> Option<String> {
    use rustix::fs::{Mode, OFlags, open, openat};
    let store = store?;
    let id = a["id"]
        .as_str()
        .filter(|id| a["type"] == "image" && safe_id(id))?;
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let parent = open(dir, flags | OFlags::DIRECTORY, Mode::empty()).ok()?;
    ["png", "jpg", "jpeg", "gif", "webp"]
        .iter()
        .find_map(|ext| {
            let name = format!("{id}.{ext}");
            let file = openat(&parent, name.as_str(), flags, Mode::empty()).ok()?;
            let image =
                saturn_base::images::read_picture_file(file.into(), Path::new(&name)).ok()?;
            store.upload(&image).ok().map(|i| i.id)
        })
}

fn item(m: &Value, dir: &Path, store: Option<&ImageStore>) -> Option<ChatItem> {
    let id = m["id"].as_str()?.to_string();
    let role = m["role"].as_str()?;
    if !matches!(role, "user" | "assistant") {
        return None;
    }
    let mut parts: Vec<String> = text(&m["text"]).into_iter().collect();
    let mut images = Vec::new();
    for a in m["attachments"].as_array().into_iter().flatten() {
        if role == "user"
            && let Some(id) = attached(a, dir, store)
        {
            images.push(id);
            continue;
        }
        parts.push(format!(
            "[attached: {}]",
            a["name"].as_str().unwrap_or("file")
        ));
    }
    let text = parts.join("\n\n");
    if text.trim().is_empty() && images.is_empty() {
        return None;
    }
    match role {
        "user" => Some(ChatItem::User {
            id,
            text,
            images: (!images.is_empty()).then_some(images),
        }),
        "assistant" => Some(ChatItem::Assistant { id, text }),
        _ => None,
    }
}

fn thread(
    db: &Connection,
    t: &Value,
    id: &str,
    dir: &Path,
    store: Option<&ImageStore>,
) -> R<Option<Thread>> {
    let provider: Option<String> = db.query_row(
        "select payload_json from orchestration_v2_projection_provider_threads where provider_thread_id = ? limit 1",
        [t["activeProviderThreadId"].as_str().unwrap_or_default()],
        |r| r.get(0),
    ).optional()?;
    let run: Value = provider
        .as_deref()
        .map(serde_json::from_str)
        .transpose()?
        .unwrap_or_default();
    let instance = text(&t["modelSelection"]["instanceId"]).unwrap_or_default();
    let name = text(&run["driver"]).unwrap_or_else(|| instance.clone());
    let (agent, driver) = match name.as_str() {
        "claudeAgent" => ("claude".to_string(), Some(ChatDriver::Claude)),
        "codex" => ("codex".to_string(), Some(ChatDriver::Codex)),
        _ => (instance.trim_start_matches("acpRegistry_").into(), None),
    };
    let ref_ = text(&run["nativeThreadRef"]["nativeId"])
        .filter(|r| safe_id(r) && !r.starts_with('-'))
        .filter(|r| match driver {
            Some(ChatDriver::Claude) => claude_transcript(r, &projects_dir()).is_some(),
            Some(ChatDriver::Codex) => codex_rollout(r, &codex_home()).is_some(),
            _ => false,
        });
    let effort = t["modelSelection"]["options"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|o| matches!(o["id"].as_str(), Some("effort" | "reasoningEffort")))
        .and_then(|o| Effort::parse(o["value"].as_str()?))
        .filter(|e| e.validate(driver).is_ok());
    let mut messages = db.prepare_cached(
        "select payload_json from orchestration_v2_projection_messages where thread_id = ? order by created_at, rowid",
    )?;
    let mut rows = messages.query([id])?;
    let mut items = Vec::new();
    let mut seen = HashSet::new();
    while let Some(row) = rows.next()? {
        let m: Value = serde_json::from_str(row.get_ref(0)?.as_str()?)?;
        if let Some(mid) = m["id"].as_str().filter(|s| !s.is_empty())
            && !seen.contains(mid)
            && let Some(message) = item(&m, dir, store)
        {
            seen.insert(mid.to_owned());
            items.push(message);
        }
    }
    if items.is_empty() && ref_.is_none() {
        return Ok(None);
    }
    let created_at = ms(&t["createdAt"]).unwrap_or_else(now);
    let updated_at = ms(&t["updatedAt"]).unwrap_or(created_at);
    let reopened = t["settledOverride"] == "active" || !t["unsettledAt"].is_null();
    let settled_at = ms(&t["archivedAt"]).or_else(|| {
        (t["settledOverride"] == "settled" || !reopened && !t["settledAt"].is_null())
            .then(|| ms(&t["settledAt"]).unwrap_or(updated_at))
    });
    Ok(Some(Thread {
        title: text(&t["title"]).unwrap_or_else(|| "Untitled".into()),
        agent,
        driver,
        ref_,
        model: text(&t["modelSelection"]["model"]),
        effort,
        access: match t["runtimeMode"].as_str().unwrap_or_default() {
            "full-access" => Access::Full,
            m if m.starts_with("auto") => Access::Auto,
            _ => Access::Ask,
        },
        branch: text(&t["branch"]),
        worktree: text(&t["worktreePath"]),
        settled_at,
        created_at,
        updated_at,
        items,
    }))
}

/// One SQLite snapshot for the entire import, even while the other application is running.
fn open(file: &Path) -> R<Connection> {
    let db = Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .with_context(|| format!("cannot open {}", file.display()))?;
    db.busy_timeout(std::time::Duration::from_secs(10))?;
    db.execute_batch("pragma query_only = on; pragma trusted_schema = off; begin")?;
    Ok(db)
}

fn conversation(items: &[ChatItem], agent: &str) -> String {
    items
        .iter()
        .filter_map(|it| match it {
            ChatItem::User { text, .. } => Some(format!("### You\n\n{text}")),
            ChatItem::Assistant { text, .. } => Some(format!("### {agent}\n\n{text}")),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

impl Core {
    /// Branch from a specific displayed message, never from a mutable turn number.
    pub async fn branch_chat(&self, source: &str, message: &str, before: bool) -> R<Session> {
        let guard = self.chat_lifecycle.lock().await;
        self.branch_chat_locked(source, message, before, &guard)
    }

    pub(crate) fn branch_chat_locked(
        &self,
        source: &str,
        message: &str,
        before: bool,
        guard: &tokio::sync::MutexGuard<'_, ()>,
    ) -> R<Session> {
        self.branch_history(source, message, before, None, guard)
    }

    /// Keep the workspace, never the history, including any assistant greeting
    /// that preceded the first user message in the original conversation.
    pub(crate) async fn fresh_chat(
        &self,
        source: &str,
        first: &str,
        expected: &ChatTarget,
        title: &str,
    ) -> R<Session> {
        let guard = self.chat_lifecycle.lock().await;
        expected.check(&self.session(source)?)?;
        let title: String = title.trim().lines().next().unwrap_or("").chars().take(70).collect();
        anyhow::ensure!(!title.is_empty(), "Give the new chat a title");
        self.branch_history(source, first, true, Some(title), &guard)
    }

    fn branch_history(
        &self,
        source: &str,
        message: &str,
        before: bool,
        fresh_title: Option<String>,
        _guard: &tokio::sync::MutexGuard<'_, ()>,
    ) -> R<Session> {
        let mut s = self.session(source)?;
        anyhow::ensure!(
            s.view == SessionView::Chat
                && s.driver.is_some()
                && !s.archived
                && s.access != Access::Readonly
                && s.parent_id.is_none(),
            "Choose an active main chat"
        );
        let history = self
            .chat
            .cached(source)
            .context("Open the conversation first")?;
        anyhow::ensure!(
            history.ready && !history.busy && history.approvals.is_empty(),
            "Wait for the current turn to finish"
        );
        let i = history
            .items
            .iter()
            .position(|it| it.id() == message)
            .context("The selected message is no longer available")?;
        anyhow::ensure!(
            matches!(
                (&history.items[i], before),
                (ChatItem::User { .. }, true) | (ChatItem::Assistant { .. }, false)
            ),
            "Choose a prompt to rewind or a reply to branch from"
        );
        let count = if fresh_title.is_some() {
            anyhow::ensure!(
                !history.items[..i].iter().any(|it| matches!(it, ChatItem::User { .. })),
                "The first message changed. Review the conversation before starting fresh."
            );
            if s.driver == Some(ChatDriver::Provider) {
                self.chat_provider(&s)?;
            }
            0
        } else {
            i + usize::from(!before)
        };
        let items: Vec<_> = history
            .items
            .into_iter()
            .take(count)
            .filter(|it| matches!(it, ChatItem::User { .. } | ChatItem::Assistant { .. }))
            .enumerate()
            .map(|(n, mut it)| {
                if let ChatItem::User { id, .. } | ChatItem::Assistant { id, .. } = &mut it {
                    *id = format!("history-{n}");
                }
                it
            })
            .collect();
        let talk = conversation(&items, s.agent.as_deref().unwrap_or("Assistant"));
        s.id = id();
        s.ref_ = None;
        s.refs.clear();
        s.command.clear();
        s.prompt = None;
        s.model_label = None;
        s.title = fresh_title.unwrap_or_else(|| {
            format!("{} · {}", if before { "Rewind" } else { "Fork" }, s.title)
        });
        s.title_locked = true;
        s.created_at = now();
        s.last_activity = s.created_at;
        s.status = SessionStatus::Idle;
        s.exit_code = None;
        s.summary_path = None;
        s.settled_at = None;
        if !items.is_empty() {
            let dir = self.paths.data.join("branches");
            std::fs::create_dir_all(&dir)?;
            let path = dir.join(format!("{}.md", s.id));
            std::fs::write(&path, &talk)?;
            self.chat.save(&s.id, &items)?;
            self.store.set(&carry_key(&s.id), &path.to_string_lossy());
        }
        self.store.save_session(&s);
        self.store.index(&s, Some(&talk));
        self.emit("session.changed", &s);
        Ok(s)
    }

    /// Sessions keep an id made from the T3 thread's, so running this again only brings what is new.
    pub fn import_t3(&self, file: Option<&str>, dry_run: bool) -> R<ImportResult> {
        let file = file.map_or_else(|| home().join(".t3/userdata/statev2.sqlite"), PathBuf::from);
        let _guard = self.importing.lock().unwrap_or_else(|e| e.into_inner());
        let db = open(&file)?;
        let mut batch = (!dry_run)
            .then(|| batch::Batch::new(&self.paths.data))
            .transpose()?;
        let mut out = ImportResult {
            dry_run,
            source: file.to_string_lossy().into_owned(),
            projects: vec![],
            threads: vec![],
            existing: 0,
        };
        self.read_import(&db, &file, &mut batch, &mut out)
            .with_context(|| {
                format!(
                    "{} is not a T3 Code database this version can read",
                    file.display()
                )
            })?;
        drop(db);
        if let Some(batch) = batch {
            batch.commit(self, &out.projects)?;
        }
        Ok(out)
    }

    fn read_import(
        &self,
        db: &Connection,
        file: &Path,
        batch: &mut Option<batch::Batch>,
        out: &mut ImportResult,
    ) -> R<()> {
        let dir = file.with_file_name("attachments");
        let mut st =
            db.prepare("select project_id, title, workspace_root from projection_projects")?;
        let projects: HashMap<String, (String, String)> = st
            .query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?
            .collect::<Result<_, _>>()?;
        let mut seen = HashSet::new();
        let mut known = self.store.projects();
        let mut st = db.prepare(
            "select payload_json from orchestration_v2_projection_threads order by created_at",
        )?;
        let mut rows = st.query([])?;
        // Load one conversation at a time. Never copy attachments from a duplicate,
        // deleted, orphaned, or unsupported thread into the real image store.
        while let Some(row) = rows.next()? {
            let raw: Value = serde_json::from_str(row.get_ref(0)?.as_str()?)?;
            if !raw["deletedAt"].is_null() || raw["lineage"]["relationshipToParent"] == "subagent" {
                continue;
            }
            let (Some(tid), Some(pid)) = (
                raw["id"].as_str().filter(|s| safe_id(s)),
                raw["projectId"].as_str(),
            ) else {
                continue;
            };
            let Some((name, root)) = projects.get(pid) else {
                continue;
            };
            let sid = format!("t3-{tid}");
            if seen.contains(&sid) || self.store.session(&sid).is_some() {
                out.existing += 1;
                continue;
            }
            let Some(t) = thread(db, &raw, tid, &dir, batch.as_ref().map(|b| &b.images))? else {
                continue;
            };
            seen.insert(sid.clone());
            let project = known
                .iter()
                .find(|p| p.repos.iter().any(|r| &r.path == root))
                .cloned()
                .unwrap_or_else(|| {
                    let p = Project {
                        id: id(),
                        name: name.clone(),
                        repos: vec![Repo::at(root)],
                        wiki: None,
                        created_at: now(),
                        hidden: vec![],
                    };
                    out.projects.push(p.clone());
                    known.push(p.clone());
                    p
                });
            out.threads.push(ImportedThread {
                id: sid.clone(),
                title: t.title.clone(),
                project: project.name.clone(),
                agent: t.agent.clone(),
                settled: t.settled_at.is_some(),
                resumes: t.ref_.is_some(),
            });
            if let Some(batch) = batch {
                self.stage_import(batch, &sid, &project, root, t)?;
            }
        }
        Ok(())
    }

    fn stage_import(
        &self,
        batch: &mut batch::Batch,
        sid: &str,
        project: &Project,
        root: &str,
        t: Thread,
    ) -> R<()> {
        let worktree = t.worktree.filter(|w| exists(w));
        let cwd = worktree.unwrap_or_else(|| root.to_string());
        let branch = match t.settled_at {
            Some(_) => t.branch,
            None => current_branch(&cwd).or(t.branch),
        };
        let prompt = t.items.iter().find_map(|i| match i {
            ChatItem::User { text, .. } => Some(text.clone()),
            _ => None,
        });
        let repo = project
            .repos
            .iter()
            .find(|r| r.path == root)
            .or(project.repos.first())
            .map(|r| r.name.clone())
            .unwrap_or_default();
        let s = Session {
            id: sid.into(),
            project_id: project.id.clone(),
            repo,
            branch,
            cwd,
            kind: SessionKind::Agent,
            agent: Some(t.agent.clone()),
            model: t.model,
            effort: t.effort,
            model_label: None,
            command: vec![],
            title: title_from(&t.title, 200),
            title_locked: true,
            status: SessionStatus::Idle,
            exit_code: None,
            archived: t.settled_at.is_some(),
            created_at: t.created_at,
            last_activity: t.updated_at,
            prompt,
            settled_at: t.settled_at,
            summary_path: None,
            view: SessionView::Chat,
            driver: t.driver,
            ref_: t.ref_,
            refs: Default::default(),
            access: t.access,
            parent_id: None,
        };
        let talk = conversation(&t.items, &t.agent);
        batch.prepare(s, project, &t.items, &talk, &self.paths.data)
    }
}

/// Holds the file with the conversation so far, until the session's agent has been pointed at it.
pub(crate) fn carry_key(sid: &str) -> String {
    format!("carry:{sid}")
}
