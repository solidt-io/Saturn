use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Mutex;

use saturn_base::protocol::{
    Access, BoardStatus, BoardTask, CiState, ForgeItemKind, ForgeState, Project, ReviewState,
    Session, SessionKind, Subtask, TaskPr,
};
use saturn_tools::board::{self, Doc, Loaded};
use saturn_tools::settle::{settle_dir, slug};

use crate::core::{Core, R, StartInput};
use crate::util::title_from;

/// Read, change, write: one at a time, so the user and agents writing at once don't drop each other's change.
static LOCK: Mutex<()> = Mutex::new(());

#[derive(Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Properties {
    pub module: Option<String>,
    pub labels: Option<Vec<String>>,
    pub priority: Option<String>,
    pub due: Option<String>,
    pub work_type: Option<String>,
}

impl Properties {
    fn apply(&self, doc: &mut Doc) -> R<()> {
        for (key, value, allowed) in [
            (
                "priority",
                &self.priority,
                &["urgent", "high", "medium", "low"][..],
            ),
            (
                "work_type",
                &self.work_type,
                &["task", "feature", "bug", "improvement"][..],
            ),
            ("due", &self.due, &[][..]),
            ("module", &self.module, &[][..]),
        ] {
            let Some(value) = value else { continue };
            let v = value.trim();
            if !v.is_empty() {
                if !allowed.is_empty() && !allowed.contains(&v) {
                    anyhow::bail!("Invalid {key}");
                }
                if key == "due"
                    && (v.len() != 10 || chrono::NaiveDate::parse_from_str(v, "%Y-%m-%d").is_err())
                {
                    anyhow::bail!("Use a valid due date in YYYY-MM-DD format");
                }
                validate_name(v)?;
            }
            doc.set(key, (!v.is_empty()).then_some(v));
        }
        if let Some(labels) = &self.labels {
            let mut seen = HashSet::new();
            let mut list = Vec::new();
            for label in labels.iter().map(|x| x.trim()).filter(|x| !x.is_empty()) {
                validate_name(label)?;
                if seen.insert(label.to_lowercase()) {
                    list.push(label.to_owned());
                }
            }
            if list.len() > 24 {
                anyhow::bail!("Use at most 24 labels");
            }
            doc.set_list("labels", &list);
        }
        Ok(())
    }
}

fn validate_name(s: &str) -> R<()> {
    if s.chars().count() > 80
        || s.chars().any(char::is_control)
        || s.contains([',', '[', ']'])
        || s.starts_with(['"', '\''])
    {
        anyhow::bail!("Use a single name of up to 80 characters without commas or brackets");
    }
    Ok(())
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Change {
    at: i64,
    changes: Vec<String>,
}

fn changes(before: &Doc, after: &Doc) -> Vec<String> {
    let mut changes = Vec::new();
    if before.title != after.title {
        changes.push(format!("Renamed {} → {}", before.title, after.title));
    }
    for (key, label) in [
        ("status", "Status"),
        ("module", "Module"),
        ("labels", "Labels"),
        ("priority", "Priority"),
        ("due", "Due"),
        ("work_type", "Type"),
        ("pr", "Pull request"),
        ("blocked_by", "Dependencies"),
    ] {
        let value = |d: &Doc| d.get(key).unwrap_or_else(|| "None".into());
        if value(before) != value(after) {
            changes.push(format!("{label} · {} → {}", value(before), value(after)));
        }
    }
    if before.body != after.body {
        let subs = after.subtasks();
        let old = before.subtasks();
        let text = if old.len() != subs.len() {
            format!("Subtasks · {} → {}", old.len(), subs.len())
        } else if let Some((a, b)) = old.iter().zip(subs.iter()).find(|(a, b)| a != b) {
            let activity = if a.done != b.done {
                if b.done { "Completed" } else { "Reopened" }
            } else if a.session_id != b.session_id {
                "Sent to agent"
            } else if b.review {
                "Ready for review"
            } else {
                "Updated subtask"
            };
            format!("{activity} · {}", b.text)
        } else {
            "Edited description".into()
        };
        changes.push(text);
    }
    changes
}

#[derive(Default)]
pub struct Patch {
    pub properties: Properties,
    pub title: Option<String>,
    pub status: Option<BoardStatus>,
    pub body: Option<String>,
    pub blocked_by: Option<Vec<String>>,
    pub add_subtasks: Vec<String>,
    /// A pull request number or URL; empty to go back to finding it by branch.
    pub pr: Option<String>,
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

/// The open pull request in this project's repos that `named` points at ("12" or its URL), or else the newest one
/// from one of the branches.
fn find_pr(
    forge: &ForgeState,
    project_id: &str,
    named: Option<&str>,
    branches: &[String],
) -> Option<TaskPr> {
    let ours = |forge_id: &str, repo: &str| {
        forge.repos.iter().any(|r| {
            r.forge == forge_id && r.name == repo && r.project_id.as_deref() == Some(project_id)
        })
    };
    let named = named.map(|n| n.trim().trim_start_matches('#').trim_end_matches('/'));
    forge
        .items
        .iter()
        .filter(|i| matches!(i.kind, ForgeItemKind::Pr | ForgeItemKind::Review))
        .filter(|i| match named {
            Some(n) if n.contains("://") => i.url.trim_end_matches('/') == n,
            Some(n) => ours(&i.forge, &i.repo) && i.number.to_string() == n,
            None => {
                ours(&i.forge, &i.repo) && i.branch.as_ref().is_some_and(|b| branches.contains(b))
            }
        })
        .max_by_key(|i| i.updated_at)
        .map(|i| TaskPr {
            forge: i.forge.clone(),
            repo: i.repo.clone(),
            number: i.number,
            title: i.title.clone(),
            url: i.url.clone(),
            draft: i.draft,
            ci: i.ci,
            review: i.review,
        })
}

/// Where a task stands once the work is up as a pull request: its checks run (ci), it waits for a review, or it can
/// be merged. A draft, or a task not started yet, keeps its own status.
fn pr_column(status: BoardStatus, pr: &TaskPr) -> BoardStatus {
    use BoardStatus::*;
    if pr.draft || !matches!(status, Doing | Review | Ci | Mergeable) {
        return status;
    }
    match (pr.ci, pr.review) {
        (Some(CiState::Pending | CiState::Failure), _) => Ci,
        (_, Some(ReviewState::Changes | ReviewState::Required)) => Review,
        _ => Mergeable,
    }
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

    fn to_task(
        &self,
        pl: &Place,
        l: &Loaded,
        done: &HashSet<String>,
        forge: &ForgeState,
    ) -> BoardTask {
        let status = l.doc.status();
        let subtasks = l.doc.subtasks();
        let branches: Vec<String> = subtasks
            .iter()
            .filter_map(|s| s.session_id.as_deref())
            .filter_map(|sid| self.session(sid).ok()?.branch)
            .collect();
        let pr = find_pr(forge, &pl.project.id, l.doc.get("pr").as_deref(), &branches);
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
            BoardStatus::Done => status,
            BoardStatus::Backlog
            | BoardStatus::Ready
            | BoardStatus::Doing
            | BoardStatus::Blocked
                if !waiting_on.is_empty() =>
            {
                BoardStatus::Blocked
            }
            _ => pr.as_ref().map_or(status, |p| pr_column(status, p)),
        };
        BoardTask {
            ref_: fmt_ref(&pl.slug, &l.id),
            id: l.id.clone(),
            project_id: pl.project.id.clone(),
            title: l.doc.title.clone(),
            module: l.doc.get("module"),
            labels: l.doc.get_list("labels"),
            priority: l.doc.get("priority"),
            due: l.doc.get("due"),
            work_type: l.doc.get("work_type"),
            status,
            column,
            blocked_by,
            waiting_on,
            body: l.doc.body.clone(),
            subtasks,
            created: l.doc.get("created"),
            updated_at: l.modified,
            path: l.path.to_string_lossy().into_owned(),
            pr,
        }
    }

    fn task_at(&self, pl: &Place, id: &str) -> R<BoardTask> {
        let done = self.done_refs(&self.places());
        let forge = self.m().forge.clone();
        Ok(self.to_task(pl, &board::load_one(&pl.dir, id)?, &done, &forge))
    }

    pub fn board_list(&self, project: Option<&str>) -> R<Vec<BoardTask>> {
        let only = match project.filter(|p| !p.trim().is_empty()) {
            Some(p) => Some(self.find_project(p)?.id),
            None => None,
        };
        let places = self.places();
        let done = self.done_refs(&places);
        let forge = self.m().forge.clone();
        Ok(places
            .iter()
            .filter(|pl| only.as_ref().is_none_or(|id| &pl.project.id == id))
            .flat_map(|pl| {
                board::load_all(&pl.dir)
                    .into_iter()
                    .map(|l| self.to_task(pl, &l, &done, &forge))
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

    pub fn board_history(&self, r: &str) -> Vec<Change> {
        self.store
            .get(&format!("board.history:{r}"))
            .and_then(|v| serde_json::from_str(&v).ok())
            .unwrap_or_default()
    }

    fn record_task(&self, r: &str, changes: Vec<String>, new: bool) {
        if changes.is_empty() {
            return;
        }
        let mut history = if new { vec![] } else { self.board_history(r) };
        history.insert(
            0,
            Change {
                at: crate::util::now(),
                changes: changes
                    .into_iter()
                    .map(|s| s.chars().take(400).collect())
                    .collect(),
            },
        );
        history.truncate(100);
        if let Ok(data) = serde_json::to_string(&history) {
            self.store.set(&format!("board.history:{r}"), &data);
        }
    }

    fn edit<F: FnOnce(&mut Doc) -> R<()>>(&self, pl: &Place, id: &str, f: F) -> R<BoardTask> {
        let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut l = board::load_one(&pl.dir, id)?;
        let before = l.doc.clone();
        f(&mut l.doc)?;
        board::save(&l.path, &l.doc)?;
        self.record_task(&fmt_ref(&pl.slug, id), changes(&before, &l.doc), false);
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
        p.properties.apply(&mut doc)?;
        doc.set_status(p.status.unwrap_or_default());
        if let Some(refs) = &p.blocked_by {
            let refs = self.check_blockers(&pl, &id, refs)?;
            doc.set_list("blocked_by", &refs);
        }
        doc.set("created", Some(&now_date()));
        doc.body = p.body.unwrap_or_default().trim().to_string();
        doc.add_subtasks(&p.add_subtasks);
        board::save(&pl.dir.join(format!("{id}.md")), &doc)?;
        self.record_task(&fmt_ref(&pl.slug, &id), vec!["Created task".into()], true);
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
            p.properties.apply(d)?;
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
            if let Some(pr) = &p.pr {
                let pr = pr.trim().trim_start_matches('#');
                d.set("pr", Some(pr).filter(|v| !v.is_empty()));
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
        self.store.set(&format!("board.history:{}", t.ref_), "[]");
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
                plan: false,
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

#[cfg(test)]
mod tests {
    use super::*;
    use saturn_base::protocol::{ForgeItem, ForgeRepo};

    fn item(number: u64, repo: &str, branch: &str, updated_at: i64) -> ForgeItem {
        ForgeItem {
            kind: ForgeItemKind::Pr,
            forge: "gh".into(),
            repo: repo.into(),
            number,
            title: format!("PR {number}"),
            url: format!("https://github.com/{repo}/pull/{number}"),
            author: None,
            updated_at,
            draft: false,
            branch: Some(branch.into()),
            base: Some("main".into()),
            fork: false,
            additions: None,
            deletions: None,
            ci: Some(CiState::Pending),
            review: None,
            labels: vec![],
        }
    }

    fn forge() -> ForgeState {
        let repo = |name: &str, project: Option<&str>| ForgeRepo {
            forge: "gh".into(),
            name: name.into(),
            url: String::new(),
            clone_url: String::new(),
            ci: None,
            pushed_at: 0,
            project_id: project.map(String::from),
            attention: 0,
        };
        ForgeState {
            repos: vec![repo("me/app", Some("p1")), repo("me/other", None)],
            items: vec![
                item(3, "me/app", "feat", 10),
                item(4, "me/app", "feat", 20),
                item(5, "me/other", "feat", 30),
                item(6, "me/app", "fix", 5),
            ],
            ..Default::default()
        }
    }

    #[test]
    fn a_task_finds_its_pull_request_by_branch_number_or_url() {
        let f = forge();
        let b = |x: &str| vec![x.to_string()];
        assert_eq!(
            find_pr(&f, "p1", None, &b("feat")).map(|p| p.number),
            Some(4)
        );
        assert_eq!(find_pr(&f, "p1", None, &b("nope")), None);
        assert_eq!(find_pr(&f, "p2", None, &b("feat")), None);
        assert_eq!(
            find_pr(&f, "p1", Some("#6"), &b("feat")).map(|p| p.number),
            Some(6)
        );
        assert_eq!(find_pr(&f, "p1", Some("5"), &[]), None);
        let url = Some("https://github.com/me/other/pull/5/");
        assert_eq!(find_pr(&f, "p1", url, &[]).map(|p| p.number), Some(5));
    }

    #[test]
    fn checks_and_reviews_move_a_task_from_ci_to_mergeable() {
        use BoardStatus::*;
        let mut pr = find_pr(&forge(), "p1", Some("3"), &[]).unwrap();
        assert_eq!(pr_column(Doing, &pr), Ci);
        assert_eq!(pr_column(Backlog, &pr), Backlog);
        pr.ci = Some(CiState::Failure);
        assert_eq!(pr_column(Review, &pr), Ci);
        pr.ci = Some(CiState::Success);
        assert_eq!(pr_column(Doing, &pr), Mergeable);
        pr.review = Some(ReviewState::Required);
        assert_eq!(pr_column(Mergeable, &pr), Review);
        pr.review = Some(ReviewState::Approved);
        pr.ci = None;
        assert_eq!(pr_column(Ci, &pr), Mergeable);
        pr.draft = true;
        assert_eq!(pr_column(Doing, &pr), Doing);
    }
}
