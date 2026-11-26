use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Mutex;

use saturn_base::protocol::{
    Access, BoardStatus, BoardTask, Project, Session, SessionKind, Subtask,
};
use saturn_tools::board::{self, Doc, Loaded};
use saturn_tools::settle::{settle_dir, slug};

use crate::core::{Core, R, StartInput};
use crate::util::title_from;

/// Read, change, write: one at a time, so the user and agents writing at once don't drop each other's change.
static LOCK: Mutex<()> = Mutex::new(());

#[derive(Default)]
pub struct Patch {
    pub title: Option<String>,
    pub status: Option<BoardStatus>,
    pub body: Option<String>,
    pub blocked_by: Option<Vec<String>>,
    pub add_subtasks: Vec<String>,
}

#[derive(Default)]
pub struct SubtaskEdit {
    pub text: Option<String>,
    pub done: Option<bool>,
    pub remove: bool,
}

pub struct Send {
    pub agent: String,
    pub model: Option<String>,
    pub repo: Option<String>,
    pub branch: Option<String>,
    pub access: Option<Access>,
}

struct Place {
    project: Project,
    slug: String,
    dir: PathBuf,
}

fn fmt_ref(slug: &str, id: &str) -> String {
    format!("{slug}/{id}")
}

/// "proj/id" as it stands, "id" alone as a task in the same project.
fn full_ref(home: &str, r: &str) -> String {
    let r = r.trim().trim_end_matches(".md");
    if r.contains('/') {
        r.to_string()
    } else {
        fmt_ref(home, r)
    }
}

fn now_date() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

impl Core {
    fn place(&self, p: &Project) -> Place {
        let cfg = self.config();
        let dir = settle_dir(
            p,
            cfg.wiki.path.as_deref(),
            &self.paths.data.to_string_lossy(),
        );
        Place {
            project: p.clone(),
            slug: slug(&p.name),
            dir: board::tasks_dir(&dir),
        }
    }

    /// The project of the session an agent calls from, which refs without a project are read against.
    pub fn board_home(&self, session: Option<&str>) -> R<Option<Project>> {
        match session.filter(|s| !s.is_empty()) {
            Some(sid) => Ok(Some(self.project(&self.session(sid)?.project_id)?)),
            None => Ok(None),
        }
    }

    fn places(&self) -> Vec<Place> {
        self.store
            .projects()
            .iter()
            .map(|p| self.place(p))
            .collect()
    }

    /// A project by id, name or the slug board refs use.
    pub fn find_project(&self, key: &str) -> R<Project> {
        let key = key.trim();
        let all = self.store.projects();
        all.iter()
            .find(|p| p.id == key)
            .or_else(|| all.iter().find(|p| p.name.eq_ignore_ascii_case(key)))
            .or_else(|| all.iter().find(|p| slug(&p.name) == slug(key)))
            .cloned()
            .ok_or_else(|| {
                let names: Vec<&str> = all.iter().map(|p| p.name.as_str()).collect();
                anyhow::anyhow!("no project {key}; there are: {}", names.join(", "))
            })
    }

    fn locate_task(&self, r: &str, home: Option<&Project>) -> R<(Place, String)> {
        let r = r.trim().trim_end_matches(".md");
        let (pl, id) = match r.rsplit_once('/') {
            Some((proj, id)) => (self.place(&self.find_project(proj)?), id),
            None => match home {
                Some(h) => (self.place(h), r),
                None => anyhow::bail!("say which project: \"<project>/{r}\""),
            },
        };
        if !board::valid_id(id) {
            anyhow::bail!("{id:?} is not a task id");
        }
        Ok((pl, id.to_string()))
    }

    fn done_refs(&self, places: &[Place]) -> HashSet<String> {
        places
            .iter()
            .flat_map(|pl| {
                board::load_all(&pl.dir)
                    .into_iter()
                    .filter(|l| l.doc.status() == BoardStatus::Done)
                    .map(|l| fmt_ref(&pl.slug, &l.id))
            })
            .collect()
    }

    fn to_task(&self, pl: &Place, l: &Loaded, done: &HashSet<String>) -> BoardTask {
        let status = l.doc.status();
        let blocked_by: Vec<String> = l
            .doc
            .get_list("blocked_by")
            .iter()
            .map(|r| full_ref(&pl.slug, r))
            .collect();
        let waiting_on: Vec<String> = blocked_by
            .iter()
            .filter(|r| !done.contains(*r))
            .cloned()
            .collect();
        let column = match status {
            BoardStatus::Review | BoardStatus::Done => status,
            _ if !waiting_on.is_empty() => BoardStatus::Blocked,
            _ => status,
        };
        BoardTask {
            ref_: fmt_ref(&pl.slug, &l.id),
            id: l.id.clone(),
            project_id: pl.project.id.clone(),
            title: l.doc.title.clone(),
            status,
            column,
            blocked_by,
            waiting_on,
            body: l.doc.body.clone(),
            subtasks: l.doc.subtasks(),
            created: l.doc.get("created"),
            updated_at: l.modified,
            path: l.path.to_string_lossy().into_owned(),
        }
    }

    fn task_at(&self, pl: &Place, id: &str) -> R<BoardTask> {
        let done = self.done_refs(&self.places());
        Ok(self.to_task(pl, &board::load_one(&pl.dir, id)?, &done))
    }

    pub fn board_list(&self, project: Option<&str>) -> R<Vec<BoardTask>> {
        let only = match project.filter(|p| !p.trim().is_empty()) {
            Some(p) => Some(self.find_project(p)?.id),
            None => None,
        };
        let places = self.places();
        let done = self.done_refs(&places);
        Ok(places
            .iter()
            .filter(|pl| only.as_ref().is_none_or(|id| &pl.project.id == id))
            .flat_map(|pl| {
                board::load_all(&pl.dir)
                    .into_iter()
                    .map(|l| self.to_task(pl, &l, &done))
                    .collect::<Vec<_>>()
            })
            .collect())
    }

    pub fn board_get(&self, r: &str, home: Option<&Project>) -> R<BoardTask> {
        let (pl, id) = self.locate_task(r, home)?;
        self.task_at(&pl, &id)
    }

    /// The task and subtask a session was sent to work on.
    pub fn board_for_session(&self, sid: &str) -> Option<(BoardTask, usize)> {
        self.board_list(None).ok()?.into_iter().find_map(|t| {
            let i = t
                .subtasks
                .iter()
                .position(|s| s.session_id.as_deref() == Some(sid))?;
            Some((t, i))
        })
    }

    fn changed(&self, t: &BoardTask) {
        self.emit(
            "board.changed",
            &serde_json::json!({ "projectId": t.project_id, "ref": t.ref_ }),
        );
    }

    fn edit<F: FnOnce(&mut Doc) -> R<()>>(&self, pl: &Place, id: &str, f: F) -> R<BoardTask> {
        let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut l = board::load_one(&pl.dir, id)?;
        f(&mut l.doc)?;
        board::save(&l.path, &l.doc)?;
        drop(_g);
        let t = self.task_at(pl, id)?;
        self.changed(&t);
        Ok(t)
    }

    fn check_blockers(&self, pl: &Place, id: &str, refs: &[String]) -> R<Vec<String>> {
        let mut out = Vec::new();
        for r in refs.iter().map(|r| r.trim()).filter(|r| !r.is_empty()) {
            let full = full_ref(&pl.slug, r);
            if full == fmt_ref(&pl.slug, id) {
                anyhow::bail!("a task cannot wait for itself");
            }
            out.push(full);
        }
        Ok(out)
    }

    pub fn board_create(&self, project: &Project, title: &str, p: Patch) -> R<BoardTask> {
        let title = title.trim();
        if title.is_empty() {
            anyhow::bail!("the task needs a title");
        }
        if p.status == Some(BoardStatus::Done) {
            anyhow::bail!("a new task cannot start as done");
        }
        let pl = self.place(project);
        let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        std::fs::create_dir_all(&pl.dir)?;
        let id = board::new_id(&pl.dir, title);
        let mut doc = Doc::new(title);
        doc.set_status(p.status.unwrap_or_default());
        if let Some(refs) = &p.blocked_by {
            let refs = self.check_blockers(&pl, &id, refs)?;
            doc.set_list("blocked_by", &refs);
        }
        doc.set("created", Some(&now_date()));
        doc.body = p.body.unwrap_or_default().trim().to_string();
        doc.add_subtasks(&p.add_subtasks);
        board::save(&pl.dir.join(format!("{id}.md")), &doc)?;
        drop(_g);
        let t = self.task_at(&pl, &id)?;
        self.changed(&t);
        Ok(t)
    }

    /// `by_agent` is set for calls from an agent's MCP tools: an agent can bring a task to review, not to done.
    pub fn board_update(
        &self,
        r: &str,
        home: Option<&Project>,
        p: Patch,
        by_agent: bool,
    ) -> R<BoardTask> {
        let (pl, id) = self.locate_task(r, home)?;
        if by_agent && p.status == Some(BoardStatus::Done) {
            anyhow::bail!(
                "only the user moves a task to done; set it to review and say what to check"
            );
        }
        let blockers = match &p.blocked_by {
            Some(refs) => Some(self.check_blockers(&pl, &id, refs)?),
            None => None,
        };
        self.edit(&pl, &id, |d| {
            if let Some(t) = p.title.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
                d.title = t.split_whitespace().collect::<Vec<_>>().join(" ");
            }
            if let Some(s) = p.status {
                d.set_status(s);
            }
            if let Some(b) = &p.body {
                d.body = b.trim_end().to_string();
            }
            if let Some(refs) = &blockers {
                d.set_list("blocked_by", refs);
            }
            d.add_subtasks(&p.add_subtasks);
            Ok(())
        })
    }

    pub fn board_subtask(&self, r: &str, index: usize, e: SubtaskEdit) -> R<BoardTask> {
        let (pl, id) = self.locate_task(r, None)?;
        self.edit(&pl, &id, |d| {
            if e.remove {
                return d.remove_subtask(index);
            }
            d.edit_subtask(index, e.text.as_deref(), e.done, None, None)
        })
    }

    pub fn board_remove(&self, r: &str) -> R<()> {
        let (pl, id) = self.locate_task(r, None)?;
        let t = self.task_at(&pl, &id)?;
        let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        std::fs::remove_file(pl.dir.join(format!("{id}.md")))?;
        drop(_g);
        self.changed(&t);
        Ok(())
    }

    pub fn subtask_prompt(t: &BoardTask, s: &Subtask) -> String {
        let body = if t.body.trim().is_empty() {
            "(no description)".to_string()
        } else {
            t.body.trim().to_string()
        };
        format!(
            "You are doing one subtask of \"{title}\", a task on the user's Saturn board ({r}).\n\n\
             Subtask: {sub}\n\n\
             The whole task, for context:\n\n{body}\n\n\
             When the subtask is finished, call the saturn MCP tool task_review with a short note on what you did and what the user should check; the user ticks it off. \
             task_read shows the task again, and task_update adds subtasks you find along the way. Do only this subtask.",
            title = t.title,
            r = t.ref_,
            sub = s.text,
        )
    }

    pub fn board_send(&self, r: &str, index: usize, o: Send) -> R<(BoardTask, Session)> {
        let (pl, id) = self.locate_task(r, None)?;
        let t = self.task_at(&pl, &id)?;
        let Some(sub) = t.subtasks.get(index).cloned() else {
            anyhow::bail!("no subtask {index}")
        };
        if sub.done {
            anyhow::bail!("that subtask is already done");
        }
        if let Some(sid) = &sub.session_id
            && let Some(s) = self.store.session(sid)
            && !s.archived
        {
            anyhow::bail!("an agent already has that subtask; open its session instead");
        }
        let def = self
            .config()
            .agents
            .into_iter()
            .find(|x| x.name == o.agent)
            .ok_or_else(|| anyhow::anyhow!("unknown agent {}", o.agent))?;
        if def.chat.is_none() {
            anyhow::bail!(
                "{} has no chat view, so it cannot report back; pick another agent",
                o.agent
            );
        }
        let prompt = Self::subtask_prompt(&t, &sub);
        let s = self.start_chat(
            &pl.project,
            StartInput {
                repo: o.repo.filter(|x| !x.is_empty()),
                branch: o.branch.filter(|x| !x.is_empty()),
                kind: Some(SessionKind::Agent),
                title: title_from(&sub.text, 60),
                agent: Some(o.agent),
                model: o.model.filter(|m| !m.is_empty()),
                prompt: Some(prompt.clone()),
                access: o.access,
                ..Default::default()
            },
            saturn_chat::driver::Prompt {
                text: prompt,
                images: vec![],
            },
        )?;
        let t = self.edit(&pl, &id, |d| {
            d.edit_subtask(index, None, None, Some(false), Some(Some(&s.id)))?;
            if matches!(d.status(), BoardStatus::Backlog | BoardStatus::Ready) {
                d.set_status(BoardStatus::Doing);
            }
            Ok(())
        })?;
        Ok((t, s))
    }

    /// From an agent: the subtask its session was sent for is ready for the user to check.
    pub fn board_review(&self, sid: &str, note: &str) -> R<BoardTask> {
        let Some((t, index)) = self.board_for_session(sid) else {
            anyhow::bail!(
                "this conversation was not sent a subtask from the board; use task_update to change a task"
            )
        };
        let (pl, id) = self.locate_task(&t.ref_, None)?;
        let agent = self
            .store
            .session(sid)
            .and_then(|s| s.agent)
            .unwrap_or_else(|| "agent".into());
        self.edit(&pl, &id, |d| {
            d.edit_subtask(index, None, None, Some(true), None)?;
            let note = note.trim();
            if !note.is_empty() {
                d.add_note(index, &format!("{agent}: {note}"))?;
            }
            if d.status() == BoardStatus::Doing && d.subtasks().iter().all(|s| s.done || s.review) {
                d.set_status(BoardStatus::Review);
            }
            Ok(())
        })
    }
}
