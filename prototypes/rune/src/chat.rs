//! A Rune UI conversation. State lives outside the element tree so a layout
//! reload preserves drafts, active requests and expanded work.
mod approval;
pub(crate) mod attachments;
mod background;
pub(crate) use background::{background,task_preview,observe,invalidate};
mod composer;
mod fresh;
pub(crate) mod handoff;
pub(crate) mod prompt;
#[path = "chat/markdown/conversation.rs"]
pub(crate) mod conversation;
mod limits;
mod history;
pub(crate) mod keyboard;
pub(crate) mod links;
pub(crate) fn visible_prompt(text:&str)->&str{
    links::strip(saturn_base::protocol::visible_prompt(text))
}
pub(crate) use limits::{forget_limit,limited,sync_limits};
mod models;
pub(crate) mod markdown;
#[path = "chat/markdown/desktop.rs"]
mod markdown_host;
mod pictures;
pub(crate) use pictures::annotate::{visible as picture_open, modal as picture_modal};
pub(crate) fn picture_tick(s: &mut State, tx: &mut Tx) -> bool {
    pictures::annotate::tick(s, tx) | attachments::tick(s)
}
pub(crate) use pictures::capabilities as picture_capabilities;
pub(crate) mod rewind;
mod plan;
pub(crate) use plan::started as started_plan;
mod sample;
#[cfg(test)]
mod tests;
mod timeline;
pub(crate) use timeline::restore as restore_position;
pub(crate) mod workspace;

pub use attachments::{attach_png, try_attach_png};
pub(crate) use attachments::stage_files;
use std::collections::{HashMap, HashSet, VecDeque};

use crate::{
    Appearance, State,
    style::{c, icon, label, mono, spring, surface},
};
use composer::Menu;
use rune_ui::{Cx, El, ScrollSpec, TextEdit, TextStyle, Tx, col, el, row, text_input};
pub use sample::{sample_meta, transcript};
use saturn_base::protocol::{
    Access, ChatApproval, ChatDriver, ChatItem as Item, ChatState, ChatTarget, SessionView, Tone, ToolStatus,
};
use serde_json::{Value, json};

const INPUT: &str = "chat-input";
const LOG: &str = "chat-log";

pub(crate) fn saved_messages(s:&State,id:&str)->Option<Value>{
    let thread=s.chat.threads.get(id)?;
    let text=thread.items.iter().filter(|item| matches!(item,Item::User{..}|Item::Assistant{..}));
    Some(json!({"items":text.collect::<Vec<_>>()}))
}

#[derive(Default)]
pub struct Chat {
    range:crate::commands::Selection,
    review:Option<links::Review>,
    handoff:Option<handoff::Review>,
    rewind:rewind::Manager,
    threads: HashMap<String, Thread>,
    limits: HashMap<String, limits::Host>,
    observed: HashSet<String>,
    toggled: HashSet<String>,
    scroll: timeline::Scroll,
    workspace: workspace::Workspace,
    pictures: pictures::Pictures,
    pub(crate) markdown: markdown::Interaction,
    conversation:conversation::Tools,
    shell_starting: bool,
    prompt:prompt::Controller,
    menu: Option<Menu>,
    models:models::Picker,
    checked_targets:HashSet<String>,
    fresh_capable:HashSet<String>,
    model: TextEdit,
    focused: bool,
    away: bool,
    generation: u64,
}

pub(crate) fn capabilities(s:&mut State,machine:&str,hello:&Value){
    rewind::capabilities(s,machine,hello);
    picture_capabilities(s,machine,hello);
    if hello["capabilities"]["chat.expectedTarget"]==1 {
        s.chat.checked_targets.insert(machine.to_owned());
    } else {
        s.chat.checked_targets.remove(machine);
    }
    if hello["capabilities"]["chat.fresh"]==1 {
        s.chat.fresh_capable.insert(machine.to_owned());
    } else {
        s.chat.fresh_capable.remove(machine);
    }
}

struct Queued {
    expected:Option<ChatTarget>,
    text: String,
    plan: bool,
    attachments: Vec<attachments::Attachment>,
}

#[derive(Default)]
struct Thread {
    observation:u64,
    machine: String,
    items: Vec<Item>,
    approvals: Vec<ChatApproval>,
    answers: HashMap<(String, String), approval::Answer>,
    busy: bool,
    ready: bool,
    turns: HashMap<String, Value>,
    turn_order:Vec<String>,
    undone:HashSet<(String,String)>,
    usage: Value,
    resume: Value,
    resume_ticket: u64,
    hints: bool,
    suggestion: Option<String>,
    citations:Vec<conversation::Citation>,
    draft: TextEdit,
    format:prompt::Format,
    recovery: Option<crate::view::drafts::Target>,
    reattach: bool,
    recalled: Option<history::Position>,
    plan: bool,
    fresh: bool,
    plans: plan::Plans,
    preview: bool,
    attachments: Vec<attachments::Attachment>,
    queue: VecDeque<Queued>,
    turn_finished: bool,
    sending: bool,
    pending_choice:Option<models::Pending>,
    transfer: Option<attachments::Transfer>,
    held: bool,
    paused: bool,
    warning: Option<String>,
}

impl Thread {
    fn reset(&mut self, data: ChatState) {
        self.items = data.items;
        self.ready = data.ready;
        self.busy = data.busy;
        self.hints = data.suggestions;
        self.suggestion = data.suggestion;
        self.set_approvals(data.approvals);
    }

    fn set_approvals(&mut self, approvals: Vec<ChatApproval>) {
        self.answers.retain(|(id, q), _| {
            approvals
                .iter()
                .any(|a| a.id == *id && a.questions.iter().any(|x| x.id == *q))
        });
        for a in &approvals {
            for q in &a.questions {
                self.answers
                    .entry((a.id.clone(), q.id.clone()))
                    .or_insert_with(|| approval::Answer::new(q.secret));
            }
        }
        self.approvals = approvals;
    }

    fn put(&mut self, item: Item) {
        match self.items.iter_mut().rev().find(|it| it.id() == item.id()) {
            Some(old) => *old = item,
            None => self.items.push(item),
        }
    }

    fn delta(&mut self, id: &str, text: &str) {
        match self.items.iter_mut().rev().find(|it| it.id() == id) {
            Some(Item::Assistant { text: body, .. } | Item::Reasoning { text: body, .. }) => {
                body.push_str(text)
            }
            Some(Item::Tool { output, .. }) => output.get_or_insert_default().push_str(text),
            _ => {}
        }
    }
}

fn current(s: &State) -> Option<&Thread> {
    s.chat.threads.get(s.active.as_deref()?)
}

// Called only from handlers installed by an open thread.
fn current_mut(s: &mut State) -> &mut Thread {
    s.chat
        .threads
        .get_mut(s.active.as_deref().expect("chat session"))
        .expect("open chat")
}

pub fn dismiss(s: &mut State) {
    conversation::reset(s);
    s.chat.pictures.zoom = None;
    s.chat.pictures.annotation = None;
    s.chat.pictures.compose_zoom = None;
    s.chat.menu = None;
}

/// A stopped or archived chat can emit an idle event. Its unsent queue
/// must stay local until the user explicitly chooses to send or remove it.
pub(crate) fn pause_queue(s: &mut State, id: &str) {
    if let Some(thread) = s.chat.threads.get_mut(id)
        && !thread.queue.is_empty() {
        thread.paused = true;
    }
}

pub fn focus(tx: &mut Tx) {
    tx.focus(INPUT, false);
}

pub(crate) fn insert_dictation(s: &mut State, text: &str, tx: &mut Tx) {
    if current(s).is_some() {
        let thread = current_mut(s);
        thread.preview = false;
        let draft = &mut thread.draft;
        if !draft.text.is_empty() && !draft.text.ends_with(char::is_whitespace) {
            draft.insert(" ");
        }
        draft.insert(text);
        focus(tx);
    }
}

/// Review prompts belong after the current draft. An old selection in the
/// composer must never cause a user's text to be replaced.
pub(crate) fn append_draft(s: &mut State, text: &str, tx: &mut Tx) {
    if current(s).is_some() {
        let draft = &mut current_mut(s).draft;
        let end = draft.text.len();
        draft.set_selection(end, end);
        insert(s, text, tx);
    }
}

pub fn insert(s: &mut State, text: &str, tx: &mut Tx) {
    if current(s).is_some() {
        let thread = current_mut(s);
        thread.preview = false;
        if !thread.draft.text.is_empty() {
            thread.draft.insert("\n\n");
        }
        thread.draft.insert(text);
        focus(tx);
    }
}

pub fn scroll_to_end(tx: &mut Tx) {
    tx.scroll_to_bottom_instant(LOG);
}

fn decode(result:crate::client::Reply,id:&str)->Result<ChatState,String>{
    result.and_then(|mut data| {
                if let Some(obj) = data.as_object_mut() {
                    obj.entry("sessionId").or_insert_with(|| json!(id));
                    obj.entry("approvals").or_insert_with(|| json!([]));
                }
                serde_json::from_value::<ChatState>(data).map_err(|e| e.to_string())
            }) .and_then(|state|if state.session_id==id{Ok(state)}else{Err("The daemon returned another conversation.".into())})
}

mod recovery;
pub(crate) use recovery::{has_draft,recover_profile,recovery_text};

pub fn open(s: &mut State, tx: &mut Tx) {
    let chat = &mut s.chat;
    chat.generation = chat.generation.wrapping_add(1);
    chat.toggled.clear();
    chat.handoff = None;
    chat.rewind.close();
    chat.pictures.clear();
    chat.markdown.clear();
    chat.conversation=Default::default();
    chat.scroll = timeline::Scroll::default();
    chat.workspace = workspace::Workspace::default();
    chat.menu = None;
    chat.models=Default::default();
    chat.focused = false;
    chat.away = false;
    let Some(session) = s.active().filter(|x| x.view == SessionView::Chat) else {
        return;
    };
    let id = session.id.clone();
    let machine = s.machine(&id).to_owned();
    recovery::load(s);
    let thread = s.chat.threads.entry(id.clone()).or_default();
    if thread.machine != machine {
        *thread = Thread {
            machine: machine.clone(),
            ..Thread::default()
        };
    }
    thread.observation=thread.observation.wrapping_add(1);
    thread.plans.clear_confirmation();
    thread.ready = false;
    thread.warning = None;
    let generation = s.chat.generation;
    if s.active().is_some_and(|row| row.driver==Some(ChatDriver::Provider)){models::load(s,true,false);}
    s.request(
        &machine,
        "chat.get",
        json!({"id":id}),
        move |s, result, tx| {
            if generation != s.chat.generation || s.active.as_ref() != Some(&id) {
                return;
            }
            let state = decode(result,&id);
            match state {
                Ok(data) => {
                    current_mut(s).reset(data);
                    refresh(s);
                    flush(s, &id);
                    timeline::restore(s,tx);
                }
                Err(e) => {
                    let thread = current_mut(s);
                    if !thread.queue.is_empty() {
                        thread.paused = true;
                    }
                    thread.warning = Some(e);
                }
            }
        },
    );
    scroll_to_end(tx);
}

// The callback must still belong to this session when an asynchronous reply arrives.
fn request(
    s: &mut State,
    method: &str,
    mut params: Value,
    done: impl FnOnce(&mut State, Value, &mut Tx) + 'static,
) {
    let Some(id) = s.active.clone() else { return };
    let generation = s.chat.generation;
    let machine = s.machine(&id).to_owned();
    let optional = matches!(method, "chat.turns" | "chat.context")
        || (method == "chat.resume" && params["mode"].is_null());
    params["id"] = json!(id);
    s.request(&machine, method, params, move |s, result, tx| {
        if s.chat.generation != generation || s.active.as_ref() != Some(&id) {
            return;
        }
        match result {
            Ok(v) => done(s, v, tx),
            Err(e) if !optional => current_mut(s).warning = Some(e),
            Err(_) => {}
        }
    });
}

fn tell(s: &mut State, method: &str, params: Value) {
    request(s, method, params, |_, _, _| {});
}

fn refresh(s: &mut State) {
    let Some(thread) = current(s).filter(|x| x.ready) else {
        return;
    };
    let busy = thread.busy;
    limits::resume(s,None);
    if busy {
        return;
    }
    request(s, "chat.context", json!({}), |s, v, _| {
        current_mut(s).usage = v
    });
    if let Some(id) = s.active.clone()
        && (s.chat.workspace.forced || current(s).is_some_and(|thread| matches!(thread.items.last(), Some(Item::Assistant { .. }))))
    {
        workspace::refresh(s, &id);
    }
    plan::turns(s);
}

pub fn event(s: &mut State, machine: &str, name: &str, data: &Value, tx: &mut Tx) {
    let Some(id) = data["sessionId"].as_str() else {
        return;
    };
    if name == "chat.limited" {
        if let Some(value) = data["limited"].as_bool() {
            limits::changed(s,machine,id,value);
        }
        return;
    }
    let Some(thread) = s.chat.threads.get_mut(id).filter(|t| t.machine == machine) else {
        return;
    };
    let was_busy = thread.busy;
    match name {
        "chat.reset" => {
            if let Ok(state) = serde_json::from_value(data.clone()) {
                thread.reset(state);
            }
        }
        "chat.item" => {
            if let Ok(it) = serde_json::from_value(data["item"].clone()) {
                thread.put(it);
            }
        }
        "chat.delta" => {
            if let (Some(id), Some(text)) = (data["itemId"].as_str(), data["text"].as_str()) {
                thread.delta(id, text);
            }
        }
        "chat.status" => {
            thread.busy = data["busy"] == true;
            if let Ok(approvals) = serde_json::from_value(data["approvals"].clone()) {
                thread.set_approvals(approvals);
            }
        }
        "chat.suggestion" => {
            thread.hints = data["enabled"] == true;
            thread.suggestion = data["text"].as_str().map(str::to_owned);
        }
        _ => return,
    }
    let started = !was_busy && thread.busy;
    let done = name == "chat.reset" || (was_busy && !thread.busy);
    if done && thread.sending {
        // A very fast turn can finish before the send acknowledgement.
        thread.turn_finished = !thread.busy;
    }
    if s.active.as_deref() == Some(id) {
        if name == "chat.reset" {
            timeline::restore(s,tx);
        }
        if done {
            conversation::refresh(s,tx);
            refresh(s);
        } else if started {
            limits::resume(s,None);
        }
    }
    if done {
        flush(s, id);
    }
}

fn flush(s: &mut State, id: &str) {
    if s.chat.threads.get(id).is_some_and(|thread| !thread.busy) {
        attachments::submit(s, id);
    }
}

fn button(key: impl Into<String>, title: impl Into<String>, t: &Appearance) -> El {
    row()
        .key(key.into())
        .label(title.into())
        .role("button")
        .focusable(true)
        .center()
        .h(26.)
        .px(8.)
        .radius(7.)
        .hover(c(t.hover))
}

fn tool(key: impl Into<String>, name: &str, title: &str, size: f32, t: &Appearance) -> El {
    button(key, title, t)
        .px(0.)
        .size(28., 28.)
        .radius(14.)
        .child(icon(name, size, t.muted))
}

pub fn render(s: &State, cx: &mut Cx<State>) -> El {
    let t = &s.theme;
    let root = surface(t).key("chat-conversation").w_full().h_full().min_w(0.).min_h(0.);
    let hint = |body: &str| {
        col()
            .key("chat-loading-hint")
            .w_full()
            .grow(1.)
            .items_center()
            .pt(58.)
            .px(20.)
            .child(label(body, t.chat_font, 400., t.muted).wrap())
    };
    let Some(session) = s.active() else {
        return root.child(hint(&t.choose_thread));
    };
    if session.view != SessionView::Chat {
        return root.child(hint("This thread runs in a terminal."));
    }
    let Some(thread) = current(s) else {
        return root.child(hint(&t.loading));
    };
    let root = match crate::settings::packages::mcp::banner(s) {
        Some(approval) => root.child(approval),
        None => root,
    };
    let root = match conversation::bar(s) {
        Some(find) => root.child(find),
        None => root,
    };
    let root = root
        .child(if !thread.ready {
            hint(&t.loading)
        } else {
            timeline::render(s, thread, cx)
        })
        .child(crate::view::components::decorate(s,"composer",composer::render(s,thread)));
    let root = match conversation::toolbar(s,cx) {
        Some(bar) => root.child(bar),
        None => root,
    };
    match &s.chat.pictures.zoom {
        Some(image) => root.child(pictures::lightbox(image)),
        None => root,
    }
}

pub(crate) fn markdown(value: &str, key: &str, s: &State) -> El {
    markdown::render(value, key, s)
}

pub(crate) fn selector(s:&State, key:&str)->Value{
    let Some(thread)=current(s)else{return Value::Null;};
    match key{
        "draft"=>json!(thread.draft.text),
        "usage"=>match (thread.usage["used"].as_u64(),thread.usage["limit"].as_u64()){
            (Some(used),Some(limit)) if limit>0=>json!(format!("{}% context",used.saturating_mul(100)/limit)),
            (Some(used),_)=>json!(used),
            _=>Value::Null,
        },
        _=>Value::Null,
    }
}
