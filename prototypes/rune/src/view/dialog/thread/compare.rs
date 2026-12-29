//! Each comparison target gets its own fresh worktree, upload and launch.
//! The editable choice is dispatched first. Additional choices keep their
//! selection order and never share side-chat state or an automatic placement.
use super::*;
use crate::chat::attachments::{self, Attachment};
use std::sync::mpsc::{self, Receiver, TryRecvError};

type Target = sidebar::LastAgent;

#[derive(Default)]
pub(super) struct Comparison {
    pub(super) supported: bool,
    extra: Vec<Target>,
    review: Option<Review>,
    preparing: Option<Receiver<Result<Vec<Attachment>, String>>>,
    completed: Vec<Completed>,
    uncertain: Option<Target>,
}

struct Completed {
    target: Target,
    host: String,
    id: String,
    branch: String,
    cwd: String,
    created: i64,
}

struct Review {
    generation: u64,
    host: String,
    destination: drafts::Target,
    method: &'static str,
    initial: Value,
    request: Value,
    targets: Vec<Target>,
    items: Vec<Attachment>,
}

#[derive(Clone)]
struct Launch {
    target: Target,
    access: &'static str,
}

fn name(target: &Target) -> String {
    let model = if target.model.is_empty() {
        "Default"
    } else {
        &target.model
    };
    let mut name = format!("{} · {model}", target.agent);
    if let Some(e) = target.effort {
        name.push_str(&format!(" · {}", e.as_str()));
    }
    name
}

fn current(d: &Dialog) -> Target {
    let mut target = d.choice.selection();
    if let Some(level) = target.effort
        && !d
            .agents
            .iter()
            .find(|a| a.name == target.agent)
            .is_some_and(|a| a.effort_options(&target.model).contains(&level))
    {
        target.effort = None;
    }
    target
}

fn eligible(d: &Dialog) -> bool {
    d.kind == Kind::Thread
        && d.choice.mode != Mode::Terminal
        && d.choice.worktree
        && d.choice.git == Some(true)
        && d.choice.comparison.supported
        && !balance::active(d)
        && d.agents
            .iter()
            .any(|a| a.name == d.choice.agent && d.choice.mode.supports(a))
}

fn duplicate(d: &Dialog) -> bool {
    let target = current(d);
    let b = &d.choice.comparison;
    b.extra.contains(&target) || b.completed.iter().any(|done| done.target == target)
}

pub(in crate::view::dialog) fn blocked(d: &Dialog) -> bool {
    active(d) && duplicate(d)
}

pub(in crate::view::dialog) fn active(d: &Dialog) -> bool {
    let b = &d.choice.comparison;
    d.kind == Kind::Thread
        && (!b.extra.is_empty() || !b.completed.is_empty() || b.uncertain.is_some())
}

pub(in crate::view::dialog) fn comparison_key(d: &Dialog) -> Vec<sidebar::LastAgent> {
    d.choice.comparison.extra.clone()
}

pub(crate) fn can_compare(s: &State) -> bool {
    let d = &s.ui.dialog;
    !d.busy && eligible(d) && !duplicate(d)
}

pub(crate) fn compare(s: &mut State, tx: &mut Tx) {
    if !can_compare(s) {
        return;
    }
    let d = &mut s.ui.dialog;
    let target = current(d);
    d.choice.comparison.extra.push(target);
    d.error = None;
    d.choice.filter.clear();
    d.choice.picker = Some("model");
    tx.focus_when_shown("dialog-model", true);
    tx.request_poll();
}

fn validate(d: &Dialog, target: &Target) -> Result<Launch, String> {
    let agent = d
        .agents
        .iter()
        .find(|a| a.name == target.agent && a.installed != Some(false) && d.choice.mode.supports(a))
        .ok_or_else(|| {
            format!(
                "{} is unavailable in this mode. Remove it or choose another agent.",
                name(target)
            )
        })?;
    if let Some(level) = target.effort
        && !agent.effort_options(&target.model).contains(&level)
    {
        return Err(format!("{} no longer supports this effort.", name(target)));
    }
    if let Some(info) = &agent.provider {
        if agent.models.is_empty()
            && let Some(message) = &info.message
        {
            return Err(message.clone());
        }
        if d.files.items.iter().any(Attachment::is_image)
            && (!info.has("images") || info.images.get(&target.model) == Some(&false))
        {
            return Err(format!(
                "{} does not accept images. Change the model or remove the pictures.",
                name(target)
            ));
        }
    }
    let mut access = ACCESS[d.choice.access];
    if access == "auto" && !d.choice.mode.allows(agent, access) {
        access = "ask";
    }
    if !d.choice.mode.allows(agent, access) {
        return Err(format!(
            "{} does not support {access} access. Select an access mode that all models support.",
            name(target)
        ));
    }
    Ok(Launch {
        target: target.clone(),
        access,
    })
}

impl Launch {
    fn params(&self, request: &Value) -> Value {
        let mut params = request.clone();
        params["agent"] = json!(self.target.agent);
        params["model"] = json!(self.target.model);
        params["access"] = json!(self.access);
        if let Some(level) = self.target.effort {
            params["effort"] = json!(level);
        } else if let Some(fields) = params.as_object_mut() {
            fields.remove("effort");
        }
        params
    }
}

fn targets(d: &Dialog) -> Vec<Target> {
    std::iter::once(current(d))
        .chain(d.choice.comparison.extra.iter().cloned())
        .collect()
}

impl Review {
    fn build(s: &State, request: Value) -> Result<Self, String> {
        let d = &s.ui.dialog;
        if !eligible(d) || request["worktree"] != true || request["view"] != "chat" {
            return Err("Comparison needs a Git project, a new worktree and chat models.".into());
        }
        let targets = targets(d);
        for (ix, t) in targets.iter().enumerate() {
            if targets[..ix].contains(t)
                || d.choice.comparison.completed.iter().any(|r| &r.target == t)
            {
                return Err(
                    "Choose a different agent, model or reasoning effort for each chat.".into(),
                );
            }
            validate(d, t)?;
        }
        let destination = d
            .target
            .clone()
            .filter(|target| Some(target) == drafts::Target::dialog(s, &d.project, &d.id).as_ref())
            .ok_or("The destination changed. Check the project and machine.")?;
        Ok(Self {
            generation: d.generation,
            host: d.host.clone(),
            destination,
            method: method(d),
            initial: params(d)?,
            request,
            targets,
            items: d.files.items.clone(),
        })
    }

    fn valid(&self, s: &State) -> bool {
        let d = &s.ui.dialog;
        d.busy
            && self.generation == d.generation
            && d.host == self.host
            && d.target.as_ref() == Some(&self.destination)
            && drafts::Target::dialog(s, &d.project, &d.id).as_ref() == Some(&self.destination)
            && d.kind == Kind::Thread
            && self.method == method(d)
            && eligible(d)
            && self.targets == targets(d)
            && params(d).as_ref() == Ok(&self.initial)
            && attachments::same(&self.items, &d.files.items)
    }
}

pub(in crate::view::dialog) fn review(s: &mut State, request: Value, tx: &mut Tx) {
    match Review::build(s, request) {
        Ok(review) => {
            let d = &mut s.ui.dialog;
            d.busy = true;
            d.choice.comparison.review = Some(review);
            d.error = None;
            tx.focus_when_shown("compare-back", false);
        }
        Err(e) => s.ui.dialog.error = Some(e),
    }
}

fn edit_again(s: &mut State, tx: &mut Tx) {
    let d = &mut s.ui.dialog;
    d.busy = false;
    d.choice.comparison.preparing = None;
    d.choice.comparison.review = None;
    tx.focus_when_shown("dialog-input", false);
}

fn fail(s: &mut State, message: impl Into<String>, tx: &mut Tx) {
    edit_again(s, tx);
    let d = &mut s.ui.dialog;
    let count = d.choice.comparison.completed.len();
    let remaining = d.choice.comparison.extra.len() + 1;
    let message = message.into();
    d.error = Some(format!(
        "{count} started · {remaining} remaining. {message}"
    ));
}

fn changed(s: &mut State, tx: &mut Tx) {
    fail(
        s,
        "The draft, project or machine changed. Review the remaining chats again.",
        tx,
    );
}

fn confirm(s: &mut State, tx: &mut Tx) {
    let d = &s.ui.dialog;
    let b = &d.choice.comparison;
    if b.preparing.is_some() {
        return;
    }
    let Some(review) = &b.review else { return };
    if !review.valid(s) {
        return changed(s, tx);
    }
    if review.items.is_empty() {
        let review = s.ui.dialog.choice.comparison.review.take().unwrap();
        return deliver(s, review, tx);
    }
    // Snapshot once after consent. Every launch uses these exact bytes but
    // receives a fresh daemon upload ticket for its own session.
    let items = review.items.clone();
    let (send, recv) = mpsc::channel();
    let wake = s.settings.layout_wake.clone();
    match std::thread::Builder::new()
        .name("saturn-comparison".into())
        .spawn(move || {
            let _ = send.send(attachments::snapshot(items));
            if let Some(wake) = wake {
                wake();
            }
        }) {
        Ok(_) => {
            s.ui.dialog.choice.comparison.preparing = Some(recv);
            tx.request_poll();
        }
        Err(e) => fail(s, e.to_string(), tx),
    }
}

pub(in crate::view::dialog) fn tick(s: &mut State, tx: &mut Tx) -> bool {
    let d = &s.ui.dialog;
    if d.kind != Kind::Thread {
        return false;
    }
    if !d.busy
        && active(d)
        && (d.choice.mode == Mode::Terminal || !d.choice.worktree || d.choice.git == Some(false))
    {
        let supported = d.choice.comparison.supported;
        s.ui.dialog.choice.comparison = Comparison {
            supported,
            ..Default::default()
        };
        return true;
    }
    let Some(worker) = &d.choice.comparison.preparing else {
        return false;
    };
    let update = match worker.try_recv() {
        Ok(value) => value,
        Err(TryRecvError::Disconnected) => Err("Could not prepare the comparison files.".into()),
        Err(TryRecvError::Empty) => {
            if s.settings.layout_wake.is_none() {
                tx.request_poll();
            }
            return false;
        }
    };
    let b = &mut s.ui.dialog.choice.comparison;
    b.preparing = None;
    let Some(mut review) = b.review.take() else {
        return false;
    };
    match update {
        Err(e) => fail(s, e, tx),
        Ok(_) if !review.valid(s) => changed(s, tx),
        Ok(items) => {
            review.items = items.clone();
            s.ui.dialog.files.items = items;
            deliver(s, review, tx);
        }
    }
    true
}

fn deliver(s: &mut State, review: Review, tx: &mut Tx) {
    if !review.valid(s) {
        return changed(s, tx);
    }
    let launch = match validate(&s.ui.dialog, &review.targets[0]) {
        Ok(launch) => launch,
        Err(e) => return fail(s, e, tx),
    };
    let params = launch.params(&review.request);
    let host = review.host.clone();
    attachments::compose(s, &host, review.method, params, move |s, result, tx| {
        if review.generation != s.ui.dialog.generation {
            return;
        }
        if !review.valid(s) {
            return changed(s, tx);
        }
        let reply = match result {
            Ok(v) => v,
            Err(error) => {
                // The transport can lose the reply after a server has already
                // created a session. Never replay a launch on reconnect.
                if error == "connection closed" || error.contains("not confirmed") {
                    s.ui.dialog.choice.comparison.uncertain = Some(launch.target);
                    return fail(
                        s,
                        "Delivery was not confirmed. Check the thread list before retrying.",
                        tx,
                    );
                }
                return fail(s, error, tx);
            }
        };
        let row = match serde_json::from_value::<Session>(reply) {
            Ok(row) => row,
            Err(_) => {
                s.ui.dialog.choice.comparison.uncertain = Some(launch.target);
                return fail(
                    s,
                    "The daemon returned an incomplete session. Check the thread list before retrying.",
                    tx,
                );
            }
        };
        if !identity(s, &row, &launch.target) {
            s.ui.dialog.choice.comparison.uncertain = Some(launch.target);
            return fail(
                s,
                "The returned chat or worktree did not match this launch. No further chats were sent. Check the thread list before retrying.",
                tx,
            );
        }
        accepted(s, review, row, launch.target, tx);
    });
    tx.request_poll();
}

fn identity(s: &State, row: &Session, target: &Target) -> bool {
    let d = &s.ui.dialog;
    let completed = &d.choice.comparison.completed;
    !row.id.is_empty()
        && row.project_id == d.project
        && row.view == SessionView::Chat
        && row.agent.as_ref() == Some(&target.agent)
        && !completed.iter().any(|other| other.id == row.id)
        && (s.sample
            || (!row.cwd.is_empty()
                && row.branch.as_ref().is_some_and(|b| !b.is_empty())
                && !completed.iter().any(|other| other.cwd == row.cwd)
                && !s
                    .projects
                    .iter()
                    .find(|p| p.id == d.project)
                    .into_iter()
                    .flat_map(|p| &p.repos)
                    .any(|repo| repo.path == row.cwd)))
}

fn accepted(s: &mut State, mut review: Review, row: Session, target: Target, tx: &mut Tx) {
    let id = row.id.clone();
    let b = &mut s.ui.dialog.choice.comparison;
    let first = b.completed.is_empty();
    b.completed.push(Completed {
        target: target.clone(),
        host: review.host.clone(),
        id: id.clone(),
        created: row.created_at,
        branch: row.branch.clone().unwrap_or_default(),
        cwd: row.cwd.clone(),
    });
    if b.uncertain.as_ref() == Some(&target) {
        b.uncertain = None;
    }
    // Advance the editable choice *before* preparing the next upload. A
    // cancelled upload can then leave the dialog editable without putting
    // a successful model back on the user's retry list.
    review.targets.remove(0);
    let next = review.targets.first().cloned();
    if let Some(target) = &next {
        b.extra.remove(0);
        let c = &mut s.ui.dialog.choice;
        c.agent = target.agent.clone();
        c.model = TextEdit::new(target.model.clone());
        c.effort = target.effort;
        c.picker = None;
        c.access = ACCESS
            .iter()
            .position(|v| review.request["access"] == *v)
            .unwrap_or(1);
        if ACCESS[c.access] == "auto"
            && s.ui
                .dialog
                .agents
                .iter()
                .find(|a| a.name == c.agent)
                .is_some_and(|a| !c.mode.allows(a, "auto"))
        {
            c.access = 1;
        }
    }
    s.put_session(&review.host, row);
    if first {
        s.open(&id, tx);
        if review.method == "compose.plan" {
            crate::chat::started_plan(s, &id);
        }
    }
    if next.is_some() {
        review.initial = match params(&s.ui.dialog) {
            Ok(value) => value,
            Err(error) => return fail(s, error, tx),
        };
        deliver(s, review, tx);
    } else {
        let complete = std::mem::take(&mut s.ui.dialog.choice.comparison.completed);
        balance::manual_success(s);
        sidebar::remember_agent(s, &review.host, complete[0].target.clone());
        let d = &mut s.ui.dialog;
        d.busy = false;
        d.body = TextEdit::default();
        d.files = Default::default();
        d.summary = None;
        d.reattach = false;
        close(s, tx);
        s.ui.dialog.choice.comparison.completed = complete;
        s.dispatch("focus_input", tx);
    }
}

pub(super) fn control(t: &Appearance, key: impl Into<String>, caption: &str, primary: bool) -> El {
    row()
        .key(key.into())
        .label(caption.to_owned())
        .role("button")
        .focusable(true)
        .center()
        .h(30.)
        .px(10.)
        .gap(5.)
        .radius(8.)
        .fill(c(if primary { t.selected } else { t.panel }))
        .hover(c(t.hover))
        .child(label(caption, 13., if primary { 600. } else { 500. }, t.text).truncate())
}

pub(super) fn button(s: &State) -> Option<El> {
    let d = &s.ui.dialog;
    if !eligible(d) {
        return None;
    }
    let t = &s.theme;
    let b = control(t, "dialog-compare", "Compare models", false)
        .child(icon("plus", 14., t.muted))
        .on_press(compare);
    Some(if duplicate(d) {
        b.inert().opacity(0.5)
    } else {
        b
    })
}

pub(super) fn list(s: &State) -> Option<El> {
    let d = &s.ui.dialog;
    if !active(d) {
        return None;
    }
    let b = &d.choice.comparison;
    let t = &s.theme;
    let mut group = col().key("compare-selection").gap(5.).w_full();
    if !b.extra.is_empty() {
        let mut choices = col()
            .w_full()
            .max_h(107.)
            .gap(4.)
            .scroll(ScrollSpec::default());
        for (ix, target) in b.extra.iter().enumerate() {
            choices = choices.child(
                control(t, format!("compare-remove-{ix}"), &name(target), false)
                    .child(icon("x", 14., t.muted))
                    .on_press(move |s: &mut State| {
                        let d = &mut s.ui.dialog;
                        if d.busy {
                            return;
                        }
                        let b = &mut d.choice.comparison;
                        if ix < b.extra.len() {
                            b.extra.remove(ix);
                        }
                        d.error = None;
                    }),
            );
        }
        group = group.child(choices);
    }
    let pending = b.extra.len() + 1;
    let duplicate = duplicate(d);
    let summary = if duplicate {
        "Choose a different agent, model or effort to compare.".into()
    } else if !b.completed.is_empty() {
        format!(
            "{} started  ·  {pending} remaining  ·  Each chat uses its own worktree",
            b.completed.len()
        )
    } else {
        format!("{pending} chats  ·  Separate worktrees")
    };
    group = group.child(
        label(
            summary,
            12.,
            500.,
            if duplicate { t.waiting } else { t.muted },
        )
        .key("compare-count")
        .wrap(),
    );
    if let Some(uncertain) = &b.uncertain {
        group = group.child(
            label(
                format!(
                    "Check whether {} started before trying again.",
                    name(uncertain)
                ),
                12.,
                500.,
                t.waiting,
            )
            .wrap(),
        );
    }
    Some(group)
}

fn review_panel(s: &State, w: f32, h: f32, review: &Review) -> El {
    let t = &s.theme;
    let d = &s.ui.dialog;
    let b = &d.choice.comparison;
    let count = review.targets.len();
    let chats = if count == 1 {
        "1 chat".to_owned()
    } else {
        format!("{count} chats")
    };
    let project = s
        .projects
        .iter()
        .find(|p| p.id == d.project)
        .map_or(d.project.as_str(), |p| &p.name);
    let host = if review.host.is_empty() {
        "Local"
    } else {
        &review.host
    };
    let base = review.request["base"].as_str().unwrap_or("Default branch");
    let title = format!("Start {chats}?");
    let mut panel=col().key("compare-review").role("dialog").label(title.clone())
        .modal_tx(true,edit_again)
        .on_key_preview(|s:&mut State,ev,tx|{
            if ev.key==Key::Escape{edit_again(s,tx);true}
            else{ev.mods.cmd && ev.key==Key::Enter}
        })
        .w((w-32.).min(540.)).max_h(h*0.82).scroll(ScrollSpec::default())
        .gap(12.).padding(20.).radius(14.).fill(c(t.elevated)).border(1.,c(t.border))
        .child(label(title,19.,600.,t.text))
        .child(label(format!("{host}  ·  {project}  ·  {base}"),13.,500.,t.muted).wrap())
        .child(label("Each selected model gets the same prompt and attachments in a separate worktree. Every run may incur charges.",13.,450.,t.text).wrap());
    if !d.choice.repo.is_empty() {
        panel = panel.child(
            label(
                format!("Repository  ·  {}", d.choice.repo),
                12.,
                500.,
                t.muted,
            )
            .wrap(),
        );
    }
    if !b.completed.is_empty() {
        panel = panel.child(
            label(
                format!(
                    "Already started  ·  {}",
                    b.completed
                        .iter()
                        .map(|r| name(&r.target))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                12.,
                500.,
                t.muted,
            )
            .wrap(),
        );
    }
    for (ix, target) in review.targets.iter().enumerate() {
        let level = if d.choice.mode == Mode::Plan {
            "Plan"
        } else {
            validate(d, target).map_or("Unavailable", |launch| launch.access)
        };
        panel = panel.child(
            row()
                .key(format!("compare-target-{ix}"))
                .w_full()
                .center_y()
                .gap(8.)
                .px(12.)
                .py(9.)
                .radius(8.)
                .fill(c(t.panel))
                .child(icon("sparkle", 15., t.accent))
                .child(
                    label(name(target), 13., 550., t.text)
                        .w(0.)
                        .grow(1.)
                        .wrap_anywhere(),
                )
                .child(label(level, 12., 500., t.muted)),
        );
    }
    if !review.items.is_empty() || d.summary.is_some() {
        let files = review
            .items
            .iter()
            .map(Attachment::name)
            .chain(d.summary.iter().map(|a| a.label.clone()))
            .collect::<Vec<_>>()
            .join(", ");
        panel =
            panel.child(label(format!("Attached  ·  {files}"), 12., 500., t.muted).wrap_anywhere());
    }
    if d.body.text.trim() != review.request["prompt"].as_str().unwrap_or_default() {
        panel = panel.child(
            label(
                "Includes the thread context you reviewed.",
                12.,
                500.,
                t.waiting,
            )
            .wrap(),
        );
    }
    let uncertain = b
        .uncertain
        .as_ref()
        .filter(|target| review.targets.contains(target));
    if let Some(target) = uncertain {
        panel=panel.child(label(format!("Saturn lost the reply for {}. Retrying may create a second paid chat. Verify the thread list before proceeding.",name(target)),13.,500.,t.waiting).wrap());
    }
    let mut footer = row()
        .w_full()
        .center_y()
        .gap(8.)
        .child(control(t, "compare-back", "Back to draft", false).on_press(edit_again))
        .child(spring());
    if b.preparing.is_some() {
        footer = footer.child(label("Preparing files…", 12., 500., t.muted));
    } else {
        let submit = if uncertain.is_some() {
            format!("I checked · Retry {chats}")
        } else {
            format!("Start {chats}")
        };
        footer = footer.child(control(t, "compare-confirm", &submit, true).on_press(confirm));
    }
    shade(h).child(panel.child(footer))
}

pub(in crate::view::dialog) fn popup(s: &State, w: f32, h: f32) -> Option<El> {
    let d = &s.ui.dialog;
    let b = &d.choice.comparison;
    if let Some(review) = &b.review {
        return Some(review_panel(s, w, h, review));
    }
    if d.visible() || !s.page.is_empty() || b.completed.is_empty() {
        return None;
    }
    let valid = |r: &&Completed| {
        s.machine(&r.id) == r.host
            && s.sessions
                .iter()
                .any(|row| row.id == r.id && row.created_at == r.created && !row.archived)
    };
    if !b
        .completed
        .iter()
        .filter(valid)
        .any(|r| s.active.as_ref() == Some(&r.id))
    {
        return None;
    }
    let t = &s.theme;
    let mut card = col()
        .key("compare-results")
        .role("region")
        .label("Comparison chats")
        .pin(None, Some(90.), Some(18.), None)
        .w(354_f32.min(w - 36.))
        .max_h((h * 0.42).max(110.))
        .scroll(ScrollSpec::default())
        .padding(12.)
        .gap(6.)
        .radius(11.)
        .fill(c(t.elevated))
        .border(1., c(t.border))
        .child(
            row()
                .w_full()
                .center_y()
                .gap(6.)
                .child(label(
                    format!("{} chats started", b.completed.len()),
                    14.,
                    600.,
                    t.text,
                ))
                .child(spring())
                .child(
                    control(t, "compare-dismiss", "Done", false)
                        .on_press(|s: &mut State| s.ui.dialog.choice.comparison.completed.clear()),
                ),
        );
    for (ix, r) in b.completed.iter().filter(valid).enumerate() {
        let id = r.id.clone();
        let caption = name(&r.target);
        let selected = s.active.as_ref() == Some(&id);
        card = card.child(
            col()
                .w_full()
                .key(format!("compare-result-{ix}"))
                .role("button")
                .label(caption.clone())
                .focusable(true)
                .radius(8.)
                .padding(9.)
                .gap(3.)
                .hover(c(t.hover))
                .fill(c(if selected { t.selected } else { t.panel }))
                .child(label(caption, 13., 550., t.text).truncate())
                .child(label(&r.branch, 12., 450., t.muted).truncate())
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    s.open(&id, tx);
                    s.dispatch("focus_input", tx);
                }),
        );
    }
    Some(card)
}

#[cfg(test)]
mod tests {
    use super::*;
    use saturn_base::protocol::Effort::{High, Low};

    fn dialog() -> Dialog {
        let mut d=Dialog {
            kind:Kind::Thread, project:"saturn".into(),
            body:TextEdit::new("One prompt"),
            agents: serde_json::from_value(json!([
                {"name":"fake","run":"fake","chat":"claude","models":["small","large"],"efforts":{"small":["low","high"]}},
                {"name":"acp","run":"fake","chat":"acp","models":["slow"]},
            ])).unwrap(), ..Default::default()
        };
        d.choice.worktree = true;
        d.choice.git = Some(true);
        d.choice.comparison.supported = true;
        Mode::Chat.choose(&mut d);
        d
    }

    fn state() -> State {
        let mut s = State::from_options(crate::Options {
            bundled: true,
            ..Default::default()
        });
        s.drain(&mut Tx::default());
        let mut d = dialog();
        d.target = drafts::Target::dialog(&s, &d.project, "");
        d.choice.effort = Some(Low);
        d.choice.comparison.extra.push(current(&d));
        d.choice.effort = Some(High);
        s.ui.dialog = d;
        s
    }

    #[test]
    fn tuple_uniqueness_includes_supported_effort_and_rejects_stale_choices() {
        let mut d = dialog();
        d.choice.effort = Some(High);
        d.choice.comparison.extra.push(current(&d));
        assert!(blocked(&d));
        d.choice.effort = Some(Low);
        assert!(!blocked(&d));
        assert_eq!(targets(&d).len(), 2);
        let first = params(&d).unwrap();
        assert_eq!(first["effort"], "low");
        d.choice.model = TextEdit::new("large");
        assert_eq!(current(&d).effort, None);
        let other = validate(&d, &current(&d)).unwrap().params(&first);
        assert!(other.get("effort").is_none());
        assert_eq!(other["model"], "large");
        d.agents[0].efforts.clear();
        assert!(validate(&d, &d.choice.comparison.extra[0]).is_err());
    }

    #[test]
    fn provider_and_plan_permissions_checked_separately_for_every_target() {
        let mut d = dialog();
        let other = Target {
            agent: "acp".into(),
            model: "slow".into(),
            effort: None,
            terminal: false,
        };
        let first = params(&d).unwrap();
        assert_eq!(first["access"], "auto");
        let preview = validate(&d, &other).unwrap().params(&first);
        assert_eq!(preview["access"], "ask");
        assert_eq!(preview["agent"], "acp");
        assert_eq!(preview["prompt"], first["prompt"]);
        d.choice.access = 2;
        assert!(validate(&d, &other).is_err());
        d.choice.access = 1;
        Mode::Plan.choose(&mut d);
        assert!(validate(&d, &other).is_err());
        Mode::Chat.choose(&mut d);
        d.agents[1].installed = Some(false);
        assert!(validate(&d, &other).is_err());
        Mode::Terminal.choose(&mut d);
        assert!(!eligible(&d));
    }

    #[test]
    fn charge_confirmation_is_tied_to_current_branch_draft_and_project_identity() {
        let mut s = state();
        let p = params(&s.ui.dialog).unwrap();
        let review = Review::build(&s, p).unwrap();
        s.ui.dialog.busy = true;
        assert!(review.valid(&s));
        s.ui.dialog.choice.branch = TextEdit::new("other");
        assert!(!review.valid(&s));
        s.ui.dialog.choice.branch.clear();
        s.ui.dialog.body = TextEdit::new("Updated");
        assert!(!review.valid(&s));
        s.ui.dialog.body = TextEdit::new("One prompt");
        assert!(review.valid(&s));
        s.projects
            .iter_mut()
            .find(|p| p.id == "saturn")
            .unwrap()
            .created_at += 1;
        assert!(!review.valid(&s));
    }

    #[test]
    fn replies_must_be_for_this_chat_and_an_independent_worktree() {
        let mut s = state();
        s.sample = false;
        let target = current(&s.ui.dialog);
        let mut row = s.sessions[0].clone();
        row.id = "second".into();
        row.project_id = "saturn".into();
        row.agent = Some(target.agent.clone());
        row.view = SessionView::Chat;
        row.cwd = "/repo/comparison-b".into();
        row.branch = Some("saturn/second".into());
        s.ui.dialog.choice.comparison.completed.push(Completed {
            target: target.clone(),
            host: String::new(),
            id: "first".into(),
            created: 0,
            branch: "saturn/first".into(),
            cwd: "/repo/comparison-a".into(),
        });
        assert!(identity(&s, &row, &target));
        row.id = "first".into();
        assert!(!identity(&s, &row, &target));
        row.id = "second".into();
        row.project_id = "wrong".into();
        assert!(!identity(&s, &row, &target));
        row.project_id = "saturn".into();
        row.cwd = "/repo/comparison-a".into();
        assert!(!identity(&s, &row, &target));
        row.cwd = s.projects.iter().find(|p| p.id == "saturn").unwrap().repos[0]
            .path
            .clone();
        assert!(!identity(&s, &row, &target));
    }
}
