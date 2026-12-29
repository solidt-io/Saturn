//! Optional chat placement. Probes carry project IDs and capabilities only.
//! The prompt and uploads stay in this draft until the user has reviewed one
//! exact destination and its branch, agent and capacity have been rechecked.
use super::*;
use crate::{
    chat::attachments::{self, Attachment},
    environments::placement::{self, Mode as Placement, Policy},
};
use saturn_base::protocol::{ChatDriver, Project, Repo};
use std::collections::HashSet;

mod probe;
mod ui;
pub(in crate::view::dialog) use ui::popup;
pub(super) use ui::{hint, menu, selector};

#[derive(Default)]
pub(super) struct Balance {
    mode: Placement,
    pub(super) default_base: String,
    pending: Option<probe::Batch>,
    review: Option<(Context, Approved)>,
    sending: Option<(Context, Approved)>,
    uncertain: bool,
}

fn enabled(d: &Dialog) -> bool {
    d.kind == Kind::Thread
        && d.choice.mode != Mode::Terminal
        && d.choice.worktree
        && d.choice.git == Some(true)
        && d.choice.comparison.supported
        && d.summary.is_none()
        && !compare::active(d)
}

pub(in crate::view::dialog) fn active(d: &Dialog) -> bool {
    d.choice.balance.mode != Placement::Manual && enabled(d)
}

fn group(s: &State) -> Option<String> {
    let d = &s.ui.dialog;
    let project = s.projects.iter().find(|p| p.id == d.project)?;
    let source = if let Some(origins) = sidebar::project_origins(project) {
        serde_json::to_vec(&("chat-group", origins)).ok()?
    } else {
        serde_json::to_vec(&("chat-project", d.target.as_ref()?)).ok()?
    };
    if s.sample {
        return Some(saturn_rune::package::digest(&source));
    }
    s.client.as_ref()?.draft_key("", &source)
}

pub(super) fn restore(s: &mut State) {
    let mode = group(s)
        .map(|key| placement::preference(s, &key))
        .unwrap_or_default();
    s.ui.dialog.choice.balance = Balance {
        mode,
        ..Default::default()
    };
}

pub(in crate::view::dialog) fn manual_success(s: &mut State) {
    let d = &s.ui.dialog;
    if d.kind == Kind::Thread
        && d.choice.mode != Mode::Terminal
        && d.choice.worktree
        && d.choice.comparison.supported
        && d.summary.is_none()
        && d.choice.balance.mode == Placement::Manual
        && d.target.is_some()
        && d.target == drafts::Target::dialog(s, &d.project, "")
        && let Some(key) = group(s)
    {
        placement::remember(s, &key, Placement::Manual);
    }
}

fn base(d: &Dialog) -> &str {
    let selected = d.choice.branch.text.trim();
    if selected.is_empty() {
        &d.choice.balance.default_base
    } else {
        selected
    }
}

#[derive(Clone, PartialEq, Eq)]
struct Route {
    host: String,
    machine: String,
    key: String,
    id: String,
    name: String,
    target: drafts::Target,
    repo: String,
    path: String,
    policy: Policy,
}

fn matching<'a>(project: &'a Project, source: &Project, repo: &Repo) -> Option<&'a Repo> {
    if project.id == source.id {
        return project
            .repos
            .iter()
            .find(|r| r.name == repo.name && r.path == repo.path);
    }
    let origins = sidebar::project_origins(source)?;
    if sidebar::project_origins(project)? != origins {
        return None;
    }
    let wanted = sidebar::repo_origin(repo.remote.as_deref()?)?;
    let mut matching = project
        .repos
        .iter()
        .filter(|r| r.remote.as_deref().and_then(sidebar::repo_origin).as_ref() == Some(&wanted));
    let selected = matching.next()?;
    // Two copies of the same upstream in a multi-repo project are ambiguous.
    if matching.next().is_some()
        || project
            .repos
            .iter()
            .filter(|r| r.name == selected.name)
            .count()
            != 1
    {
        return None;
    }
    Some(selected)
}

fn candidates(s: &State) -> Vec<Route> {
    let d = &s.ui.dialog;
    let Some(source) = s.projects.iter().find(|p| p.id == d.project) else {
        return vec![];
    };
    let Some(repo) = source
        .repos
        .iter()
        .find(|r| d.choice.repo.is_empty() || r.name == d.choice.repo)
    else {
        return vec![];
    };
    let mut seen = HashSet::new();
    std::iter::once(source)
        .chain(s.projects.iter().filter(|p| p.id != source.id))
        .filter_map(|p| {
            let host = s.machine(&p.id);
            let machine = s.machines.iter().find(|m| m.key == host && m.online)?;
            let key = placement::machine_key(s, host)?;
            let policy = placement::policy(s, &key);
            if !policy.eligible(d.choice.balance.mode) || seen.contains(host) {
                return None;
            }
            let repo = matching(p, source, repo)?;
            let target = drafts::Target::dialog(s, &p.id, "")?;
            seen.insert(host);
            Some(Route {
                host: host.into(),
                machine: machine.name.clone(),
                key,
                target,
                id: p.id.clone(),
                name: p.name.clone(),
                repo: repo.name.clone(),
                path: repo.path.clone(),
                policy,
            })
        })
        .collect()
}

struct Context {
    generation: u64,
    source: drafts::Target,
    group: String,
    mode: Placement,
    base: String,
    method: &'static str,
    initial: Value,
    request: Value,
    items: Vec<Attachment>,
    agent: AgentDef,
}

impl Context {
    fn build(s: &State, request: Value) -> Result<Self, String> {
        let d = &s.ui.dialog;
        if !active(d)
            || request["worktree"] != true
            || request["view"] != "chat"
            || base(d).is_empty()
        {
            return Err("Select a base branch for automatic placement.".into());
        }
        let source = d
            .target
            .clone()
            .filter(|t| Some(t) == drafts::Target::dialog(s, &d.project, "").as_ref())
            .ok_or("The source project or machine changed. Check the draft again.")?;
        let agent = d
            .agents
            .iter()
            .find(|a| a.name == d.choice.agent)
            .cloned()
            .ok_or("Select an agent.")?;
        Ok(Self {
            generation: d.generation,
            source,
            group: group(s).ok_or("The project changed.")?,
            mode: d.choice.balance.mode,
            base: base(d).into(),
            method: method(d),
            initial: params(d)?,
            request,
            items: d.files.items.clone(),
            agent,
        })
    }
    fn valid(&self, s: &State) -> bool {
        let d = &s.ui.dialog;
        d.busy
            && d.generation == self.generation
            && active(d)
            && d.choice.balance.mode == self.mode
            && method(d) == self.method
            && base(d) == self.base
            && d.target.as_ref() == Some(&self.source)
            && drafts::Target::dialog(s, &d.project, "").as_ref() == Some(&self.source)
            && group(s).as_ref() == Some(&self.group)
            && params(d).as_ref() == Ok(&self.initial)
            && attachments::same(&self.items, &d.files.items)
            && d.agents.contains(&self.agent)
    }
    fn allows(&self, d: &Dialog, def: &AgentDef) -> bool {
        let model = self.initial["model"].as_str().unwrap_or_default();
        let same_provider = match (&self.agent.provider, &def.provider) {
            (Some(a), Some(b)) => {
                !a.revision.is_empty()
                    && a.revision == b.revision
                    && !def.models.is_empty()
                    && (!self.items.iter().any(Attachment::is_image)
                        || (b.has("images") && b.images.get(model) != Some(&false)))
            }
            (None, None) => def.chat != Some(ChatDriver::Provider),
            _ => false,
        };
        def.installed != Some(false)
            && def.name == self.agent.name
            && def.chat == self.agent.chat
            && same_provider
            && d.choice.mode.supports(def)
            && d.choice
                .mode
                .allows(def, self.initial["access"].as_str().unwrap_or_default())
            && (model.is_empty() || def.models.is_empty() || def.models.iter().any(|m| m == model))
            && self.initial["effort"].as_str().is_none_or(|effort| {
                def.effort_options(model).iter().any(|e| e.as_str() == effort)
            })
    }
}

struct Approved {
    route: Route,
    agent: AgentDef,
    load: probe::Load,
}

fn fail(s: &mut State, message: impl Into<String>, tx: &mut Tx) {
    cancel(s, tx);
    s.ui.dialog.error = Some(message.into());
}

fn cancel(s: &mut State, tx: &mut Tx) {
    let d = &mut s.ui.dialog;
    let b = &mut d.choice.balance;
    b.pending = None;
    b.review = None;
    b.sending = None;
    d.busy = false;
    tx.focus_when_shown("dialog-input", false);
    tx.request_poll();
}

pub(in crate::view::dialog) fn start(s: &mut State, request: Value, tx: &mut Tx) {
    let ctx = match Context::build(s, request) {
        Ok(x) => x,
        Err(e) => return fail(s, e, tx),
    };
    let routes = candidates(s);
    if routes.is_empty() {
        return fail(
            s,
            "No matching machine is online. Check the machine limits or choose Manual.",
            tx,
        );
    }
    let d = &mut s.ui.dialog;
    d.busy = true;
    d.error = None;
    d.choice.picker = None;
    probe::start(s, ctx, routes, None, tx);
}

fn confirm(s: &mut State, tx: &mut Tx) {
    let Some((ctx, approved)) = s.ui.dialog.choice.balance.review.take() else {
        return;
    };
    if !ctx.valid(s) || !candidates(s).contains(&approved.route) {
        return fail(
            s,
            "The reviewed destination changed. Review placement again.",
            tx,
        );
    }
    probe::start(s, ctx, vec![approved.route.clone()], Some(approved), tx);
}

pub(in crate::view::dialog) fn tick(s: &mut State, tx: &mut Tx) -> bool {
    let d = &s.ui.dialog;
    let b = &d.choice.balance;
    if !d.busy {
        return false;
    }
    if let Some((ctx, approved)) = &b.review
        && (!ctx.valid(s) || !candidates(s).contains(&approved.route))
    {
        fail(
            s,
            "The reviewed machine or project changed. Review placement again.",
            tx,
        );
        return true;
    }
    if b.pending.is_some() {
        return probe::tick(s, tx);
    }
    false
}

pub(in crate::view::dialog) fn valid_upload(s: &State, host: &str) -> Option<bool> {
    let (ctx, approved) = s.ui.dialog.choice.balance.sending.as_ref()?;
    Some(approved.route.host == host && ctx.valid(s) && candidates(s).contains(&approved.route))
}

pub(in crate::view::dialog) fn upload_failed(d: &mut Dialog) {
    d.choice.balance.sending = None;
}

fn launch(s: &mut State, ctx: Context, approved: Approved, tx: &mut Tx) {
    let route = &approved.route;
    if !ctx.valid(s) || !candidates(s).contains(route) {
        return fail(s, "The selected machine changed. Nothing was sent.", tx);
    }
    let generation = ctx.generation;
    let method = ctx.method;
    let mut request = ctx.request.clone();
    request["projectId"] = json!(route.id);
    request["repo"] = json!(route.repo);
    request["base"] = json!(ctx.base);
    let host = route.host.clone();
    s.ui.dialog.choice.balance.sending = Some((ctx, approved));
    attachments::compose(s, &host, method, request, move |s, result, tx| {
        if generation != s.ui.dialog.generation {
            return;
        }
        let Some((ctx, approved)) = s.ui.dialog.choice.balance.sending.take() else {
            return;
        };
        let route = approved.route;
        let uncertain = |s: &mut State, tx: &mut Tx| {
            s.ui.dialog.choice.balance.uncertain = true;
            fail(
                s,
                format!(
                    "The launch on {} was not confirmed. Check the thread list before retrying.",
                    route.machine
                ),
                tx,
            );
        };
        if !ctx.valid(s) || !candidates(s).contains(&route) {
            return uncertain(s, tx);
        }
        let reply = match result {
            Err(e) if e == "connection closed" || e.contains("not confirmed") => {
                return uncertain(s, tx);
            }
            Err(e) => return fail(s, e, tx),
            Ok(v) => v,
        };
        let Ok(row) = serde_json::from_value::<Session>(reply) else {
            return uncertain(s, tx);
        };
        if row.id.is_empty()
            || row.view != SessionView::Chat
            || row.project_id != route.id
            || row.agent.as_deref() != Some(&ctx.agent.name)
            || row.repo != route.repo
            || row.cwd.is_empty()
            || row.cwd == route.path
            || row.branch.as_deref().is_none_or(str::is_empty)
        {
            return uncertain(s, tx);
        }
        placement::record(s, &route.key);
        placement::remember(s, &ctx.group, ctx.mode);
        sidebar::remember_agent(s, &route.host, s.ui.dialog.choice.selection());
        let d = &mut s.ui.dialog;
        d.busy = false;
        d.body = TextEdit::default();
        d.files = Default::default();
        d.reattach = false;
        close(s, tx);
        let id = row.id.clone();
        s.put_session(&route.host, row);
        s.open(&id, tx);
        if method == "compose.plan" {
            crate::chat::started_plan(s, &id);
        }
        s.notice = Some(format!("Chat started on {}", route.machine));
        s.dispatch("focus_input", tx);
    });
    tx.request_poll();
}
