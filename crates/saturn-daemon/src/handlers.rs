pub(crate) mod bots;
use std::collections::BTreeMap;
use std::sync::Arc;

use saturn_base::agents::with_installed;
use saturn_base::argv::{display, fill_template, quote, vars};
use saturn_base::config::{
    app_settings, patch_app, read_raw, resolve_machines, sub_table, update_config, write_raw,
};
use saturn_base::git::{branches, current_branch, default_branch};
use saturn_base::images::read_picture;
use saturn_base::pair::{local_only, pair_link, reach_url};
use saturn_base::paths::{basename, dirname, expand_home, home, join};
use saturn_base::protocol::*;
use saturn_base::token::read_token;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::core::{Core, R, StartInput, VERSION};
use crate::util::{exists, id, locate, now, title_from};

fn p<T: DeserializeOwned>(v: Value) -> R<T> {
    Ok(serde_json::from_value(v)?)
}

fn ok<T: serde::Serialize>(v: T) -> R<Value> {
    Ok(serde_json::to_value(v)?)
}

#[derive(Deserialize)]
struct Id {
    id: String,
}

#[derive(Deserialize)]
struct ImageFile {
    id: String,
    path: String,
}

#[derive(Deserialize)]
struct BoardList {
    project: Option<String>,
    session: Option<String>,
}

/// `session` is set when an agent calls through its MCP tools: it gives the home project, the task it was sent for,
/// and holds it back from marking anything done.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BoardGet {
    #[serde(rename = "ref")]
    ref_: Option<String>,
    session: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BoardCreate {
    #[serde(flatten)]
    properties: crate::board::Properties,
    project: Option<String>,
    session: Option<String>,
    title: String,
    body: Option<String>,
    status: Option<BoardStatus>,
    blocked_by: Option<Vec<String>>,
    #[serde(default)]
    subtasks: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BoardUpdate {
    #[serde(flatten)]
    properties: crate::board::Properties,
    #[serde(rename = "ref")]
    ref_: Option<String>,
    session: Option<String>,
    title: Option<String>,
    status: Option<BoardStatus>,
    body: Option<String>,
    blocked_by: Option<Vec<String>>,
    #[serde(default)]
    add_subtasks: Vec<String>,
    pr: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BoardSubtask {
    #[serde(rename = "ref")]
    ref_: String,
    index: usize,
    text: Option<String>,
    done: Option<bool>,
    #[serde(default)]
    remove: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BoardSend {
    #[serde(rename = "ref")]
    ref_: String,
    index: usize,
    agent: String,
    model: Option<String>,
    repo: Option<String>,
    branch: Option<String>,
    access: Option<Access>,
}

#[derive(Deserialize)]
struct BoardReview {
    session: String,
    note: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BoardRef {
    #[serde(rename = "ref")]
    ref_: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProjectsAdd {
    name: Option<String>,
    #[serde(default)]
    paths: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProjectsUpdate {
    id: String,
    name: Option<String>,
    #[serde(default, deserialize_with = "double_option")]
    wiki: Option<Option<String>>,
    paths: Option<Vec<String>>,
    hidden: Option<Vec<String>>,
}

fn double_option<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<Option<Option<T>>, D::Error> {
    Ok(Some(Option::deserialize(d)?))
}

#[derive(Deserialize)]
struct IdRepo {
    id: String,
    repo: Option<String>,
}

#[derive(Deserialize)]
struct Archived {
    archived: Option<bool>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SessionsCreate {
    project_id: String,
    repo: Option<String>,
    branch: Option<String>,
    kind: SessionKind,
    command: Option<String>,
    title: Option<String>,
}

#[derive(Deserialize)]
struct Rename {
    id: String,
    title: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorktreesSet {
    cleanup: Option<bool>,
    idle_days: Option<u32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Import {
    path: Option<String>,
    #[serde(default)]
    dry_run: bool,
}

#[derive(Deserialize)]
struct Archive {
    id: String,
    archived: bool,
}

#[derive(Deserialize)]
struct View {
    id: String,
    view: SessionView,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Search {
    #[serde(default)]
    settled_only: bool,
    query: String,
    project_id: Option<String>,
    limit: Option<f64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Settle {
    id: String,
    notes: Option<String>,
    dry_run: Option<bool>,
}

#[derive(Deserialize)]
struct Size {
    id: String,
    cols: f64,
    rows: f64,
}

#[derive(Deserialize)]
struct Input {
    id: String,
    data: String,
}

#[derive(Deserialize)]
struct ChatSend {
    upload: Option<String>,
    id: String,
    text: String,
    #[serde(default)]
    images: Vec<ImageUpload>,
}

#[derive(Deserialize)]
struct ChatSwitch {
    id: String,
    agent: String,
    model: Option<String>,
}

#[derive(Deserialize)]
struct Answer {
    id: String,
    approval: String,
    answers: ChatAnswers,
    #[serde(default)]
    secret: Vec<String>,
}

#[derive(Deserialize)]
struct Approve {
    id: String,
    approval: String,
    decision: ApprovalDecision,
}

#[derive(Deserialize)]
struct TasksStart {
    parent: String,
    agent: String,
    prompt: String,
    model: Option<String>,
    title: Option<String>,
    branch: Option<String>,
}

#[derive(Deserialize)]
struct TasksGet {
    id: String,
    checkout: Option<bool>,
    wait: Option<f64>,
}

#[derive(Deserialize)]
struct Parent {
    parent: String,
}

#[derive(Deserialize)]
struct Text {
    id: String,
    text: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ConfigRepo {
    project_id: String,
    repo: Option<String>,
    branch: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ConfigWrite {
    project_id: String,
    repo: Option<String>,
    content: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Preview {
    agent: String,
    model: String,
    prompt: String,
    #[serde(default)]
    attachments: Vec<Attachment>,
    access: Option<Access>,
    effort: Option<Effort>,
}

#[derive(Deserialize)]
struct Endpoint {
    endpoint: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ComposeStart {
    project_id: String,
    repo: Option<String>,
    branch: Option<String>,
    agent: String,
    model: String,
    prompt: String,
    #[serde(default)]
    attachments: Vec<Attachment>,
    #[serde(default)]
    images: Vec<ImageUpload>,
    #[serde(default)]
    files: Vec<FileUpload>,
    upload: Option<String>,
    view: Option<SessionView>,
    access: Option<Access>,
    effort: Option<Effort>,
    /// A worktree of its own on a new branch from `base` (or the default branch); `branch` is then left out.
    #[serde(default)]
    worktree: bool,
    base: Option<String>,
}

#[derive(Deserialize)]
struct ChatAccess {
    id: String,
    access: Access,
}

#[derive(Deserialize)]
struct ChatEffort {
    id: String,
    effort: Option<Effort>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct EditorOpen {
    session_id: String,
    file: String,
    line: Option<f64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SessionName {
    session_id: String,
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SessionOnly {
    session_id: String,
}

#[derive(Deserialize)]
struct Refresh {
    refresh: Option<bool>,
}

#[derive(Deserialize)]
struct Since {
    #[serde(default, rename = "bySession")]
    by_session: bool,
    since: i64,
    points: Option<i64>,
}

#[derive(Deserialize)]
struct KeysSet {
    #[serde(default)]
    bindings: Value,
    #[serde(default)]
    custom: Value,
}

#[derive(Deserialize)]
struct MachineAdd {
    name: String,
    url: String,
    token: String,
    icon: Option<String>,
}

#[derive(Deserialize)]
struct Name {
    name: String,
}

#[derive(Deserialize)]
struct SyncExport {
    parts: Vec<SyncPart>,
}

#[derive(Deserialize)]
struct SyncImport {
    bundle: SyncBundle,
}

fn machine_token_file(c: &Core, name: &str) -> std::path::PathBuf {
    c.paths
        .config
        .join("machines")
        .join(format!("{name}.token"))
}

fn machines_changed(c: &Core) -> Vec<MachineInfo> {
    let list = resolve_machines(&c.config().machines);
    c.emit("machines.changed", &list);
    list
}

#[derive(Deserialize)]
struct SnapshotWrite {
    session: String,
    name: String,
    data: String,
    #[serde(default)]
    append: bool,
    offset: Option<u64>,
    eof: Option<bool>,
}

#[derive(Deserialize)]
struct SnapshotRef {
    session: String,
    name: String,
}

#[derive(Deserialize)]
struct SessionRef {
    session: String,
}

#[derive(Deserialize)]
struct AppSet {
    patch: serde_json::Map<String, Value>,
}

#[derive(Deserialize)]
struct PluginSet {
    id: String,
    active: bool,
}

#[derive(Deserialize)]
struct PluginCreate {
    id: String,
    kind: PluginKind,
}

#[derive(Deserialize)]
struct WikiPath {
    path: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WikiWrite {
    path: String,
    text: String,
    #[serde(default)]
    updated_at: Option<i64>,
}

#[derive(Deserialize)]
struct SkillName {
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WikiSetup {
    #[serde(default, deserialize_with = "double_option")]
    maintainer_model: Option<Option<String>>,
    pr_auto: Option<bool>,
    path: String,
    #[serde(default, deserialize_with = "double_option")]
    remote: Option<Option<String>>,
    #[serde(default, deserialize_with = "double_option")]
    sync_at: Option<Option<String>>,
    #[serde(default, deserialize_with = "double_option")]
    maintainer_run: Option<Option<String>>,
    #[serde(default, deserialize_with = "double_option")]
    maintainer_at: Option<Option<String>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ServicesAction {
    session_id: String,
    action: ServiceAction,
    service: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ServicesLogs {
    session_id: String,
    service: String,
    since: Option<String>,
    tail: Option<f64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ServicesShell {
    session_id: String,
    service: String,
}

#[derive(Deserialize)]
struct ForgeOpen {
    forge: String,
    repo: String,
    number: u64,
    mode: String,
}

#[derive(Deserialize)]
struct ForgeRef {
    forge: String,
    repo: String,
    number: u64,
}

#[derive(Deserialize)]
struct ForgeClone {
    forge: String,
    repo: String,
    dir: Option<String>,
}

#[derive(Deserialize)]
struct ProjectsClone {
    url: String,
    dir: Option<String>,
}

fn wiki_root(c: &Core) -> R<String> {
    match c.config().wiki.path {
        Some(p) if exists(&p) => Ok(p),
        _ => anyhow::bail!("set up the wiki first"),
    }
}

fn set_or_remove(t: &mut toml::Table, key: &str, v: Option<String>) {
    match v.filter(|s| !s.is_empty()) {
        Some(s) => {
            t.insert(key.into(), toml::Value::String(s));
        }
        None => {
            t.remove(key);
        }
    }
}

#[derive(Deserialize)]
struct UpdateCheck {
    check: Option<bool>,
    /// Switches the channel, which checks it right away.
    channel: Option<String>,
}

#[derive(Deserialize)]
struct UpdateRun {
    channel: Option<String>,
}

#[derive(Deserialize)]
struct UpdateAgent {
    name: String,
}

impl Core {
    pub async fn handle(self: Arc<Self>, method: &str, params: Value) -> R<Value> {
        self.handle_client(method, params, &Default::default())
            .await
    }

    pub(crate) async fn handle_client(
        self: Arc<Self>,
        method: &str,
        params: Value,
        uploads: &crate::uploads::Uploads,
    ) -> R<Value> {
        let c = &*self;
        match method {
            "hello" => {
                let cfg = c.config();
                ok(Hello {
                    protocol: PROTOCOL_VERSION,
                    version: VERSION.into(),
                    machine: cfg.machine,
                    home: home().to_string_lossy().into_owned(),
                    editor: cfg.editor,
                    commit: saturn_base::update::running_build(&c.paths).map(|b| b.commit),
                })
            }

            "projects.list" => ok(c.store.projects()),
            "projects.add" | "projects.create" => {
                use saturn_tools::settle::slug;
                let mut a: ProjectsAdd = p(params)?;
                // Board references and the wiki use the project slug as their namespace.
                static CREATE: std::sync::Mutex<()> = std::sync::Mutex::new(());
                let guard = CREATE.lock().unwrap_or_else(|e| e.into_inner());
                if method == "projects.create" {
                    let name = a.name.as_deref().unwrap_or_default().trim();
                    if !name.chars().any(char::is_alphanumeric)
                        || name.chars().count() > 80
                        || name.chars().any(char::is_control)
                    {
                        anyhow::bail!(
                            "Enter a project name of up to 80 characters with a letter or number"
                        );
                    }
                    let key = slug(name);
                    if let Some(other) = c.store.projects().iter().find(|p| slug(&p.name) == key) {
                        anyhow::bail!(
                            "This board name is already used by {}. Choose another name.",
                            other.name
                        );
                    }
                    if a.paths.is_empty() {
                        let root = c.paths.data.join("workspaces");
                        std::fs::create_dir_all(&root)?;
                        let path = root.join(key);
                        if let Err(e) = std::fs::create_dir(&path) {
                            if e.kind() == std::io::ErrorKind::AlreadyExists {
                                anyhow::bail!(
                                    "{} already exists. Choose the folder to reopen it.",
                                    path.display()
                                );
                            }
                            return Err(e.into());
                        }
                        a.paths.push(path.to_string_lossy().into_owned());
                    }
                }
                if a.paths.is_empty() {
                    anyhow::bail!("a project needs at least one folder");
                }
                let mut repos = Vec::new();
                for raw in &a.paths {
                    let path = expand_home(raw);
                    if !exists(&path) {
                        anyhow::bail!("{path} does not exist");
                    }
                    if method == "projects.create" && !std::path::Path::new(&path).is_dir() {
                        anyhow::bail!("{path} is not a folder");
                    }
                    repos.push(Repo::at(&path));
                }
                let name = a
                    .name
                    .map(|n| n.trim().to_string())
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| repos[0].name.clone());
                let pr = Project {
                    id: id(),
                    name,
                    repos,
                    wiki: None,
                    created_at: now(),
                    hidden: vec![],
                };
                c.store.save_project(&pr);
                drop(guard);
                c.emit("project.changed", &pr);
                if c.m().forge.fetched_at.is_some() {
                    c.relink_forge();
                }
                ok(pr)
            }
            "projects.update" => {
                let a: ProjectsUpdate = p(params)?;
                let mut pr = c.project(&a.id)?;
                if let Some(n) = a.name {
                    let t = n.trim();
                    if !t.is_empty() {
                        pr.name = t.into();
                    }
                }
                if let Some(w) = a.wiki {
                    pr.wiki = w.filter(|w| !w.is_empty()).map(|w| expand_home(&w));
                }
                if let Some(paths) = a.paths {
                    pr.repos = paths
                        .iter()
                        .map(|raw| Repo::at(&expand_home(raw)))
                        .collect();
                }
                if let Some(h) = a.hidden {
                    pr.hidden = h;
                }
                c.store.save_project(&pr);
                c.emit("project.changed", &pr);
                ok(pr)
            }
            "projects.remove" => {
                let a: Id = p(params)?;
                for s in c
                    .store
                    .all_sessions()
                    .into_iter()
                    .filter(|x| x.project_id == a.id)
                {
                    c.pty.kill(&s.id);
                    c.chat.forget(&s.id);
                    c.patch(&s.id, |x| x.archived = true);
                }
                c.store.remove_project(&a.id);
                c.emit("project.removed", &json!({ "id": a.id }));
                Ok(Value::Null)
            }
            "projects.branches" => {
                let a: IdRepo = p(params)?;
                let r = c.repo_path(&c.project(&a.id)?, a.repo.as_deref())?;
                ok(json!({
                    "current": current_branch(&r.path),
                    "default": default_branch(&r.path),
                    "branches": branches(&r.path),
                }))
            }
            "projects.clone" => {
                let a: ProjectsClone = p(params)?;
                ok(c.project_clone(&a.url, a.dir.as_deref()).await?)
            }

            "sessions.list" => {
                let a: Archived = p(params)?;
                ok(c.store.sessions(a.archived.unwrap_or(false)))
            }
            "design.history" | "design.read" | "design.save" | "design.propose"
            | "design.proposals" | "design.preview" | "design.dismiss" => {
                crate::design::handle(c, params, method)
            }
            "sessions.shellHere" => {
                let a: Id = p(params)?;
                let source = c.session(&a.id)?;
                anyhow::ensure!(!source.archived, "Session is archived");
                let project = c.project(&source.project_id)?;
                ok(c.start(
                    &project,
                    StartInput {
                        repo: Some(source.repo),
                        cwd: Some(source.cwd),
                        title: format!("Shell · {}", source.title),
                        ..Default::default()
                    },
                )?)
            }
            "sessions.create" => {
                let a: SessionsCreate = p(params)?;
                let project = c.project(&a.project_id)?;
                if a.kind == SessionKind::Agent {
                    anyhow::bail!("use compose.start for agent sessions");
                }
                let inner = a
                    .command
                    .as_ref()
                    .map(|cmd| vec![c.config().shell, "-lc".into(), cmd.clone()]);
                let title = a.title.unwrap_or_else(|| {
                    a.command
                        .as_deref()
                        .map(|x| title_from(x, 60))
                        .unwrap_or_else(|| "shell".into())
                });
                ok(c.start(
                    &project,
                    StartInput {
                        repo: a.repo,
                        branch: a.branch,
                        kind: Some(a.kind),
                        inner,
                        title,
                        ..Default::default()
                    },
                )?)
            }
            "sessions.changes" => {
                let a: Id = p(params.clone())?;
                let cwd = c.session(&a.id)?.cwd;
                let path = params["path"].as_str().map(str::to_owned);
                tokio::task::spawn_blocking(move || crate::changes::review(&cwd, path)).await?
            }
            "sessions.rename" => {
                let a: Rename = p(params)?;
                let t = a.title.trim().to_string();
                let old = c.session(&a.id)?.title;
                ok(c.patch(&a.id, |s| {
                    s.title_locked = !t.is_empty();
                    s.title = if t.is_empty() { old } else { t };
                }))
            }
            "sessions.archive" => {
                let a: Archive = p(params)?;
                if a.archived {
                    c.workers.revoke(&a.id).await;
                    c.pty.kill(&a.id);
                    c.chat.forget(&a.id);
                    c.archive_tasks(&a.id);
                } else {
                    c.restore_session_worktree(&c.session(&a.id)?)?;
                }
                let s = c.patch(&a.id, |s| s.archived = a.archived);
                if a.archived {
                    let me = self.clone();
                    tokio::task::spawn_blocking(move || me.clean_worktrees(false));
                }
                ok(s)
            }
            "sessions.kill" => {
                let a: Id = p(params)?;
                c.pty.kill(&a.id);
                let me = self.clone();
                tokio::spawn(async move { me.chat.stop(&a.id).await });
                Ok(Value::Null)
            }
            "sessions.restart" => {
                let a: Id = p(params)?;
                let s = c.session(&a.id)?;
                if s.view == SessionView::Chat {
                    c.restore_session_worktree(&s)?;
                    return ok(c.patch(&a.id, |x| x.archived = false));
                }
                if c.pty.has(&a.id) {
                    anyhow::bail!("session is still running");
                }
                c.restore_session_worktree(&s)?;
                if !exists(&s.cwd) {
                    anyhow::bail!("{} no longer exists", s.cwd);
                }
                c.spawn(&c.with_pending_setup(&s), &BTreeMap::new())?;
                ok(c.patch(&a.id, |x| {
                    x.status = SessionStatus::Running;
                    x.exit_code = None;
                    x.last_activity = now();
                    x.archived = false;
                }))
            }
            "sessions.view" => {
                let a: View = p(params)?;
                ok(c.switch_view(&a.id, a.view).await?)
            }
            "sessions.search" => {
                let a: Search = p(params)?;
                let limit = a.limit.unwrap_or(100.0).clamp(1.0, 500.0) as i64;
                ok(c.store
                    .search(&a.query, a.project_id.as_deref(), limit, a.settled_only))
            }
            "sessions.settle" => {
                let a: Settle = p(params)?;
                ok(c.settle(
                    &a.id,
                    a.notes.as_deref().unwrap_or(""),
                    a.dry_run.unwrap_or(false),
                )?)
            }

            "import.t3" => {
                let a: Import = p(params)?;
                let me = self.clone();
                ok(tokio::task::spawn_blocking(move || {
                    let path = a.path.as_deref().map(expand_home);
                    me.import_t3(path.as_deref(), a.dry_run)
                })
                .await??)
            }

            "pty.attach" => {
                let a: Size = p(params)?;
                c.session(&a.id)?;
                c.pty.resize(&a.id, a.cols, a.rows);
                ok(json!({ "scrollback": c.pty.scrollback(&a.id) }))
            }
            "pty.detach" => Ok(Value::Null),
            "pty.input" => {
                let a: Input = p(params)?;
                c.pty.write(&a.id, &a.data);
                Ok(Value::Null)
            }
            "pty.resize" => {
                let a: Size = p(params)?;
                c.pty.resize(&a.id, a.cols, a.rows);
                Ok(Value::Null)
            }

            "chat.suggestions" => {
                #[derive(Deserialize)]
                struct Choice {
                    id: String,
                    enabled: bool,
                }
                let a: Choice = p(params)?;
                let _guard = c.chat_lifecycle.lock().await;
                let s = c.session(&a.id)?;
                anyhow::ensure!(
                    !s.archived
                        && s.view == SessionView::Chat
                        && matches!(s.driver, Some(ChatDriver::Claude | ChatDriver::Codex)),
                    "Suggestions need Claude Code or Codex chat"
                );
                let key = format!("suggestions:{}", a.id);
                if c.store.get(&key).is_some() != a.enabled {
                    anyhow::ensure!(
                        !c.worker_load().contains(&a.id),
                        "Wait for this turn to finish"
                    );
                    c.chat.stop(&a.id).await;
                    if a.enabled {
                        c.store.set(&key, "1");
                    } else {
                        c.store.del(&key);
                    }
                    c.chat.set_suggestions(&a.id, a.enabled);
                }
                ok(a.enabled)
            }
            "chat.get" => {
                let a: Id = p(params)?;
                let _guard = c.chat_lifecycle.lock().await;
                let session = c.session(&a.id)?;
                c.chat.set_suggestions(
                    &a.id,
                    c.store.get(&format!("suggestions:{}", a.id)).is_some(),
                );
                ok(c.chat.state(&session))
            }
            "workers.receive" => crate::workers::receive(c, params).await,
            "workers.capacity" => {
                let (cpu, free) = saturn_forge::usage::worker_resources();
                let available = if let Some(hash) = params["base"].as_str() {
                    anyhow::ensure!(
                        matches!(hash.len(), 40 | 64)
                            && hash.bytes().all(|b| b.is_ascii_hexdigit()),
                        "Invalid Git commit"
                    );
                    let project = c.project(params["projectId"].as_str().unwrap_or_default())?;
                    let repo = c.repo_path(&project, None)?;
                    Some(
                        saturn_base::git::try_git(
                            &repo.path,
                            &["--no-lazy-fetch", "cat-file", "-t", hash],
                        )
                        .as_deref()
                            == Some("commit"),
                    )
                } else {
                    None
                };
                ok(
                    json!({"active":c.worker_load().len(),"cpu":cpu,"freeMiB":free,"available":available}),
                )
            }
            "chat.statuses" => ok(c.chat.statuses()),
            "push.missed" => ok(c.push.missed(p(params["after"].clone())?)),
            "push.resolve" => ok(c.push.apple.resolve(&p::<Id>(params)?.id)),
            "push.key" => ok(json!({ "key": c.push.public_key() })),
            "push.register" => {
                c.push.register(p(params)?)?;
                Ok(Value::Null)
            }
            "push.unregister" => {
                let a: Endpoint = p(params)?;
                c.push.unregister(&a.endpoint);
                Ok(Value::Null)
            }
            "push.test" => {
                let a: Endpoint = p(params)?;
                c.push.test(&a.endpoint).await?;
                Ok(Value::Null)
            }
            // The caller already holds the token, so handing it back gives nothing away.
            "pair.link" => {
                let (host, port) = c.m().listen.clone();
                let url = reach_url(&host, port);
                let token = read_token(&c.paths)
                    .ok_or_else(|| anyhow::anyhow!("saturnd has no token yet"))?;
                let link = pair_link(&url, &token);
                let svg = qrcode::QrCode::new(link.as_bytes())?
                    .render::<qrcode::render::svg::Color>()
                    .min_dimensions(220, 220)
                    .quiet_zone(true)
                    .build();
                ok(json!({ "url": url, "link": link, "svg": svg, "localOnly": local_only(&url) }))
            }
            "chat.branch" => {
                #[derive(Deserialize)]
                struct Branch {
                    id: String,
                    message: String,
                    before: bool,
                }
                let a: Branch = p(params)?;
                ok(c.branch_chat(&a.id, &a.message, a.before).await?)
            }
            "chat.access" => {
                let a: ChatAccess = p(params)?;
                ok(c.set_chat_access(&a.id, a.access).await?)
            }
            "chat.effort" => {
                let a: ChatEffort = p(params)?;
                ok(c.set_chat_effort(&a.id, a.effort).await?)
            }
            "chat.limited" => ok(c
                .store
                .entries("limited:")
                .into_iter()
                .map(|(key, _)| key[8..].to_string())
                .collect::<Vec<_>>()),
            "chat.resume" => crate::resume::settings(c, p(params)?).await,
            "chat.context" => {
                let a: Id = p(params)?;
                c.session(&a.id)?;
                Ok(c.store
                    .get(&format!("context:{}", a.id))
                    .and_then(|v| serde_json::from_str(&v).ok())
                    .unwrap_or(Value::Null))
            }
            "chat.compact" => {
                let a: Id = p(params)?;
                let _guard = c.chat_lifecycle.lock().await;
                let s = c.session(&a.id)?;
                anyhow::ensure!(
                    !s.archived && s.view == SessionView::Chat && !c.chat.busy(&s.id),
                    "Choose an idle chat"
                );
                c.chat_command(&s)?;
                c.chat.compact(&s).await?;
                ok(true)
            }
            "chat.rewindFiles" => {
                let request = p(params)?;
                let _guard = c.chat_lifecycle.lock().await;
                crate::turns::rewind(c, request)
            }
            "chat.restoreFile" => {
                let request = p(params)?;
                let _guard = c.chat_lifecycle.lock().await;
                crate::turns::restore(c, request)
            }
            "chat.savePlan" => {
                #[derive(Deserialize)]
                struct SavePlan {
                    id: String,
                    filename: String,
                    text: String,
                }
                let a: SavePlan = p(params)?;
                crate::turns::save_plan(&c.session(&a.id)?, &a.filename, &a.text)
            }
            "chat.turns" => {
                let a: Id = p(params)?;
                c.session(&a.id)?;
                ok(crate::turns::history(c, &a.id))
            }
            "chat.send" | "chat.plan" => {
                let a: ChatSend = p(params)?;
                if a.text.trim().is_empty() && a.images.is_empty() && a.upload.is_none() {
                    anyhow::bail!("write a message first");
                }
                let s = c.session(&a.id)?;
                if s.view != SessionView::Chat {
                    anyhow::bail!("this session is shown as a terminal");
                }
                let mut prompt = saturn_chat::driver::Prompt {
                    plan: method == "chat.plan",
                    text: a.text.trim().to_string(),
                    images: c.upload(&a.images)?,
                };
                if let Some(token) = &a.upload {
                    for path in uploads.attach_to_chat(&c.paths.state, &s.id, token)? {
                        prompt.text.push_str(&format!("\nAttached file: {path}"));
                    }
                }
                if s.archived {
                    c.restore_session_worktree(&s)?;
                    c.patch(&a.id, |x| x.archived = false);
                }
                c.chat_setup(&s).await;
                c.orchestrator.user_wrote(&s.id);
                c.send_chat(&s.id, prompt).await?;
                Ok(Value::Null)
            }
            "images.get" => {
                let a: Id = p(params)?;
                ok(c.images.read(&a.id)?)
            }
            "images.file" => {
                let a: ImageFile = p(params)?;
                let s = c.session(&a.id)?;
                let path = if a.path.starts_with("~/") {
                    expand_home(&a.path)
                } else {
                    a.path
                };
                let path = std::path::Path::new(&s.cwd).join(path);
                ok(read_picture(&path)?)
            }
            "chat.switch" => {
                let a: ChatSwitch = p(params)?;
                c.workers.revoke(&a.id).await;
                ok(c.switch_chat(&a.id, &a.agent, a.model).await?)
            }
            "chat.approve" => {
                let a: Approve = p(params)?;
                c.chat.approve(&a.id, &a.approval, a.decision);
                Ok(Value::Null)
            }
            "chat.answer" => {
                let a: Answer = p(params)?;
                c.chat.answer(&a.id, &a.approval, a.answers, &a.secret);
                Ok(Value::Null)
            }
            "chat.interrupt" => {
                let a: Id = p(params)?;
                c.chat.interrupt(&a.id);
                Ok(Value::Null)
            }

            "workers.queue" | "workers.pending" | "workers.enqueue" | "workers.dismiss"
            | "workers.cancel" | "workers.resume" | "workers.start" | "workers.list"
            | "workers.send" | "workers.jobs" | "workers.configure" | "workers.result" => {
                c.workers.handle(c, method, params).await
            }
            "tasks.start" => {
                let a: TasksStart = p(params)?;
                let parent = c.session(&a.parent)?;
                if a.prompt.trim().is_empty() {
                    anyhow::bail!("the task needs a prompt");
                }
                let agents: Vec<AgentDef> = c
                    .config()
                    .agents
                    .into_iter()
                    .filter(|x| x.chat.is_some())
                    .collect();
                if !agents.iter().any(|x| x.name == a.agent) {
                    let names: Vec<&str> = agents.iter().map(|x| x.name.as_str()).collect();
                    anyhow::bail!(
                        "{} cannot run as a task; these can: {}",
                        a.agent,
                        names.join(", ")
                    );
                }
                let mut depth = 0;
                let mut up = parent.parent_id.clone();
                while let Some(u) = up {
                    depth += 1;
                    up = c.store.session(&u).and_then(|s| s.parent_id);
                }
                if depth >= 2 {
                    anyhow::bail!("a task cannot start tasks more than two levels down");
                }
                let prompt = a.prompt.trim().to_string();
                let (branch, cwd) = match a.branch.filter(|b| !b.is_empty()) {
                    Some(b) => (Some(b), None),
                    None => (None, Some(parent.cwd.clone())),
                };
                let s = c.start_chat(
                    &c.project(&parent.project_id)?,
                    StartInput {
                        repo: Some(parent.repo.clone()),
                        branch,
                        cwd,
                        kind: Some(SessionKind::Agent),
                        title: a
                            .title
                            .map(|t| t.trim().to_string())
                            .filter(|t| !t.is_empty())
                            .unwrap_or_else(|| title_from(&a.prompt, 60)),
                        agent: Some(a.agent),
                        model: a.model.filter(|m| !m.is_empty()),
                        prompt: Some(prompt.clone()),
                        access: Some(parent.access),
                        parent_id: Some(parent.id.clone()),
                        ..Default::default()
                    },
                    saturn_chat::driver::Prompt {
                        plan: false,
                        text: prompt,
                        images: vec![],
                    },
                )?;
                ok(c.task(&s))
            }
            "tasks.get" => {
                let a: TasksGet = p(params)?;
                let task = match a.wait.filter(|w| *w > 0.0) {
                    Some(w) => c.wait_task(&a.id, w.min(3600.0)).await?,
                    None => c.task(&c.session(&a.id)?),
                };
                let mut value = ok(&task)?;
                if a.checkout == Some(true)
                    && matches!(task.status, TaskStatus::Done | TaskStatus::Failed)
                    && let Ok(session) = c.session(&a.id)
                    && let Some(info) = crate::workers::checkout(&session.cwd).await
                {
                    value["checkout"] = ok(info)?;
                }
                Ok(value)
            }
            "tasks.list" => {
                let a: Parent = p(params)?;
                let mut list: Vec<Session> = c
                    .store
                    .all_sessions()
                    .into_iter()
                    .filter(|s| s.parent_id.as_deref() == Some(a.parent.as_str()))
                    .collect();
                list.sort_by_key(|s| s.created_at);
                ok(list.iter().map(|s| c.task(s)).collect::<Vec<_>>())
            }
            "tasks.send" => {
                let a: Text = p(params)?;
                let s = c.session(&a.id)?;
                if s.parent_id.is_none() {
                    anyhow::bail!("that session is not a task");
                }
                if s.archived {
                    anyhow::bail!("that task was archived");
                }
                c.m().stopped.remove(&s.id);
                c.send_chat(
                    &s.id,
                    saturn_chat::driver::Prompt {
                        plan: false,
                        text: a.text,
                        images: vec![],
                    },
                )
                .await?;
                ok(c.task(&s))
            }
            "tasks.stop" => {
                let a: Id = p(params)?;
                c.m().stopped.insert(a.id.clone());
                c.chat.interrupt(&a.id);
                let me = self.clone();
                let sid = a.id.clone();
                tokio::spawn(async move { me.chat.stop(&sid).await });
                ok(c.task(&c.session(&a.id)?))
            }

            "board.list" => {
                let a: BoardList = p(params)?;
                let home = c.board_home(a.session.as_deref())?.map(|h| h.id);
                ok(c.board_list(a.project.as_deref().or(home.as_deref()))?)
            }
            "board.history" => {
                let a: BoardGet = p(params)?;
                let task = c.board_get(&a.ref_.unwrap_or_default(), None)?;
                ok(c.board_history(&task.ref_))
            }
            "board.get" => {
                let a: BoardGet = p(params)?;
                let home = c.board_home(a.session.as_deref())?;
                match (a.ref_.filter(|r| !r.trim().is_empty()), &a.session) {
                    (Some(r), _) => ok(c.board_get(&r, home.as_ref())?),
                    (None, Some(sid)) => match c.board_for_session(sid) {
                        Some((t, _)) => ok(t),
                        None => anyhow::bail!(
                            "this conversation was not sent a task from the board; name one"
                        ),
                    },
                    (None, None) => anyhow::bail!("which task?"),
                }
            }
            "board.create" => {
                let a: BoardCreate = p(params)?;
                let project = match (
                    a.project.filter(|x| !x.trim().is_empty()),
                    c.board_home(a.session.as_deref())?,
                ) {
                    (Some(x), _) => c.find_project(&x)?,
                    (None, Some(h)) => h,
                    (None, None) => anyhow::bail!("which project?"),
                };
                ok(c.board_create(
                    &project,
                    &a.title,
                    crate::board::Patch {
                        properties: a.properties,
                        status: a.status,
                        body: a.body,
                        blocked_by: a.blocked_by,
                        add_subtasks: a.subtasks,
                        ..Default::default()
                    },
                )?)
            }
            "board.update" => {
                let a: BoardUpdate = p(params)?;
                let home = c.board_home(a.session.as_deref())?;
                let r = match (a.ref_.filter(|r| !r.trim().is_empty()), &a.session) {
                    (Some(r), _) => r,
                    (None, Some(sid)) => {
                        c.board_for_session(sid)
                            .map(|(t, _)| t.ref_)
                            .ok_or_else(|| {
                                anyhow::anyhow!(
                                    "this conversation was not sent a task from the board; name one"
                                )
                            })?
                    }
                    (None, None) => anyhow::bail!("which task?"),
                };
                ok(c.board_update(
                    &r,
                    home.as_ref(),
                    crate::board::Patch {
                        properties: a.properties,
                        title: a.title,
                        status: a.status,
                        body: a.body,
                        blocked_by: a.blocked_by,
                        add_subtasks: a.add_subtasks,
                        pr: a.pr,
                    },
                    a.session.is_some(),
                )?)
            }
            "board.subtask" => {
                let a: BoardSubtask = p(params)?;
                ok(c.board_subtask(
                    &a.ref_,
                    a.index,
                    crate::board::SubtaskEdit {
                        text: a.text,
                        done: a.done,
                        remove: a.remove,
                    },
                )?)
            }
            "board.send" => {
                let a: BoardSend = p(params)?;
                let (task, session) = c.board_send(
                    &a.ref_,
                    a.index,
                    crate::board::Send {
                        agent: a.agent,
                        model: a.model,
                        repo: a.repo,
                        branch: a.branch,
                        access: a.access,
                    },
                )?;
                ok(json!({ "task": task, "session": session }))
            }
            "board.review" => {
                let a: BoardReview = p(params)?;
                ok(c.board_review(&a.session, a.note.as_deref().unwrap_or(""))?)
            }
            "board.remove" => {
                let a: BoardRef = p(params)?;
                c.board_remove(&a.ref_)?;
                Ok(Value::Null)
            }

            "config.repo" => {
                let a: ConfigRepo = p(params)?;
                let pr = c.project(&a.project_id)?;
                let mut path = c.repo_path(&pr, a.repo.as_deref())?.path;
                if let Some(b) = a.branch.filter(|b| !b.is_empty()) {
                    let found = c.store.sessions(false).into_iter().find(|x| {
                        x.project_id == a.project_id
                            && x.branch.as_deref() == Some(b.as_str())
                            && a.repo
                                .as_deref()
                                .is_none_or(|r| r.is_empty() || x.repo == r)
                    });
                    if let Some(s) = found {
                        path = s.cwd;
                    }
                }
                ok(saturn_repo::repo_config::load_repo_config(&path))
            }
            "config.suggest" => {
                let a: ConfigRepo = p(params)?;
                let r = c.repo_path(&c.project(&a.project_id)?, a.repo.as_deref())?;
                let file = join(&r.path, "saturn.toml");
                let content = if exists(&file) {
                    std::fs::read_to_string(&file)?
                } else {
                    saturn_repo::repo_config::suggest_repo_config(&r.path)
                };
                ok(json!({ "path": file, "content": content }))
            }
            "config.write" => {
                let a: ConfigWrite = p(params)?;
                let r = c.repo_path(&c.project(&a.project_id)?, a.repo.as_deref())?;
                let body = if a.content.ends_with('\n') {
                    a.content
                } else {
                    a.content + "\n"
                };
                std::fs::write(join(&r.path, "saturn.toml"), body)?;
                ok(saturn_repo::repo_config::load_repo_config(&r.path))
            }

            "agents.list" => {
                let mut list = with_installed(&c.config().agents, None);
                saturn_chat::models::fill_models(&mut list).await;
                ok(list)
            }
            "compose.preview" => {
                let a: Preview = p(params)?;
                let chat = c
                    .config()
                    .agents
                    .into_iter()
                    .find(|x| x.name == a.agent)
                    .and_then(|x| x.chat);
                let prompt = if a.prompt.is_empty() {
                    "…"
                } else {
                    a.prompt.as_str()
                };
                let ref_ =
                    matches!(chat, Some(ChatDriver::Claude | ChatDriver::Pi)).then_some("<id>");
                let argv = c.agent_argv(
                    &a.agent,
                    &a.model,
                    prompt,
                    &a.attachments,
                    ref_,
                    a.access.unwrap_or(DEFAULT_ACCESS),
                    a.effort,
                )?;
                let shown = display(&argv);
                ok(json!({ "argv": argv, "display": shown }))
            }
            "bots.list" | "bots.save" | "bots.run" | "bots.delete" => {
                bots::handle(c, method, params)
            }
            m if m.starts_with("orchestrator.") => {
                crate::orchestrator::handle(self.clone(), m, params).await
            }
            "workspace.transfer" => {
                tokio::task::spawn_blocking(move || crate::transfer::handle(&self, params)).await?
            }
            "upload.begin" => {
                #[derive(Deserialize)]
                struct Begin {
                    files: Vec<crate::uploads::FileSpec>,
                }
                ok(uploads.begin(c.paths.state.clone(), p::<Begin>(params)?.files)?)
            }
            "upload.chunk" => {
                #[derive(Deserialize)]
                struct Chunk {
                    upload: String,
                    index: usize,
                    offset: u64,
                    data: String,
                }
                let a: Chunk = p(params)?;
                ok(uploads.append(&a.upload, a.index, a.offset, &a.data)?)
            }
            "upload.cancel" => {
                #[derive(Deserialize)]
                struct Cancel {
                    upload: String,
                }
                ok(uploads.cancel(&p::<Cancel>(params)?.upload))
            }
            "compose.start" | "compose.plan" => {
                let a: ComposeStart = p(params)?;
                if a.prompt.trim().is_empty()
                    && a.images.is_empty()
                    && a.files.is_empty()
                    && a.upload.is_none()
                {
                    anyhow::bail!("write a prompt first");
                }
                let (sid, attachments) = if let Some(token) = &a.upload {
                    anyhow::ensure!(a.files.is_empty(), "choose either inline or staged files");
                    let mut attachments = a.attachments.clone();
                    attachments.extend(uploads.finish(token)?);
                    (token.clone(), attachments)
                } else {
                    let sid = id();
                    let attachments =
                        c.attach_files(&sid, &a.attachments, &a.files)
                            .inspect_err(|_| {
                                let _ = saturn_tools::snapshots::clear(&c.paths.state, &sid);
                            })?;
                    (sid, attachments)
                };
                let r = compose_start(c, &a, &sid, &attachments, method == "compose.plan");
                if r.is_err() {
                    let _ = saturn_tools::snapshots::clear(&c.paths.state, &sid);
                }
                r
            }

            "composer.paths" => {
                #[derive(Deserialize)]
                #[serde(rename_all = "camelCase")]
                struct Paths {
                    session_id: Option<String>,
                    project_id: Option<String>,
                    path: String,
                }
                let a: Paths = p(params)?;
                let cwd = match (a.session_id, a.project_id) {
                    (Some(id), None) => c.session(&id)?.cwd,
                    (None, Some(id)) => c.repo_path(&c.project(&id)?, None)?.path,
                    _ => anyhow::bail!("Choose a project or a session"),
                };
                tokio::task::spawn_blocking(move || crate::editor::suggestions(&cwd, &a.path))
                    .await?
            }
            "editor.search" => {
                #[derive(Deserialize)]
                #[serde(rename_all = "camelCase")]
                struct Search {
                    session_id: String,
                    query: String,
                }
                let a: Search = p(params)?;
                crate::editor::search(&c.session(&a.session_id)?.cwd, &a.query).await
            }
            "editor.list" => {
                let a: crate::editor::FileRequest = p(params)?;
                crate::editor::list(&c.session(&a.session_id)?.cwd, &a.path)
            }
            "editor.read" | "editor.save" => {
                let a: crate::editor::FileRequest = p(params)?;
                crate::editor::access(&c.session(&a.session_id)?.cwd, a, method == "editor.save")
            }
            "editor.open" => {
                let a: EditorOpen = p(params)?;
                let s = c.session(&a.session_id)?;
                let abs = locate(a.file.strip_prefix("file://").unwrap_or(&a.file), &s.cwd);
                let line = a.line.map(|l| (l as i64).to_string());
                let inner = fill_template(
                    &c.config().editor,
                    &vars(&[
                        ("file", Some(&abs)),
                        ("line", Some(line.as_deref().unwrap_or("1"))),
                    ]),
                )?;
                let title = format!(
                    "{}{}",
                    basename(&abs),
                    line.as_ref().map(|l| format!(":{l}")).unwrap_or_default()
                );
                let cwd = if exists(&s.cwd) {
                    s.cwd.clone()
                } else {
                    dirname(&abs)
                };
                ok(c.start(
                    &c.project(&s.project_id)?,
                    StartInput {
                        repo: Some(s.repo),
                        kind: Some(SessionKind::Editor),
                        inner: Some(inner),
                        title,
                        cwd: Some(cwd),
                        ..Default::default()
                    },
                )?)
            }

            "tests.list" => {
                let a: SessionOnly = p(params)?;
                ok(c.store.runs(&a.session_id))
            }
            "tests.run" => {
                let a: SessionName = p(params)?;
                ok(c.run_tests(&a.session_id, &a.name)?)
            }
            "commands.run" => {
                let a: SessionName = p(params)?;
                let s = c.session(&a.session_id)?;
                let cmd = saturn_repo::repo_config::load_repo_config(&s.cwd)
                    .commands
                    .into_iter()
                    .find(|x| x.name == a.name)
                    .ok_or_else(|| anyhow::anyhow!("no command called {}", a.name))?;
                let line = match &cmd.dir {
                    Some(d) => format!("cd {} && {}", quote(d), cmd.run),
                    None => cmd.run.clone(),
                };
                ok(c.start(
                    &c.project(&s.project_id)?,
                    StartInput {
                        repo: Some(s.repo),
                        kind: Some(SessionKind::Command),
                        inner: Some(vec![c.config().shell, "-lc".into(), line]),
                        title: a.name,
                        cwd: Some(s.cwd),
                        ..Default::default()
                    },
                )?)
            }

            "android.latest" => ok(crate::android::latest(&c.paths.state.join("android")).await?),
            "android.read" => {
                #[derive(Deserialize)]
                struct Chunk {
                    sha256: String,
                    offset: u64,
                }
                let a: Chunk = p(params)?;
                ok(
                    crate::android::read(&c.paths.state.join("android"), &a.sha256, a.offset)
                        .await?,
                )
            }
            "update.status" => {
                let a: UpdateCheck = p(params)?;
                if let Some(ch) = &a.channel {
                    saturn_base::update::save_channel(
                        &c.paths,
                        &saturn_base::update::Channel::parse(ch)?,
                    )?;
                }
                if a.check.unwrap_or(false) || a.channel.is_some() {
                    self.check_updates().await;
                } else if c.updates_unchecked() && c.is_installed() {
                    let me = self.clone();
                    tokio::spawn(async move { me.check_updates().await });
                }
                ok(c.update_status())
            }
            "update.run" => {
                let a: UpdateRun = p(params)?;
                self.start_update(a.channel.as_deref(), false)?;
                ok(c.update_status())
            }
            "update.rollback" => {
                self.start_update(None, true)?;
                ok(c.update_status())
            }
            "update.agent" => {
                let a: UpdateAgent = p(params)?;
                let me = self.clone();
                tokio::spawn(async move {
                    if let Err(e) = me.update_agent(&a.name).await {
                        eprintln!("saturnd: updating {}: {e:#}", a.name);
                    }
                });
                ok(c.update_status())
            }

            "usage.get" => {
                let a: Refresh = p(params)?;
                ok(c.usage(a.refresh.unwrap_or(false)).await)
            }
            "usage.spend" => {
                let a: Since = p(params)?;
                ok(c.store.spend(a.since, a.by_session))
            }
            "usage.history" => {
                let a: Since = p(params)?;
                let points = a.points.unwrap_or(240).clamp(10, 2000);
                let bucket = ((now() - a.since) / points).max(60_000);
                ok(c.store.samples(a.since, bucket))
            }
            "keys.get" => ok(saturn_tools::keys::load_keys(&c.paths.config)),
            "keys.set" => {
                let a: KeysSet = p(params)?;
                let k = saturn_tools::keys::save_keys(&c.paths.config, &a.bindings, &a.custom)?;
                c.emit("keys.changed", &k);
                ok(k)
            }

            "worktrees.list" => {
                let me = self.clone();
                ok(tokio::task::spawn_blocking(move || me.worktrees()).await?)
            }
            "worktrees.set" => {
                let a: WorktreesSet = p(params)?;
                update_config(&c.paths.config, |raw| {
                    let t = sub_table(raw, &["worktrees"]);
                    if let Some(on) = a.cleanup {
                        t.insert("cleanup".into(), toml::Value::Boolean(on));
                    }
                    if let Some(d) = a.idle_days {
                        t.insert("idle_days".into(), toml::Value::Integer(d.into()));
                    }
                })?;
                let me = self.clone();
                ok(tokio::task::spawn_blocking(move || me.worktrees()).await?)
            }
            "worktrees.clean" => {
                let me = self.clone();
                let removed = tokio::task::spawn_blocking(move || me.clean_worktrees(true)).await?;
                ok(json!({ "removed": removed }))
            }
            "wiki.status" => ok(c.wiki_status()),
            "wiki.setup" => {
                let a: WikiSetup = p(params)?;
                let abs = expand_home(&a.path);
                saturn_tools::wiki::init_wiki(&abs, a.remote.flatten().as_deref())?;
                update_config(&c.paths.config, |raw| {
                    let h = home().to_string_lossy().into_owned();
                    let shown = match abs.strip_prefix(&format!("{h}/")) {
                        Some(rest) => format!("~/{rest}"),
                        None => abs.clone(),
                    };
                    sub_table(raw, &["wiki"]).insert("path".into(), toml::Value::String(shown));
                    if let Some(at) = a.sync_at {
                        set_or_remove(sub_table(raw, &["wiki", "sync"]), "at", at);
                    }
                    if a.maintainer_model.is_some()
                        || a.pr_auto.is_some()
                        || a.maintainer_run.is_some()
                        || a.maintainer_at.is_some()
                    {
                        let m = sub_table(raw, &["wiki", "maintainer"]);
                        if let Some(model) = a.maintainer_model {
                            set_or_remove(m, "model", model);
                        } else if a.maintainer_run.as_ref().is_some_and(|run| {
                            !run.as_ref().is_some_and(|cmd| cmd.contains("{model}"))
                        }) {
                            m.remove("model");
                        }
                        if let Some(enabled) = a.pr_auto {
                            m.insert("pr_auto".into(), toml::Value::Boolean(enabled));
                        }
                        if let Some(run) = a.maintainer_run {
                            set_or_remove(m, "run", run);
                        }
                        if let Some(at) = a.maintainer_at {
                            set_or_remove(m, "at", at);
                        }
                    }
                })?;
                c.ensure_wiki_project(&abs);
                let st = c.wiki_status();
                c.emit("wiki.changed", &st);
                ok(st)
            }
            "wiki.sync" => {
                let Some(path) = c.config().wiki.path else {
                    anyhow::bail!("set up the wiki first")
                };
                let at = chrono::Utc::now().format("%Y-%m-%dT%H:%M");
                c.run_sync(&path, &format!("wiki: sync {at}"));
                ok(c.wiki_status())
            }
            "wiki.maintain" => ok(c.maintain().await?),
            "chat.cacheIndex" => {
                let loaded: std::collections::HashSet<_> =
                    c.chat.loaded_ids().into_iter().collect();
                let saved = params["includeSaved"] == true;
                let sessions = c.store.sessions(false);
                let mut candidates = Vec::new();
                let mut active = Vec::new();
                for s in sessions {
                    if s.view != SessionView::Chat {
                        active.push(s.id);
                        continue;
                    }
                    if loaded.contains(&s.id)
                        || (saved
                            && s.ref_.is_some()
                            && matches!(
                                s.driver,
                                Some(ChatDriver::Claude | ChatDriver::Codex | ChatDriver::Pi)
                            ))
                    {
                        candidates.push(s.id.clone());
                    }
                    active.push(s.id);
                }
                ok((active, candidates))
            }
            "chat.cached" => {
                let saved = params["includeSaved"] == true;
                let a: Id = p(params)?;
                let session = c.session(&a.id)?;
                anyhow::ensure!(
                    !session.archived && session.view == SessionView::Chat,
                    "No active chat"
                );
                let chat = c.chat.clone();
                let mut snapshot =
                    tokio::task::spawn_blocking(move || chat.snapshot(&session, saved)).await?;
                if let Some(state) = &mut snapshot {
                    state.approvals.clear();
                    state.items.retain_mut(|item| match item {
                        ChatItem::User { images, .. } => {
                            *images = None;
                            true
                        }
                        ChatItem::Assistant { .. } => true,
                        _ => false,
                    });
                }
                ok(snapshot)
            }
            "hub.history.exclude" => {
                #[derive(Deserialize)]
                struct Change {
                    name: String,
                    session: String,
                    excluded: bool,
                }
                let a: Change = p(params)?;
                let key = c.relay.key(&a.name)?;
                c.archive
                    .lock()
                    .unwrap()
                    .set_excluded(&key, &a.session, a.excluded)?;
                if !a.excluded {
                    c.relay.reconcile();
                }
                ok(true)
            }
            "hub.history.read" | "hub.history.list" => {
                #[derive(Deserialize)]
                struct Query {
                    name: String,
                    session: Option<String>,
                    #[serde(rename = "includeExcluded")]
                    include_excluded: Option<bool>,
                }
                let a: Query = p(params)?;
                let key = c.relay.key(&a.name)?;
                let db = c.archive.lock().unwrap();
                if method == "hub.history.read" {
                    let id = a
                        .session
                        .ok_or_else(|| anyhow::anyhow!("Session required"))?;
                    let t = db
                        .read(saturn_hub::personal(&key), &id)?
                        .ok_or_else(|| anyhow::anyhow!("No saved transcript"))?;
                    return ok(json!({"at":t.revision,"items":t.items}));
                }
                let mut entries = db
                    .recent(&key)?
                    .into_iter()
                    .map(|(id, at, title)| json!({"id":id,"at":at,"title":title}))
                    .collect::<Vec<_>>();
                if a.include_excluded == Some(true) {
                    entries.extend(
                        db.exclusions(&key)?
                            .into_iter()
                            .map(|id| json!({"id":id,"excluded":true,"title":"","at":0})),
                    );
                }
                ok(entries)
            }
            "hub.historySaved" => {
                #[derive(Deserialize)]
                struct Options {
                    enabled: Option<bool>,
                }
                let a: Options = p(params)?;
                let db = c.archive.lock().unwrap();
                if let Some(enabled) = a.enabled {
                    db.set_include_saved(enabled)?;
                }
                let enabled = db.include_saved()?;
                drop(db);
                if a.enabled == Some(true) {
                    c.relay.reconcile();
                }
                ok(enabled)
            }
            "hub.historySetting" => {
                #[derive(Deserialize)]
                struct Options {
                    enabled: Option<bool>,
                }
                let a: Options = p(params)?;
                let mut db = c.archive.lock().unwrap();
                if let Some(enabled) = a.enabled {
                    db.enable(enabled)?;
                }
                let enabled = db.enabled()?;
                drop(db);
                if a.enabled == Some(true) {
                    c.relay.reconcile();
                }
                ok(enabled)
            }
            "hub.environments" => Ok(c.relay.list()),
            "hub.call" => {
                #[derive(Deserialize)]
                struct Forward {
                    name: String,
                    method: String,
                    params: Value,
                }
                let a: Forward = p(params)?;
                c.relay.call(&a.name, &a.method, a.params).await
            }
            "hub.settings" => ok(c.hub.lock().unwrap().settings()?),
            "hub.configure" => {
                #[derive(Deserialize)]
                struct Setup {
                    enabled: bool,
                    organization: String,
                }
                let a: Setup = p(params)?;
                let settings = c
                    .hub
                    .lock()
                    .unwrap()
                    .configure(a.enabled, &a.organization)?;
                self.sync_relay();
                if !a.enabled {
                    c.workers.clear().await;
                }
                ok(settings)
            }
            "hub.invite" => {
                let a: Name = p(params)?;
                ok(c.hub.lock().unwrap().invite(&a.name)?)
            }
            "hub.revoke" => {
                let a: Name = p(params)?;
                ok(c.hub.lock().unwrap().revoke(&a.name)?)
            }
            "hub.join" => {
                #[derive(Deserialize)]
                struct Join {
                    url: String,
                    token: String,
                }
                let a: Join = p(params)?;
                remote_hub("hub.issues", &a.url, &a.token, json!({"action":"list"})).await?;
                ok(c.hub.lock().unwrap().join(&a.url, &a.token)?)
            }
            "hub.leave" => ok(c.hub.lock().unwrap().leave()?),
            "board.docs" => {
                #[derive(Deserialize)]
                struct LocalDocs {
                    project: String,
                    request: saturn_hub::docs::Request,
                }
                let a: LocalDocs = p(params)?;
                ok(c.hub
                    .lock()
                    .unwrap()
                    .documents(Some(&a.project), a.request, None)?)
            }
            "hub.issues" | "hub.docs" => {
                let joined = c.hub.lock().unwrap().joined()?;
                if let Some((url, token)) = joined {
                    return remote_hub(method, &url, &token, params).await;
                }
                let mut hub = c.hub.lock().unwrap();
                if method == "hub.docs" {
                    ok(hub.documents(None, p(params)?, None)?)
                } else {
                    ok(hub.board(p(params)?, None)?)
                }
            }
            "machines.list" => ok(resolve_machines(&c.config().machines)),
            "machines.add" => {
                let a: MachineAdd = p(params)?;
                let name = a.name.trim().to_lowercase();
                anyhow::ensure!(
                    saturn_tools::plugins::valid_id(&name),
                    "a machine name is lowercase letters, digits and dashes"
                );
                anyhow::ensure!(name != c.config().machine, "{name} is this machine");
                let url = a.url.trim();
                anyhow::ensure!(
                    url.starts_with("ws://") || url.starts_with("wss://"),
                    "the address starts with ws:// or wss://"
                );
                let token = a.token.trim();
                anyhow::ensure!(
                    !token.is_empty(),
                    "paste the token from `saturn token` on {name}"
                );
                let file = machine_token_file(c, &name);
                std::fs::create_dir_all(file.parent().unwrap())?;
                {
                    use std::io::Write;
                    use std::os::unix::fs::OpenOptionsExt;
                    let mut f = std::fs::OpenOptions::new()
                        .write(true)
                        .create(true)
                        .truncate(true)
                        .mode(0o600)
                        .open(&file)?;
                    f.write_all(format!("{token}\n").as_bytes())?;
                }
                update_config(&c.paths.config, |raw| {
                    let t = sub_table(raw, &["machines", &name]);
                    t.clear();
                    t.insert("url".into(), toml::Value::String(url.into()));
                    t.insert(
                        "token_file".into(),
                        toml::Value::String(file.to_string_lossy().into_owned()),
                    );
                    set_or_remove(t, "icon", a.icon);
                })?;
                self.sync_relay();
                ok(machines_changed(c))
            }
            "machines.remove" => {
                let a: Name = p(params)?;
                let file = machine_token_file(c, &a.name);
                let ours = c.config().machines.iter().any(|m| {
                    m.name == a.name && m.token_file.as_deref() == Some(&*file.to_string_lossy())
                });
                let mut found = false;
                let mut changed = None;
                update_config(&c.paths.config, |raw| {
                    found = sub_table(raw, &["machines"]).remove(&a.name).is_some();
                    // A later machine with the same name must not inherit sync access.
                    if found
                        && let Some(targets) = raw
                            .get_mut("app")
                            .and_then(toml::Value::as_table_mut)
                            .and_then(|app| app.get_mut("sync_to"))
                            .and_then(toml::Value::as_array_mut)
                    {
                        let before = targets.len();
                        targets.retain(|v| v.as_str() != Some(a.name.as_str()));
                        if targets.len() != before {
                            changed = Some(app_settings(raw));
                        }
                    }
                })?;
                if let Some(app) = changed {
                    c.emit("app.changed", &app);
                }
                anyhow::ensure!(found, "no machine named {:?} in config.toml", a.name);
                if ours {
                    let _ = std::fs::remove_file(file);
                }
                self.sync_relay();
                ok(machines_changed(c))
            }
            "sync.export" => {
                let a: SyncExport = p(params)?;
                ok(saturn_tools::sync::export(
                    &c.paths.config,
                    &c.config().machine,
                    &a.parts,
                )?)
            }
            "sync.import" => {
                let a: SyncImport = p(params)?;
                let r = saturn_tools::sync::import(&c.paths.config, &a.bundle)?;
                if r.app {
                    c.emit("app.changed", &app_settings(&read_raw(&c.paths.config)?));
                }
                if r.keys {
                    c.emit(
                        "keys.changed",
                        &saturn_tools::keys::load_keys(&c.paths.config),
                    );
                }
                if r.plugins {
                    c.emit("plugins.changed", &c.plugins());
                }
                ok(r)
            }
            "snapshots.list" => {
                let a: SessionRef = p(params)?;
                c.session(&a.session)?;
                ok(saturn_tools::snapshots::list(&c.paths.state, &a.session)?)
            }
            "snapshots.write" => {
                use base64::Engine;
                let a: SnapshotWrite = p(params)?;
                let s = c.session(&a.session)?;
                anyhow::ensure!(
                    s.settled_at.is_none(),
                    "{} is settled; its snapshots are gone",
                    s.title
                );
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(a.data.as_bytes())
                    .map_err(|e| anyhow::anyhow!("the snapshot is not valid base64: {e}"))?;
                let snap = match (a.offset, a.eof) {
                    (Some(offset), Some(eof)) => saturn_tools::snapshots::stage(
                        &c.paths.state,
                        &a.session,
                        &a.name,
                        &bytes,
                        offset,
                        eof,
                    )?,
                    (None, None) => saturn_tools::snapshots::write(
                        &c.paths.state,
                        &a.session,
                        &a.name,
                        &bytes,
                        a.append,
                    )?,
                    _ => anyhow::bail!("Snapshot chunks require offset and eof"),
                };
                if a.eof != Some(false) {
                    c.emit("snapshots.changed", &json!({ "session": a.session }));
                }
                ok(snap)
            }
            "voice.transcribe" => {
                #[derive(Deserialize)]
                struct Audio {
                    data: String,
                    #[serde(default)]
                    m4a: bool,
                    #[serde(default)]
                    language: crate::recording::Language,
                }
                let audio: Audio = p(params)?;
                ok(crate::recording::dictate(&audio.data, audio.m4a, audio.language).await?)
            }
            "snapshots.send" => {
                #[derive(Deserialize)]
                struct Recording {
                    session: String,
                    name: String,
                    microphone: bool,
                    #[serde(default)]
                    cleanup: bool,
                    #[serde(default)]
                    marks: Vec<u32>,
                    #[serde(default)]
                    language: crate::recording::Language,
                }
                let a: Recording = p(params)?;
                anyhow::ensure!(a.marks.len() <= 4096, "Too many drawing timestamps");
                crate::recording::send(c, &a.session, &a.name, a.microphone, &a.marks, a.language)
                    .await?;
                if a.cleanup {
                    // A cleanup error must never make the caller resend a delivered message.
                    let removed =
                        saturn_tools::snapshots::remove(&c.paths.state, &a.session, &a.name)
                            .is_ok();
                    c.emit("snapshots.changed", &json!({ "session": a.session }));
                    return ok(removed);
                }
                Ok(Value::Null)
            }
            "snapshots.read" => {
                use base64::Engine;
                let a: SnapshotRef = p(params)?;
                c.session(&a.session)?;
                let bytes =
                    saturn_tools::snapshots::read_image(&c.paths.state, &a.session, &a.name)?;
                ok(json!({
                    "mediaType": match a.name.rsplit_once('.').map(|x| x.1.to_ascii_lowercase()).as_deref() {
                        Some("jpg" | "jpeg") => "image/jpeg",
                        Some("webp") => "image/webp",
                        _ => "image/png",
                    },
                    "data": base64::engine::general_purpose::STANDARD.encode(bytes),
                }))
            }
            "snapshots.remove" => {
                let a: SnapshotRef = p(params)?;
                c.session(&a.session)?;
                saturn_tools::snapshots::remove(&c.paths.state, &a.session, &a.name)?;
                c.emit("snapshots.changed", &json!({ "session": a.session }));
                Ok(Value::Null)
            }
            m if m.starts_with("device.") => c.devices.handle(c, m, params).await,
            "app.get" => ok(app_settings(&read_raw(&c.paths.config)?)),
            "app.set" => {
                let a: AppSet = p(params)?;
                let mut raw = read_raw(&c.paths.config)?;
                let app = if patch_app(&mut raw, a.patch)? {
                    write_raw(&c.paths.config, &raw)?;
                    let app = app_settings(&raw);
                    c.emit("app.changed", &app);
                    app
                } else {
                    app_settings(&raw)
                };
                ok(app)
            }
            "plugins.get" => ok(c.plugins()),
            "plugins.reload" => {
                let st = c.plugins();
                c.emit("plugins.changed", &st);
                ok(st)
            }
            "plugins.set" => {
                let a: PluginSet = p(params)?;
                let Some(kind) = c
                    .plugins()
                    .plugins
                    .into_iter()
                    .find(|x| x.id == a.id)
                    .map(|x| x.kind)
                else {
                    anyhow::bail!("no plugin named {:?}", a.id)
                };
                update_config(&c.paths.config, |raw| {
                    let t = sub_table(raw, &["plugins"]);
                    if kind == PluginKind::Theme {
                        set_or_remove(t, "theme", a.active.then(|| a.id.clone()));
                        return;
                    }
                    let mut on: Vec<String> = t
                        .get("enabled")
                        .and_then(toml::Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(|x| x.as_str().filter(|x| *x != a.id).map(String::from))
                        .collect();
                    if a.active {
                        on.push(a.id.clone());
                    }
                    t.insert(
                        "enabled".into(),
                        toml::Value::Array(on.into_iter().map(toml::Value::String).collect()),
                    );
                })?;
                let st = c.plugins();
                c.emit("plugins.changed", &st);
                ok(st)
            }
            "plugins.create" => {
                let a: PluginCreate = p(params)?;
                saturn_tools::plugins::create(&c.paths.config, &a.id, a.kind)?;
                let st = c.plugins();
                c.emit("plugins.changed", &st);
                ok(st)
            }
            "wiki.pages" => ok(saturn_tools::wiki::pages(&wiki_root(c)?)),
            "wiki.read" => {
                let a: WikiPath = p(params)?;
                ok(saturn_tools::wiki::read_page(&wiki_root(c)?, &a.path)?)
            }
            "wiki.write" => {
                let a: WikiWrite = p(params)?;
                let f =
                    saturn_tools::wiki::write_page(&wiki_root(c)?, &a.path, &a.text, a.updated_at)?;
                c.emit("wiki.pages", &json!({ "path": f.path }));
                ok(f)
            }
            "wiki.remove" => {
                let a: WikiPath = p(params)?;
                saturn_tools::wiki::remove_page(&wiki_root(c)?, &a.path)?;
                c.emit("wiki.pages", &json!({ "path": a.path }));
                ok(json!({}))
            }
            "wiki.guide" => ok(saturn_tools::wiki::guide(&wiki_root(c)?)),
            "wiki.skill" => {
                let a: SkillName = p(params)?;
                let root = wiki_root(c)?;
                let path = saturn_tools::wiki::skill_path(a.name.trim());
                let f = saturn_tools::wiki::read_page(&root, &path)?;
                if f.updated_at == 0 {
                    anyhow::bail!("no skill named {:?} in the wiki", a.name);
                }
                ok(f)
            }

            "services.get" => {
                let a: SessionOnly = p(params)?;
                ok(c.services_get(&a.session_id).await?)
            }
            "services.action" => {
                let a: ServicesAction = p(params)?;
                ok(
                    c.services_action(&a.session_id, a.action, a.service.as_deref())
                        .await?,
                )
            }
            "services.logs" => {
                let a: ServicesLogs = p(params)?;
                let lines = c
                    .services_logs(
                        &a.session_id,
                        &a.service,
                        a.since.as_deref(),
                        a.tail.unwrap_or(500.0) as i64,
                    )
                    .await?;
                ok(json!({ "lines": lines }))
            }
            "services.shell" => {
                let a: ServicesShell = p(params)?;
                ok(c.services_shell(&a.session_id, &a.service)?)
            }

            "forge.get" => {
                let a: Refresh = p(params)?;
                ok(c.forge_get(a.refresh.unwrap_or(false)))
            }
            "forge.detail" | "forge.patch" | "forge.workspace" => {
                let a: ForgeRef = p(params)?;
                if method == "forge.workspace" {
                    c.review_workspace(&a.forge, &a.repo, a.number).await
                } else {
                    c.review_data(&a.forge, &a.repo, a.number, method == "forge.patch")
                        .await
                }
            }
            "forge.open" => {
                let a: ForgeOpen = p(params)?;
                ok(c.forge_open(&a.forge, &a.repo, a.number, &a.mode).await?)
            }
            "forge.reviewerCandidates" => {
                let a: ForgeRef = p(params)?;
                c.reviewer_candidates(&a.forge, &a.repo, a.number).await
            }
            "forge.setReviewers" => {
                #[derive(Deserialize)]
                struct Reviewers {
                    #[serde(flatten)]
                    item: ForgeRef,
                    reviewers: Vec<crate::review::Reviewer>,
                    requested: bool,
                }
                let a: Reviewers = p(params)?;
                c.set_reviewers(
                    &a.item.forge,
                    &a.item.repo,
                    a.item.number,
                    a.requested,
                    a.reviewers,
                )
                .await?;
                ok(())
            }
            "forge.approve" => {
                let a: ForgeRef = p(params)?;
                c.forge_approve(&a.forge, &a.repo, a.number).await?;
                Ok(Value::Null)
            }
            "forge.clone" => {
                let a: ForgeClone = p(params)?;
                ok(c.forge_clone(&a.forge, &a.repo, a.dir.as_deref()).await?)
            }

            _ => anyhow::bail!("unknown method {method}"),
        }
    }
}

fn compose_start(
    c: &Core,
    a: &ComposeStart,
    sid: &str,
    attachments: &[Attachment],
    plan: bool,
) -> R<Value> {
    let def = c
        .config()
        .agents
        .into_iter()
        .find(|x| x.name == a.agent)
        .ok_or_else(|| anyhow::anyhow!("unknown agent {}", a.agent))?;
    let project = c.project(&a.project_id)?;
    if plan {
        anyhow::ensure!(
            a.view != Some(SessionView::Terminal)
                && matches!(
                    def.chat,
                    Some(ChatDriver::Claude | ChatDriver::Pi | ChatDriver::Codex)
                ),
            "Plan mode needs Claude, Pi or Codex chat"
        );
    }
    let access = a.access.unwrap_or(DEFAULT_ACCESS);
    if access == Access::Readonly {
        anyhow::ensure!(
            a.view == Some(SessionView::Chat)
                && matches!(
                    def.chat,
                    Some(ChatDriver::Codex | ChatDriver::Claude | ChatDriver::Pi)
                ),
            "Read-only chat requires Codex, Claude or Pi"
        );
    }
    if let Some(effort) = a.effort {
        effort.validate(def.chat)?;
    }
    let cwd = if a.worktree {
        Some(c.fresh_worktree(&project, a.repo.as_deref(), a.base.as_deref(), &a.prompt)?)
    } else {
        None
    };
    let base = StartInput {
        id: Some(sid.to_string()),
        repo: a.repo.clone(),
        branch: a.branch.clone(),
        cwd,
        kind: Some(SessionKind::Agent),
        title: match (a.prompt.trim().is_empty(), a.files.first()) {
            (false, _) => title_from(&a.prompt, 60),
            (true, Some(f)) => title_from(&f.name, 60),
            (true, None) => attachments
                .get(a.attachments.len())
                .map(|f| title_from(&f.label, 60))
                .unwrap_or_else(|| "image".into()),
        },
        agent: Some(a.agent.clone()),
        model: Some(a.model.clone()),
        effort: a.effort,
        prompt: Some(a.prompt.trim().to_string()),
        access: Some(access),
        ..Default::default()
    };
    let view = a.view.unwrap_or(if def.chat.is_some() {
        SessionView::Chat
    } else {
        SessionView::Terminal
    });
    if view == SessionView::Chat {
        if def.chat.is_none() {
            anyhow::bail!("{} has no chat view yet; start it in a terminal", a.agent);
        }
        let stored = c.upload(&a.images)?;
        let text = Core::full_prompt(&a.prompt, attachments).trim().to_string();
        return ok(c.start_chat(
            &project,
            base,
            saturn_chat::driver::Prompt {
                plan,
                text,
                images: stored,
            },
        )?);
    }
    if !a.images.is_empty() {
        anyhow::bail!(
            "images only go with the chat view; a CLI in a terminal takes its prompt as text"
        );
    }
    let ref_ = matches!(def.chat, Some(ChatDriver::Claude | ChatDriver::Pi))
        .then(|| uuid::Uuid::new_v4().to_string());
    let inner = c.agent_argv(
        &a.agent,
        &a.model,
        &a.prompt,
        attachments,
        ref_.as_deref(),
        access,
        a.effort,
    )?;
    ok(c.start(
        &project,
        StartInput {
            inner: Some(inner),
            ref_,
            ..base
        },
    )?)
}

async fn remote_hub(method: &str, origin: &str, token: &str, request: Value) -> R<Value> {
    let mut url = url::Url::parse(origin)?;
    let local = matches!(url.host_str(), Some("127.0.0.1" | "[::1]"));
    anyhow::ensure!(
        url.scheme() == "https" || (local && url.scheme() == "http"),
        "Use HTTPS for a remote Hub"
    );
    anyhow::ensure!(
        url.path() == "/"
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none(),
        "Enter only the Hub origin"
    );
    anyhow::ensure!(
        token.starts_with("sat_") && token.len() == 68,
        "Enter a Hub member key, never a machine token"
    );
    url.set_path(if method == "hub.docs" {
        "/hub/docs"
    } else {
        "/hub/issues"
    });
    let response = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(12))
        .build()?
        .post(url)
        .bearer_auth(token)
        .json(&request)
        .send()
        .await?;
    anyhow::ensure!(
        response.status().is_success(),
        "Hub returned {}. Check access or refresh the board.",
        response.status()
    );
    if method == "hub.docs" {
        ok(response.json::<saturn_hub::docs::Library>().await?)
    } else {
        ok(response.json::<saturn_hub::issues::Board>().await?)
    }
}
