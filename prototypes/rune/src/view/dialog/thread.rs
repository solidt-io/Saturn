use super::*;
mod launch;
pub(super) mod balance;
pub(super) mod compare;
pub(super) use compare::comparison_key;
pub(super) mod slash;
use launch::Mode;
pub(super) use launch::{tick,render as preview};

pub(super) fn method(d:&Dialog)->&'static str {
    if d.kind==Kind::Thread && d.choice.mode==Mode::Plan {"compose.plan"}else{"compose.start"}
}

pub(super) fn submit_text(d:&Dialog)->&'static str {
    if compare::active(d) {return "Review chats";}
    if balance::active(d) {return "Find machine";}
    match d.choice.mode {
        Mode::Chat => "Start thread",
        Mode::Plan => "Create plan",
        Mode::Terminal => "Start terminal",
    }
}

#[derive(Default)]
pub(super) struct Choice {
    mode: Mode,
    preview: launch::Preview,
    comparison: compare::Comparison,
    balance: balance::Balance,
    pub agent: String,
    pub repo: String,
    pub model: TextEdit,
    filter: TextEdit,
    effort:Option<saturn_base::protocol::Effort>,
    pub branch: TextEdit,
    branches: Vec<String>,
    branch_query: u64,
    branch_status: Option<String>,
    // Keep the user's choice across repositories, even when the current folder
    // has no Git branches and cannot host a worktree.
    pub worktree: bool,
    git: Option<bool>,
    access: usize,
    picker: Option<&'static str>,
}

pub(super) fn preferred(s:&State,host:&str)->Option<sidebar::LastAgent>{
    if s.preference("new_session")=="fixed" && !s.preference("default_agent").trim().is_empty(){
        Some(sidebar::LastAgent{
            agent:s.preference("default_agent").into(),model:s.preference("default_model").into(),
            terminal:s.preference("default_view")=="terminal",effort:None
        })
    }else{
        sidebar::last_agent(s,host).cloned()
    }
}

impl Choice {
    pub(super) fn use_agent(&mut self,choice:sidebar::LastAgent){
        self.agent=choice.agent;
        self.model=TextEdit::new(choice.model);
        self.effort=choice.effort;
        self.mode=if choice.terminal{Mode::Terminal}else{Mode::Chat};
    }
    pub(super) fn selection(&self)->sidebar::LastAgent{
        sidebar::LastAgent{agent:self.agent.clone(),model:self.model.text.trim().into(),
            terminal:self.mode==Mode::Terminal,effort:self.effort}
    }    pub(super) fn plan(&self)->bool { self.mode==Mode::Plan }
    pub(super) fn restore_plan(&mut self,plan:bool){self.mode=if plan{Mode::Plan}else{Mode::Chat};}
}

const ACCESS: [&str; 4] = ["auto", "ask", "readonly", "full"];

fn allowed(a:&AgentDef,level:&str)->bool{
    use saturn_base::protocol::ChatDriver::*;
    match a.chat{
        Some(Provider)=>level=="ask" || a.provider.as_ref().is_some_and(|p|p.has(level)),
        Some(Acp)=>matches!(level,"ask"|"full"),
        Some(_)=>true,
        None=>false
    }
}

pub(super) fn load(s: &mut State, tx: &mut Tx) {
    if s.ui.dialog.kind == Kind::Thread {
        s.ui.dialog.choice.git = None;
        balance::restore(s);
        branches(s, tx);
    }
    let d = &mut s.ui.dialog;
    let (generation, host) = (d.generation, d.host.clone());
    d.agents.clear();
    d.choice.preview=Default::default();
    d.error = None;
    s.request(&host, "agents.list", json!({}), move |s, r, _| {
        let d = &mut s.ui.dialog;
        if d.generation != generation {
            return;
        }
        match r.and_then(|v| serde_json::from_value::<Vec<AgentDef>>(v).map_err(|e| e.to_string()))
        {
            Ok(rows) => {
                d.agents = rows
                    .into_iter()
                    .filter(|a| a.installed != Some(false) && (d.kind!=Kind::Side || Mode::Plan.supports(a)))
                    .collect();
                if d.kind==Kind::Thread && d.choice.mode!=Mode::Plan
                    && let Some(a)=d.agents.iter().find(|a|a.name==d.choice.agent)
                    && !d.choice.mode.supports(a) {
                    d.choice.mode=if Mode::Chat.supports(a){Mode::Chat}else{Mode::Terminal};
                }
                d.choice.mode.choose(d);
            }
            Err(error) => d.error = Some(error),
        }
    });
}

fn select_agent(d: &mut Dialog, index: usize) {
    let Some(a) = d.agents.get(index) else {
        return;
    };
    if !d.choice.mode.supports(a) { return; }
    if !d.choice.mode.allows(a,ACCESS[d.choice.access]) { d.choice.access=1; }
    d.choice.agent = a.name.clone();
    d.choice.filter.clear();
    d.choice.effort=None;
    d.choice.model = TextEdit::new(a.models.first().cloned().unwrap_or_default());
}

pub(super) fn branches(s: &mut State, tx: &mut Tx) {
    let d = &mut s.ui.dialog;
    d.choice.branch_query = d.choice.branch_query.wrapping_add(1);
    let query = d.choice.branch_query;
    let generation = d.generation;
    d.choice.branches.clear();
    d.choice.branch_status = None;
    if s.sample {
        d.choice.git = Some(true);
        d.choice.comparison.supported = true;
        d.choice.branches = s
            .sessions
            .iter()
            .filter(|r| r.project_id == d.project)
            .filter_map(|r| r.branch.clone())
            .collect();
        d.choice.branches.sort();
        d.choice.branches.dedup();
        return;
    }
    let host = d.host.clone();
    let mut params = json!({"id":d.project});
    if !d.choice.repo.is_empty() {
        params["repo"] = d.choice.repo.clone().into();
    }
    d.choice.branch_status = Some("Loading branches…".into());
    s.request(&host, "projects.branches", params, move |s, result, _| {
        let d = &mut s.ui.dialog;
        if generation != d.generation || query != d.choice.branch_query {
            return;
        }
        if d.error.is_some() && d.error == d.choice.branch_status {
            d.error=None;
        }
        d.choice.branch_status = None;
        match result {
            Ok(data) => {
                let Some(branches) = data["branches"].as_array() else {
                    d.choice.branch_status = Some("The host did not return a branch list.".into());
                    return;
                };
                d.choice.comparison.supported = data.get("default").is_some();
                d.choice.balance.default_base = data["default"].as_str().unwrap_or_default().into();
                d.choice.git = Some(data["current"].as_str().is_some_and(|s| !s.is_empty()) || !branches.is_empty());
                if d.choice.git==Some(false) && d.choice.picker==Some("branch"){d.choice.picker=None;}
                d.choice.branches = branches.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            }
            Err(message) => d.choice.branch_status = Some(message),
        }
    });
    tx.request_poll();
}

pub(super) fn params(d: &Dialog) -> Result<Value, String> {
    let choice = &d.choice;
    if d.files.items.iter().any(|a|a.is_image()) && !images(d){
        return Err("Choose a chat model with image support or remove the attached pictures.".into());
    }
    if !d.agents.iter().any(|a| a.name == choice.agent && choice.mode.supports(a)) {
        return Err("Select an installed agent.".into());
    }
    let access = if d.kind == Kind::Side {
        "readonly"
    } else {
        ACCESS[choice.access]
    };
    let def=d.agents.iter().find(|a|a.name==choice.agent).unwrap();
    if !choice.mode.allows(def,access){return Err("Choose an access mode supported by this agent.".into());}
    if let Some(info)=&def.provider && def.models.is_empty() && let Some(message)=&info.message{
        return Err(message.clone());
    }
    if choice.worktree && choice.git.is_none() {
        return Err(choice.branch_status.clone().unwrap_or_else(|| "Checking for Git branches…".into()));
    }
    let worktree = choice.worktree && choice.git != Some(false);
    let mut params = json!({
        "projectId":d.project,"prompt":d.body.text.trim(),"agent":choice.agent,
        "model":choice.model.text.trim(),"access":access,"view":if choice.mode==Mode::Terminal{"terminal"} else {"chat"},"worktree":worktree,
    });
    if let Some(level)=choice.effort && def.effort_options(&choice.model.text).contains(&level){
        params["effort"]=json!(level);
    }
    if let Some(summary)=&d.summary{params["attachments"]=json!([summary]);}
    let branch = choice.branch.text.trim();
    if !choice.repo.is_empty() {
        params["repo"] = choice.repo.clone().into();
    }
    if !branch.is_empty() && choice.git != Some(false) {
        params[if worktree { "base" } else { "branch" }] = branch.into();
    }
    Ok(params)
}

fn change(s: &mut State, which: &'static str, index: usize, tx: &mut Tx) {
    let d = &mut s.ui.dialog;
    d.choice.picker = None;
    match which {
        "project" => {
            let Some(p) = s.projects.get(index) else {
                return;
            };
            if p.id == d.project {
                return;
            }
            let id = p.id.clone();
            let host = s.machine(&id).to_owned();
            drafts::capture(s);
            let target=drafts::Target::dialog(s,&id,"");
            let saved=target.as_ref().and_then(|key|drafts::recover(s,key)).cloned();
            let pref=preferred(s,&host);
            let d = &mut s.ui.dialog;
            d.target=target;
            d.files=Default::default();
            d.choice.comparison=Default::default();
            d.reattach=saved.as_ref().is_some_and(|r|r.reattach);
            d.body=TextEdit::new(saved.as_ref().map(|r|r.text.clone()).unwrap_or_default()).with_return_inserts_newline(true);
            if d.host!=host{
                d.choice.agent.clear();
                d.choice.model.clear();
                d.choice.effort=None;
                d.choice.mode=Mode::Chat;
            }
            if let Some(entry)=saved{drafts::set_choice(&mut d.choice,&entry);}
            else if let Some(pref)=pref{d.choice.use_agent(pref);}
            d.generation = d.generation.wrapping_add(1);
            d.project = id;
            d.summary=None;
            d.host = host;
            d.choice.repo = String::new();
            d.choice.branch = TextEdit::default();
            d.choice.branches.clear();
            load(s, tx);
        }
        "repo" => {
            if let Some(repo) = s
                .projects
                .iter()
                .find(|p| p.id == d.project)
                .and_then(|p| p.repos.get(index))
            {
                d.choice.repo = repo.name.clone();
                d.choice.comparison=Default::default();
                d.choice.branch.clear();
                d.choice.git = None;
                branches(s, tx);
            }
        }
        "branch" => {
            if let Some(name) = d.choice.branches.get(index) {
                d.choice.branch = TextEdit::new(name.clone());
            }
        }
        "agent" => select_agent(d, index),
        "model" => {
            if let Some(value) = d
                .agents
                .iter()
                .find(|a| a.name == d.choice.agent)
                .and_then(|a| a.models.get(index))
            {
                d.choice.model = TextEdit::new(value.clone());
                d.choice.effort=None;
            }
        }
        "access" => d.choice.access = index,
        _ => {}
    }
    tx.focus_when_shown("dialog-input", false);
    tx.request_poll();
}

fn picker(s: &State, which: &'static str, ico: &str, caption: &str) -> El {
    let t = &s.theme;
    let active = s.ui.dialog.choice.picker == Some(which);
    row()
        .key(format!("choose-{which}"))
        .label(format!("Select {which}"))
        .role("button")
        .focusable(true)
        .h(34.)
        .w(0.)
        .min_w(0.)
        .grow(1.)
        .center_y()
        .gap(7.)
        .px(10.)
        .radius(8.)
        .fill(c(if active { t.selected } else { t.panel }))
        .border(1., c(t.border))
        .hover(c(t.hover))
        .child(icon(ico, 14., t.muted))
        .child(
            label(caption, 13., 500., t.text)
                .w(0.)
                .min_w(0.)
                .grow(1.)
                .truncate(),
        )
        .child(icon("chev-d", 12., t.muted))
        .on_press(move |s: &mut State, tx: &mut Tx| {
            let p = &mut s.ui.dialog.choice.picker;
            *p = (*p != Some(which)).then_some(which);
            if *p==Some("model"){s.ui.dialog.choice.filter.clear();}
            else if *p == Some("branch") {
                branches(s, tx);
            }
        })
}

fn choices(s: &State, which: &'static str) -> El {
    let t = &s.theme;
    let d = &s.ui.dialog;
    let mut list = col()
        .key("dialog-choices")
        .role("listbox")
        .w_full()
        .max_h(155.)
        .scroll(ScrollSpec::default())
        .padding(4.)
        .radius(9.)
        .fill(c(t.side));
    if which=="placement"{return balance::menu(s,list);}
    let items = match which {
        "branch" => d
            .choice
            .branches
            .iter()
            .map(|name| (name.clone(), *name == d.choice.branch.text))
            .collect(),
        "project" => s
            .projects
            .iter()
            .map(|p| {
                let host = s.machine(&p.id);
                let name = if host.is_empty() {
                    p.name.clone()
                } else {
                    format!("{} · {host}", p.name)
                };
                (name, p.id == d.project)
            })
            .collect(),
        "repo" => s
            .projects
            .iter()
            .find(|p| p.id == d.project)
            .into_iter()
            .flat_map(|p| &p.repos)
            .map(|r| (r.name.clone(), r.name == d.choice.repo))
            .collect(),
        "agent" => d
            .agents
            .iter()
            .map(|a| (a.provider.as_ref().map_or_else(||a.name.clone(),|p|p.label.clone()), a.name == d.choice.agent))
            .collect(),
        "model" => d
            .agents
            .iter()
            .find(|a| a.name == d.choice.agent)
            .into_iter()
            .flat_map(|a| a.models.iter().map(move|id| {
                let name=a.provider.as_ref().and_then(|p|p.labels.get(id)).filter(|n|*n!=id)
                    .map_or_else(||id.clone(),|label|format!("{label}  ·  {id}"));
                (name,id==&d.choice.model.text)
            }))
            .collect(),
        "access" => ACCESS
            .iter()
            .enumerate()
            .map(|(i, name)| (name.to_string(), i == d.choice.access))
            .collect(),
        _ => Vec::new(),
    };
    if items.is_empty() {
        let hint = if which == "branch" {
            d.choice
                .branch_status
                .as_deref()
                .unwrap_or("No branches found. Enter a Git reference below.")
        } else {
            "No saved choices"
        };
        list = list.child(label(hint, 13., 400., t.dim).wrap().padding(10.));
    }
    let query=d.choice.filter.text.trim().to_lowercase();
    let mut shown=0;
    for (i, (item, selected)) in items.into_iter().enumerate() {
        if which=="agent" && !d.choice.mode.supports(&d.agents[i]){continue;}
        if which=="access" && d.agents.iter().find(|a|a.name==d.choice.agent).is_some_and(|a|!d.choice.mode.allows(a,&item)){continue;}
        if which=="model" && !item.to_lowercase().contains(&query){continue;}
        shown+=1;
        let mut line = row()
            .key(format!("choose-{which}-{i}"))
            .role("option")
            .label(item.clone())
            .focusable(true)
            .w_full()
            .center_y()
            .px(9.)
            .h(30.)
            .radius(6.)
            .hover(c(t.hover))
            .child(label(item, 13., 400., t.text).grow(1.).truncate());
        if selected {
            line = line.child(icon("check", 13., t.accent));
        }
        list = list.child(line.on_press(move |s: &mut State, tx: &mut Tx| change(s, which, i, tx)));
    }
    if shown==0 && which=="model" && !query.is_empty(){
        list=list.child(label("No model matches.",12.,400.,t.muted).padding(7.));
    }
    list
}

pub(super) fn render(s: &State, w: f32) -> El {
    let d = &s.ui.dialog;
    let t = &s.theme;
    let c = &d.choice;
    let mut body = col().w_full().gap(9.);
    if d.kind == Kind::Thread {
        let project = s.projects.iter().find(|p| p.id == d.project);
        let mut row = row().w_full().gap(8.).child(picker(
            s,
            "project",
            "folder",
            project.map_or("Project", |p| &p.name),
        ));
        if project.is_some_and(|p| p.repos.len() > 1) {
            row = row.child(picker(
                s,
                "repo",
                "branch",
                if c.repo.is_empty() {
                    "Repository"
                } else {
                    &c.repo
                },
            ));
        }
        if let Some(selector)=balance::selector(s){row=row.child(selector);}
        body = body.child(row).child(launch::modes(s));
    }
    let selected=d.agents.iter().find(|a|a.name==c.agent);
    let agent=selected.and_then(|a|a.provider.as_ref()).map(|p|p.label.as_str()).unwrap_or(if c.agent.is_empty(){"Agent"}else{&c.agent});
    let mut agent_row = row()
        .w_full()
        .gap(8.)
        .child(picker(s, "agent", "sparkle", agent));
    if d.kind == Kind::Thread && c.mode!=Mode::Plan && (c.mode!=Mode::Terminal || selected.is_some_and(|a|a.chat.is_some())) {
        agent_row = agent_row.child(picker(s, "access", "lock", ACCESS[c.access]));
    }
    if w >= 540. {
        agent_row = agent_row.child(picker(s, "model", "cube", "Models"));
    }
    body = body.child(agent_row);
    if let Some(which) = c.picker {
        if which=="model" && selected.is_some_and(|a|a.models.len()>4){
            body=body.child(field(&c.filter,"dialog-model-filter","Filter models","Find a model or alias",t,false).w_full()
                .on_edit(|s:&mut State|&mut s.ui.dialog.choice.filter));
        }
        body = body.child(choices(s, which));
    }
    if let Some(message)=selected.and_then(|a|a.provider.as_ref()?.message.as_ref()){
        body=body.child(label(message,12.,450.,t.waiting).wrap_anywhere());
    }
    let model = field(
        &c.model,
        "dialog-model",
        "Model",
        "Default model or custom model ID",
        t,
        false,
    )
    .w(0.)
    .grow(1.)
    .on_edit(|s: &mut State| &mut s.ui.dialog.choice.model);
    let mut models = row().w_full().gap(8.).child(model);
    if w < 540. {
        models = models.child(picker(s, "model", "cube", "Models"));
    }
    if let Some(add)=compare::button(s){models=models.child(add);}
    body = body.child(models);
    if let Some(comparison)=compare::list(s){body=body.child(comparison);}
    if let Some(message)=balance::hint(s){body=body.child(message);}
    if let Some(levels)=selected.map(|a|a.effort_options(&c.model.text)).filter(|list|!list.is_empty()){
        let mut choices=row().w_full().gap(5.).flex_wrap().center_y().child(label("Reasoning",12.,500.,t.muted));
        for level in std::iter::once(None).chain(levels.iter().copied().map(Some)){
            let name=level.map_or("default",|e|e.as_str());
            choices=choices.child(row().key(format!("choose-effort-{name}")).role("button").label(name).focusable(true)
                .px(9.).py(6.).radius(7.).fill(style::c(if c.effort==level{t.selected}else{t.panel})).hover(style::c(t.hover))
                .child(label(name,12.,500.,if c.effort==level{t.text}else{t.muted}))
                .on_press(move|s:&mut State|s.ui.dialog.choice.effort=level));
        }
        body=body.child(choices);
    }
    if d.kind == Kind::Thread {
        if c.git == Some(false) {
            return body.child(
                row().w_full().gap(10.).center_y()
                    .child(row().key("choose-worktree").role("button").label("Current folder").inert()
                        .center().gap(7.).h(35.).px(12.).radius(9.).fill(style::c(t.panel))
                        .child(icon("folder", 14., t.accent))
                        .child(label("Current folder", 13., 500., t.text)))
                    .child(label("No Git branches here. Saturn will use this folder directly.", 12., 400., t.muted)
                        .key("dialog-no-git").w(0.).grow(1.).wrap())
                    .child(row().key("choose-branch").role("button").label("Check again")
                        .focusable(true).center().px(9.).h(35.).radius(9.).hover(style::c(t.hover))
                        .child(label("Check again",12.,500.,t.accent))
                        .on_press(branches)));
        }
        let toggle = if c.worktree {
            "New worktree"
        } else {
            "Current checkout"
        };
        let branch = if c.worktree {
            "Base branch (default)"
        } else {
            "Branch (current)"
        };
        body = body.child(
            row()
                .w_full()
                .center_y()
                .gap(8.)
                .child(
                    row()
                        .key("choose-worktree")
                        .role("button")
                        .focusable(true)
                        .label(toggle)
                        .gap(7.)
                        .center()
                        .h(35.)
                        .px(12.)
                        .radius(9.)
                        .fill(style::c(t.panel))
                        .hover(style::c(t.hover))
                        .child(icon(
                            if c.worktree { "check" } else { "branch" },
                            14.,
                            t.accent,
                        ))
                        .child(label(toggle, 13., 500., t.text))
                        .on_press(|s: &mut State, _: &mut Tx| {
                            let c = &mut s.ui.dialog.choice;
                            c.worktree = !c.worktree;
                            c.branch = TextEdit::default();
                        }),
                )
                .child(
                    field(&c.branch, "dialog-branch", "Branch", branch, t, false)
                        .w(0.)
                        .grow(1.)
                        .on_edit(|s: &mut State| &mut s.ui.dialog.choice.branch),
                )
                .child(picker(s, "branch", "branch", "Branches")),
        );
    }
    body
}

pub(super) fn images(d:&Dialog)->bool {
    if d.choice.mode==Mode::Terminal{return false;}
    let Some(agent)=d.agents.iter().find(|a|a.name==d.choice.agent) else{return false};
    agent.provider.as_ref().is_none_or(|info|info.has("images") &&
        info.images.get(d.choice.model.text.trim()).copied().unwrap_or(true))
}
