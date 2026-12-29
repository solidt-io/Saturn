//! User initiated changes. The target and machine are captured when a sheet
//! opens so switching sessions or receiving an event cannot redirect a write.
mod thread;
pub(crate) mod files;
pub(crate) mod drafts;
use super::*;
use rune_ui::{ScrollSpec, TextEdit, TextStyle, text_input};
use saturn_base::protocol::{AgentDef, SessionView};

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    #[default]
    Closed,
    Thread,
    Side,
    Settle,
    Rename,
    Folder,
    Clone,
    Project,
    Switch(SessionView),
}

#[derive(Default)]
pub(super) struct Dialog {
    kind: Kind,
    id: String,
    host: String,
    project: String,
    subject: String,
    body: TextEdit,
    files: files::Draft,
    choice: thread::Choice,
    placement: Option<Option<Mode>>,
    agents: Vec<AgentDef>,
    preview: Value,
    summary: Option<saturn_base::protocol::Attachment>,
    target: Option<drafts::Target>,
    reattach: bool,
    error: Option<String>,
    busy: bool,
    generation: u64,
}

impl Dialog {
    fn multiline(&self) -> bool {
        matches!(self.kind, Kind::Thread | Kind::Side | Kind::Settle)
    }
    pub(super) fn visible(&self) -> bool {
        self.kind != Kind::Closed
    }
}

pub(super) fn start(s: &mut State, kind: Kind, target: &str, tx: &mut Tx) {
    let active = s.active();
    let mut next = Dialog {
        kind,
        generation: s.ui.dialog.generation.wrapping_add(1),
        ..Default::default()
    };
    let mut value = String::new();
    match kind {
        Kind::Thread | Kind::Side => {
            let selected = if kind == Kind::Thread && !target.is_empty() {
                s.projects.iter().find(|p| p.id == target)
            } else {
                home::project(s)
            };
            let Some(project) = selected else {
                start(s, Kind::Folder, "", tx);
                return;
            };
            next.project = project.id.clone();
            next.host = s.machine(&project.id).to_owned();
            next.choice.worktree = kind == Kind::Thread;
            if let Some(session) = active.filter(|x| x.project_id == project.id) {
                next.choice.agent = session.agent.clone().unwrap_or_default();
                next.choice.model = TextEdit::new(session.model.clone().unwrap_or_default());
                next.choice.repo = session.repo.clone();
                if kind == Kind::Side {
                    next.placement=s.ui.pending_split;
                    next.id = session.id.clone();
                    next.subject = session.title.clone();
                    next.choice.branch = TextEdit::new(session.branch.clone().unwrap_or_default());
                }
            }
            if kind == Kind::Side {
                if next.id.is_empty() {
                    s.error = Some("Choose a thread for the side chat.".into());
                    return;
                }
                value = target.to_owned();
            }
            if kind==Kind::Thread && let Some(pref)=thread::preferred(s,&next.host){
                next.choice.use_agent(pref);
            }
            next.target=drafts::Target::dialog(s,&next.project,&next.id);
            if let Some(saved) = next.target.as_ref().and_then(|key|drafts::recover(s,key)) {
                drafts::set_choice(&mut next.choice,saved);
                next.reattach=saved.reattach;
                value=if value.is_empty(){saved.text.clone()}else{format!("{}\n\n{value}",saved.text)};
            }
        }
        Kind::Settle | Kind::Rename | Kind::Switch(_) => {
            let Some(session) = (if target.is_empty() {
                active
            } else {
                s.sessions.iter().find(|x| x.id == target)
            }) else {
                s.error = Some("Select a thread first.".into());
                return;
            };
            next.id = session.id.clone();
            next.host = s.machine(&next.id).to_owned();
            next.subject = session.title.clone();
            if kind == Kind::Rename {
                value = next.subject.clone();
            }
            if let Kind::Switch(view) = kind {
                if session.view == view {
                    s.dispatch("focus_chat", tx);
                    return;
                }
                if session.driver.is_none() || !s.sample && session.ref_.is_none() {
                    s.error =
                        Some("This agent has no resumable conversation in the other view.".into());
                    return;
                }
            }
        }
        Kind::Project | Kind::Folder | Kind::Clone => {}
        Kind::Closed => return,
    }
    let generation = next.generation;
    let host = next.host.clone();
    next.body = TextEdit::new(value).with_return_inserts_newline(next.multiline());
    if kind == Kind::Rename {
        next.body.anchor = 0;
    }
    s.ui.dialog = next;
    match kind {
        Kind::Thread | Kind::Side => thread::load(s, tx),
        Kind::Settle => {
            s.request(
                &host,
                "sessions.settle",
                json!({"id":s.ui.dialog.id,"dryRun":true}),
                move |s, r, _| {
                    let d = &mut s.ui.dialog;
                    if d.generation == generation
                        && let Ok(v) = r
                    {
                        d.preview = v;
                    }
                },
            );
        }
        _ => {}
    }
    tx.focus_when_shown(
        if matches!(kind, Kind::Switch(_)) {
            "dialog-cancel"
        } else {
            "dialog-input"
        },
        false,
    );
    tx.request_poll();
}

pub(super) fn close(s: &mut State, _: &mut Tx) {
    let d = &mut s.ui.dialog;
    if d.busy {
        return;
    }
    let generation=d.generation.wrapping_add(1);
    drafts::capture(s);
    s.ui.dialog = Dialog {
        generation,
        ..Default::default()
    };
}

pub(super) fn tick(s:&mut State, now:f64, tx:&mut Tx)->bool {
    if thread::compare::tick(s,tx) || thread::balance::tick(s,tx){return true;}
    let d=&s.ui.dialog;
    d.kind==Kind::Thread && d.target.is_some() && d.target==drafts::Target::dialog(s,&d.project,&d.id)
        && thread::tick(s,now,tx)
}

fn submit(s: &mut State, tx: &mut Tx) {
    submit_inner(s,None,tx);
}

fn submit_inner(s:&mut State,expanded:Option<String>,tx:&mut Tx){
    let d=&s.ui.dialog;
    if matches!(d.kind,Kind::Thread|Kind::Side) &&
        (d.target.is_none() || d.target!=drafts::Target::dialog(s,&d.project,&d.id)){
        s.ui.dialog.error=Some("The destination changed. Close this draft and confirm the project again.".into());
        return;
    }
    let d = &mut s.ui.dialog;
    if d.busy {
        return;
    }
    if thread::compare::blocked(d) {
        return;
    }
    let kind = d.kind;
    let text = d.body.text.trim();
    if text.is_empty() && d.files.items.is_empty() && !matches!(kind, Kind::Settle | Kind::Switch(_)) {
        d.error = Some("Fill in the field to continue.".into());
        return;
    }
    let (method, mut params) = match kind {
        Kind::Thread | Kind::Side => match thread::params(d) {
            Ok(p) => (thread::method(d), p),
            Err(error) => {
                d.error = Some(error);
                return;
            }
        },
        Kind::Rename => ("sessions.rename", json!({"id":d.id,"title":text})),
        Kind::Switch(view) => ("sessions.view", json!({"id":d.id,"view":view})),
        Kind::Settle => ("sessions.settle", json!({"id":d.id,"notes":text})),
        Kind::Folder => ("projects.add", json!({"paths":[text]})),
        Kind::Clone => ("projects.clone", json!({"url":text})),
        Kind::Project => ("projects.create", json!({"name":text})),
        Kind::Closed => return,
    };
    if let Some(prompt)=expanded {
        params["prompt"]=prompt.into();
    } else if matches!(kind,Kind::Thread|Kind::Side) && crate::chat::links::candidate(text) {
        let prompt=text.to_owned();
        let attachments=d.files.items.clone();
        let comparison=thread::comparison_key(d);
        let generation=d.generation;
        let host=d.host.clone();
        let automatic=thread::balance::active(d);
        let destination=format!("{} · {}",if automatic{"Automatic · Review the destination next"}else if host.is_empty(){"Local"}else{&host},d.choice.agent);
        return crate::chat::links::review(s,prompt,destination,tx,move|s,prompt,tx|{
            let dialog=&s.ui.dialog;
            if generation==dialog.generation && kind==dialog.kind && host==dialog.host && thread::method(dialog)==method
                && thread::comparison_key(dialog)==comparison && automatic==thread::balance::active(dialog)
                && crate::chat::attachments::same(&dialog.files.items,&attachments)
                && thread::params(dialog).as_ref()==Ok(&params){
                submit_inner(s,Some(prompt),tx);
            }else{s.error=Some("The new thread changed. Review the draft again.".into());}
        });
    }
    if thread::compare::active(d) {return thread::compare::review(s,params,tx);}
    if thread::balance::active(d) {return thread::balance::start(s,params,tx);}
    d.busy = true;
    d.error = None;
    let host = d.host.clone();
    let generation = d.generation;
    let source = d.id.clone();
    let placement=d.placement;
    crate::chat::attachments::compose(s,&host.clone(), method, params, move |s, r, tx| {
        if generation != s.ui.dialog.generation {
            return;
        }
        s.ui.dialog.busy = false;
        let v = match r {
            Ok(v) => v,
            Err(error) => {
                s.ui.dialog.error = Some(error);
                return;
            }
        };
        if kind==Kind::Thread && v["id"].is_string() {
            thread::balance::manual_success(s);
            sidebar::remember_agent(s,&host,s.ui.dialog.choice.selection());
        }
        s.ui.dialog.body = TextEdit::default();
        close(s, tx);
        match kind {
            Kind::Thread | Kind::Side => {
                if kind == Kind::Side
                    && let Some(id) = v["id"].as_str()
                {
                    if s.active.as_deref()==Some(&source) && s.root.has_slot(Slot::Chat) && s.root.has_slot(Slot::Editor) {
                        s.ui.place(id,placement.or(Some(None)));
                    }
                    s.ui.parents.insert(id.to_owned(), source);
                }
                let planning = if method=="compose.plan" {v["id"].as_str().map(str::to_owned)} else {None};
                s.open_reply(&host, Ok(v), tx);
                if let Some(id) = planning {crate::chat::started_plan(s,&id);}
                s.dispatch("focus_input", tx);
            }
            Kind::Settle => {
                s.sessions.retain(|x| x.id != source);
                if s.active.as_deref() == Some(&source) {
                    s.home(None, tx);
                }
                s.notice = Some(if let Some(path) = v["path"].as_str() {
                    format!("Settled to {path}")
                } else {
                    "Thread settled.".into()
                });
            }
            Kind::Folder | Kind::Clone | Kind::Project => match serde_json::from_value::<Project>(v) {
                Ok(project) => {
                    let id = project.id.clone();
                    s.put_project(&host, project);
                    s.home(Some(id), tx);
                }
                Err(e) => s.error = Some(e.to_string()),
            },
            Kind::Rename | Kind::Switch(_) => {
                let old = s.active().map(|x| x.view);
                match serde_json::from_value::<Session>(v) {
                    Ok(row) => {
                        s.put_session(&host, row);
                        if old != s.active().map(|x| x.view) {
                            s.reopen(tx);
                        }
                    }
                    Err(e) => s.error = Some(e.to_string()),
                }
            }
            Kind::Closed => {}
        }
    });
    tx.request_poll();
}

fn field(edit:&TextEdit,key:&str,name:&str,placeholder:&str,t:&Appearance,multiline:bool)->El{
    style_field(text_input(edit,TextStyle::new(14.,400.).lh(21.)),key,name,placeholder,t,multiline)
}

fn style_field(
    input:El,
    key: &str,
    name: &str,
    placeholder: &str,
    t: &Appearance,
    multiline: bool,
) -> El {
    let mut e = input
        .key(key.to_owned())
        .label(name.to_owned())
        .color(c(t.text))
        .placeholder(placeholder.to_owned(), c(t.dim))
        .min_w(0.)
        .fill(c(t.background))
        .border(1., c(t.border))
        .radius(9.);
    if multiline {
        e = e.min_h(126.).padding(11.).wrap_anywhere().reveal_caret_on_focus(true);
    } else {
        e = e.single_line().h(36.).px(10.).center_y();
    }
    e
}

fn key(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if crate::chat::prompt::compose_key(s,ev,tx){return true;}
    if ev.key == Key::Escape {
        close(s, tx);
        return true;
    }
    if ev.key == Key::Enter && ev.mods.cmd {
        submit(s, tx);
        return true;
    }
    false
}

fn text(kind: Kind) -> (&'static str, &'static str, &'static str, &'static str) {
    match kind {
        Kind::Thread => (
            "New thread",
            "Start an agent in a project.",
            "What should we work on?",
            "Start thread",
        ),
        Kind::Side => (
            "New side chat",
            "Read-only chat on the same branch. The first message includes only the context you choose.",
            "Ask a question…",
            "Start side chat",
        ),
        Kind::Rename => (
            "Rename thread",
            "Choose a name for this thread.",
            "Thread title",
            "Rename",
        ),
        Kind::Settle => (
            "Settle thread",
            "Writes a summary to the project wiki, stops the thread and archives it.",
            "Notes (optional)",
            "Settle",
        ),
        Kind::Project => (
            "New project",
            "Saturn will create an empty workspace on this machine.",
            "Project name",
            "Create project",
        ),
        Kind::Clone => (
            "Clone repository",
            "Enter a Git URL or GitHub owner/name. Saturn will use the configured clone directory.",
            "https://github.com/owner/repository.git",
            "Clone",
        ),
        Kind::Folder => (
            "Add project",
            "Choose an existing folder on this machine.",
            "Absolute path or ~/folder",
            "Add folder",
        ),
        Kind::Switch(SessionView::Chat) => (
            "Switch to chat",
            "Saturn will stop this terminal and resume the conversation in chat.",
            "",
            "Switch to chat",
        ),
        Kind::Switch(SessionView::Terminal) => (
            "Switch to terminal",
            "Saturn will leave the chat view and resume this conversation in the agent CLI.",
            "",
            "Switch to terminal",
        ),
        Kind::Closed => unreachable!(),
    }
}

pub(super) fn render(s: &State, cx: &Cx<State>) -> Option<El> {
    let (width,height)=cx.window_size();
    if let Some(popup)=thread::compare::popup(s,width,height){return Some(popup);}
    if let Some(popup)=thread::balance::popup(s,width,height){return Some(popup);}
    let d = &s.ui.dialog;
    if !d.visible() {
        return None;
    }
    let (w, h) = cx.window_size();
    let t = &s.theme;
    let (name, sub, placeholder, ok) = text(d.kind);
    let ok = if d.kind==Kind::Thread {thread::submit_text(d)}else{ok};
    let mut panel = col()
        .key("dialog")
        .role("dialog")
        .label(name)
        .modal_tx(true, close)
        .on_key_preview(key)
        .w((w - 32.).min(620.))
        .max_h(h * 0.86)
        .scroll(ScrollSpec::default())
        .gap(12.)
        .px(20.)
        .py(18.)
        .radius(12.)
        .fill(c(t.elevated))
        .border(1., c(t.border))
        .child(label(name, 19., 600., t.text))
        .child(label(sub, 13., 400., t.muted).wrap());
    if matches!(d.kind,Kind::Folder|Kind::Clone) && !d.busy {
        let mut sources=row().center_y().gap(8.);
        let clone=d.kind==Kind::Clone;
        let (caption,action)=if clone{("Choose folder","add_project")}else{("Clone from URL","clone_project")};
        sources=sources.child(button("dialog-source",caption,action)
            .h(28.).px(10.).fill(c(t.button)).child(label(caption,12.,500.,t.text)));
        if pages::available(s,"review"){
            sources=sources.child(row().key("dialog-repositories").role("button").label("Browse repositories")
                .focusable(true).center().px(10.).h(28.).radius(14.).fill(c(t.button)).hover(c(t.hover))
                .child(label("Browse repositories",12.,500.,t.text))
                .on_press(|s:&mut State,tx:&mut Tx|{close(s,tx);s.dispatch("review.repositories",tx);}));
        }
        panel=panel.child(sources);
    }
    if !d.subject.is_empty() && d.kind != Kind::Rename {
        panel = panel.child(label(&d.subject, 13., 550., t.text).truncate());
    }
    if matches!(d.kind, Kind::Thread | Kind::Side) {
        let controls = thread::render(s,w);
        panel = panel.child(if d.busy {controls.inert()}else{controls});
    }
    if !matches!(d.kind, Kind::Switch(_)) {
        if let Some(tools)=crate::chat::prompt::compose_tools(s){panel=panel.child(if d.busy{tools.inert()}else{tools});}
        let mut input = style_field(
            d.files.format.field(&d.body, TextStyle::new(14., 400.).lh(21.), t),
            "dialog-input",
            placeholder,
            placeholder,
            t,
            d.multiline(),
        )
        .w_full()
        .on_edit(|s: &mut State| &mut s.ui.dialog.body);
        input=crate::chat::attachments::compose_input(s,input);
        if matches!(d.kind,Kind::Thread|Kind::Side){input=input.on_input_change(crate::chat::prompt::compose_changed);}
        if !d.multiline() {
            input = input.on_submit(submit);
        }
        if d.multiline(){
            input=col().key("dialog-viewport").w_full().h(126.).scroll(ScrollSpec{stick_bottom:false}).child(input);
        }
        panel = panel.child(if d.busy { input.inert() } else { input });
    }
    if let Some(menu)=crate::chat::prompt::compose_menu(s){panel=panel.child(menu);}
    panel=crate::chat::attachments::compose_panel(s,panel);
    if d.reattach && !d.body.text.is_empty() {
        panel=panel.child(label("Recovered text only. Reattach context before sending.",13.,500.,t.muted).wrap());
    }
    if let Some(summary)=&d.summary {
        let remove=row().key("dialog-summary-remove").role("button").label("Remove summary").focusable(true)
            .h(26.).px(8.).radius(8.).hover(c(t.hover)).child(icon("x",14.,t.muted))
            .on_press(|s:&mut State|s.ui.dialog.summary=None);
        panel=panel.child(row().key("dialog-summary").w_full().center_y().gap(8.)
            .child(label(&summary.label,13.,500.,t.text).min_w(0.).grow(1.).truncate())
            .child(if d.busy{remove.inert()}else{remove}));
    }
    if let Some(preview) = thread::preview(s) {
        panel=panel.child(preview);
    }
    if let Some(path) = d.preview["path"].as_str() {
        panel = panel.child(style::mono(path, 12., t.muted).wrap());
    }
    if let Some(error) = &d.error {
        panel = panel.child(label(error, 13., 450., t.error).wrap());
    }
    let mut footer = row().w_full().center_y().gap(8.);
    if matches!(d.kind,Kind::Thread|Kind::Side){footer=footer.child(crate::chat::attachments::compose_button(s)).child(crate::chat::prompt::compose_toggle(s)).child(crate::chat::prompt::compose_button(s));}
    if d.multiline() {
        footer = footer.child(label("Ctrl Enter", 12., 400., t.dim));
    }
    let submit=button("dialog-accept", ok, "dialog_submit")
        .px(15.)
        .fill(c(t.space))
        .child(label(if d.busy { "Working…" } else { ok }, 13., 600., t.side));
    footer = footer
        .child(spring())
        .child(
            button("dialog-cancel", "Cancel", "dialog_close")
                .px(13.)
                .border(1., c(t.border))
                .fill(c(t.button))
                .child(label("Cancel", 13., 500., t.text)),
        )
        .child(if thread::compare::blocked(d) { submit.inert().opacity(0.5) } else { submit });
    panel = panel.child(if d.busy { footer.inert() } else { footer });
    Some(shade(h).child(panel))
}

pub(crate) fn continue_from(s:&mut State,row:&Session,tx:&mut Tx){
    let Some(path)=row.summary_path.as_ref().filter(|path|!path.is_empty()) else{return;};
    if !s.projects.iter().any(|p|p.id==row.project_id){return;}
    start(s,Kind::Thread,&row.project_id,tx);
    let dialog=&mut s.ui.dialog;
    if dialog.kind!=Kind::Thread || dialog.project!=row.project_id{return;}
    dialog.reattach=false;
    dialog.summary=Some(saturn_base::protocol::Attachment{
        kind:saturn_base::protocol::AttachmentKind::File,
        label:format!("Settled · {}",row.title),value:path.clone()
    });
    dialog.choice.agent=row.agent.clone().unwrap_or_default();
    dialog.choice.model=TextEdit::new(row.model.clone().unwrap_or_default());
    dialog.choice.branch=TextEdit::new(row.branch.clone().unwrap_or_default());
    if !row.repo.is_empty() && dialog.choice.repo!=row.repo{
        dialog.choice.repo=row.repo.clone();
        thread::branches(s,tx);
    }
    seed(s,format!("Continue the work from “{}”. Read the attached summary first.",row.title));
}

pub(super) fn seed(s:&mut State,prompt:String){
    let dialog=&mut s.ui.dialog;
    if dialog.kind==Kind::Thread{
        let text=if dialog.body.text.is_empty(){prompt}else{format!("{}\n\n{prompt}",dialog.body.text)};
        dialog.body=TextEdit::new(text).with_return_inserts_newline(true);
    }
}

pub(super) fn dispatch(s: &mut State, action: &str, tx: &mut Tx) -> bool {
    let (name, arg) = action.split_once(':').unwrap_or((action, ""));
    let kind = match name {
        "dialog_close" => {
            close(s, tx);
            return true;
        }
        "dialog_submit" => {
            submit(s, tx);
            return true;
        }
        "rename" => Kind::Rename,
        "new_thread" => Kind::Thread,
        "side_chat" => Kind::Side,
        "settle" => Kind::Settle,
        "add_project" => Kind::Folder,
        "clone_project" => Kind::Clone,
        "new_project" => Kind::Project,
        "terminal_view" => Kind::Switch(SessionView::Terminal),
        "chat_view" => Kind::Switch(SessionView::Chat),
        _ => return false,
    };
    start(s, kind, arg, tx);
    true
}
