//! Brings the threads of T3 Code over as sessions. T3's own data is only read.
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::Context;
use rusqlite::{Connection, OpenFlags, Params};
use saturn_base::git::current_branch;
use saturn_base::images::ImageStore;
use saturn_base::paths::home;
use saturn_base::protocol::*;
use saturn_chat::claude::{claude_transcript, projects_dir};
use saturn_chat::detect::{codex_home, codex_rollout};
use saturn_tools::settle;
use serde_json::Value;

use crate::core::{Core, R};
use crate::util::{exists, id, now, title_from};

struct Thread {
    id: String,
    project: String,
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

struct T3 {
    projects: HashMap<String, (String, String)>,
    threads: Vec<Thread>,
}

fn text(v: &Value) -> Option<String> {
    v.as_str().filter(|s| !s.is_empty()).map(str::to_string)
}

fn ms(v: &Value) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(v.as_str()?)
        .ok()
        .map(|d| d.timestamp_millis())
}

fn json_rows(db: &Connection, sql: &str, args: impl Params) -> R<Vec<Value>> {
    let mut st = db.prepare(sql)?;
    let rows = st.query_map(args, |r| r.get::<_, String>(0))?;
    let mut out = Vec::new();
    for row in rows {
        out.push(serde_json::from_str(&row?)?);
    }
    Ok(out)
}

/// T3 names an attachment's file after its id and its kind.
fn attached(a: &Value, dir: &Path, store: Option<&ImageStore>) -> Option<String> {
    let id = a["id"].as_str().filter(|_| a["type"] == "image")?;
    ["png", "jpg", "jpeg", "gif", "webp"]
        .iter()
        .find_map(|ext| store?.file(&dir.join(format!("{id}.{ext}")).to_string_lossy()))
}

fn item(m: &Value, dir: &Path, store: Option<&ImageStore>) -> Option<ChatItem> {
    let id = m["id"].as_str()?.to_string();
    let mut parts: Vec<String> = text(&m["text"]).into_iter().collect();
    let mut images = Vec::new();
    for a in m["attachments"].as_array().into_iter().flatten() {
        if let Some(id) = attached(a, dir, store) {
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
    match m["role"].as_str()? {
        "user" => Some(ChatItem::User {
            id,
            text,
            images: (!images.is_empty()).then_some(images),
        }),
        "assistant" => Some(ChatItem::Assistant { id, text }),
        _ => None,
    }
}

fn thread(db: &Connection, t: &Value, dir: &Path, store: Option<&ImageStore>) -> R<Option<Thread>> {
    if !t["deletedAt"].is_null() || t["lineage"]["relationshipToParent"] == "subagent" {
        return Ok(None);
    }
    let (Some(id), Some(project)) = (text(&t["id"]), text(&t["projectId"])) else {
        return Ok(None);
    };
    let run = json_rows(
        db,
        "select payload_json from orchestration_v2_projection_provider_threads where provider_thread_id = ?",
        [t["activeProviderThreadId"].as_str().unwrap_or_default()],
    )?
    .into_iter()
    .next()
    .unwrap_or_default();
    let instance = text(&t["modelSelection"]["instanceId"]).unwrap_or_default();
    let name = text(&run["driver"]).unwrap_or_else(|| instance.clone());
    let (agent, driver) = match name.as_str() {
        "claudeAgent" => ("claude".to_string(), Some(ChatDriver::Claude)),
        "codex" => ("codex".to_string(), Some(ChatDriver::Codex)),
        _ => (instance.trim_start_matches("acpRegistry_").into(), None),
    };
    let ref_ = text(&run["nativeThreadRef"]["nativeId"]).filter(|r| match driver {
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
    let items: Vec<ChatItem> = json_rows(
        db,
        "select payload_json from orchestration_v2_projection_messages where thread_id = ? order by created_at, rowid",
        [&id],
    )?
    .iter()
    .filter_map(|m| item(m, dir, store))
    .collect();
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
        id,
        project,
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

fn read(file: &Path, store: Option<&ImageStore>) -> R<T3> {
    let db = Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .with_context(|| format!("cannot open {}", file.display()))?;
    db.busy_timeout(std::time::Duration::from_secs(10))?;
    // One transaction, so a T3 that is still running cannot change what is read halfway.
    db.execute_batch("begin")?;
    let dir = file.with_file_name("attachments");
    let load = || -> R<T3> {
        let mut st =
            db.prepare("select project_id, title, workspace_root from projection_projects")?;
        let projects = st
            .query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?
            .collect::<Result<_, _>>()?;
        let mut threads = Vec::new();
        for t in json_rows(
            &db,
            "select payload_json from orchestration_v2_projection_threads order by created_at",
            [],
        )? {
            threads.extend(thread(&db, &t, &dir, store)?);
        }
        Ok(T3 { projects, threads })
    };
    load().with_context(|| {
        format!(
            "{} is not a T3 Code database this version can read",
            file.display()
        )
    })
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
        let _guard = self.chat_lifecycle.lock().await;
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
        let items: Vec<_> = history
            .items
            .into_iter()
            .take(i + usize::from(!before))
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
        s.title = format!("{} · {}", if before { "Rewind" } else { "Fork" }, s.title);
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
        let t3 = read(&file, (!dry_run).then_some(&self.images))?;
        let mut out = ImportResult {
            dry_run,
            source: file.to_string_lossy().into_owned(),
            projects: vec![],
            threads: vec![],
            existing: 0,
        };
        let mut projects: HashMap<String, Project> = HashMap::new();
        let mut known = self.store.projects();
        for t in t3.threads {
            let sid = format!("t3-{}", t.id);
            if self.store.session(&sid).is_some() {
                out.existing += 1;
                continue;
            }
            let Some((name, root)) = t3.projects.get(&t.project) else {
                continue;
            };
            let project = match projects.get(&t.project) {
                Some(p) => p.clone(),
                None => {
                    let found = known
                        .iter()
                        .find(|p| p.repos.iter().any(|r| &r.path == root))
                        .cloned();
                    let p = found.unwrap_or_else(|| {
                        let p = Project {
                            id: id(),
                            name: name.clone(),
                            repos: vec![Repo::at(root)],
                            wiki: None,
                            created_at: now(),
                            hidden: vec![],
                        };
                        if !dry_run {
                            self.store.save_project(&p);
                            self.emit("project.changed", &p);
                        }
                        out.projects.push(p.clone());
                        known.push(p.clone());
                        p
                    });
                    projects.insert(t.project.clone(), p.clone());
                    p
                }
            };
            out.threads.push(ImportedThread {
                id: sid.clone(),
                title: t.title.clone(),
                project: project.name.clone(),
                agent: t.agent.clone(),
                settled: t.settled_at.is_some(),
                resumes: t.ref_.is_some(),
            });
            if !dry_run {
                self.save_import(&sid, &project, root, t)?;
            }
        }
        Ok(out)
    }

    fn save_import(&self, sid: &str, project: &Project, root: &str, t: Thread) -> R<()> {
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
        let mut s = Session {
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
        let dir = self.paths.data.join("imported/t3");
        std::fs::create_dir_all(&dir)?;
        let path = dir
            .join(format!("{}-{}.md", settle::slug(&s.title), t.id))
            .to_string_lossy()
            .into_owned();
        let at = t.settled_at.unwrap_or(t.updated_at);
        std::fs::write(&path, settle::imported_markdown(&s, project, at, &talk))?;
        if s.ref_.is_none() {
            self.chat.save(sid, &t.items)?;
            self.store.set(&carry_key(sid), &path);
        }
        if t.settled_at.is_some() {
            s.summary_path = Some(path);
        }
        self.store.save_session(&s);
        self.store.index(&s, Some(&talk));
        self.emit("session.changed", &s);
        Ok(())
    }
}

/// Holds the file with the conversation so far, until the session's agent has been pointed at it.
pub(crate) fn carry_key(sid: &str) -> String {
    format!("carry:{sid}")
}
