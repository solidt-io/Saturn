use std::collections::HashMap;

use async_channel::Sender;
use gpui::{Context, SharedString};
use saturn_base::protocol::{self, ApprovalDecision, ChatApproval, ChatItem, ChatStatus, SessionKind, SessionStatus, SessionView};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::chat::{Chat, Item, Queued, State};

/// Made where a message from saturnd is read, off the UI thread, and applied on it in the order it was read.
pub type Change = Box<dyn FnOnce(&mut Store, &mut Context<Store>) + Send>;

pub struct Request {
    pub method: String,
    pub params: Value,
    pub answer: Box<dyn FnOnce(Result<Value, String>) -> Change + Send>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Link {
    Connecting,
    Open,
    Closed,
}

pub struct Machine {
    /// Its name in config.toml; empty for the saturnd this app belongs to.
    pub key: SharedString,
    pub name: SharedString,
    pub link: Link,
    pub problem: Option<SharedString>,
    requests: Sender<Request>,
}

impl Machine {
    pub fn new(key: impl Into<SharedString>, name: impl Into<SharedString>, requests: Sender<Request>) -> Self {
        Self {
            key: key.into(),
            name: name.into(),
            link: Link::Connecting,
            problem: None,
            requests,
        }
    }
}

pub struct Project {
    pub machine: SharedString,
    pub info: protocol::Project,
}

pub struct Session {
    pub machine: SharedString,
    pub id: SharedString,
    pub title: SharedString,
    /// The agent waits for an answer from the user.
    pub waiting: bool,
    pub info: protocol::Session,
}

/// A project with its threads, latest first. The same repos on two machines are one project.
pub struct Group<'a> {
    pub key: SharedString,
    pub name: SharedString,
    pub sessions: Vec<&'a Session>,
}

/// Every machine's projects and sessions. Views observe it; every change notifies them.
pub struct Store {
    pub machines: Vec<Machine>,
    pub projects: Vec<Project>,
    pub sessions: Vec<Session>,
    /// The last thing that went wrong, until it is dismissed.
    pub problem: Option<SharedString>,
    chats: HashMap<SharedString, Chat>,
    active: Option<SharedString>,
    seq: u64,
}

/// Every machine has its own copy of the wiki project; only this one's is shown.
const WIKI: &str = "wiki";

/// Skips what this version cannot read, since another machine may run a newer saturnd.
pub(crate) fn rows<T: for<'de> Deserialize<'de>>(v: &Value) -> Vec<T> {
    let list = v.as_array().map(Vec::as_slice).unwrap_or_default();
    list.iter().filter_map(|x| T::deserialize(x).ok()).collect()
}

impl Store {
    pub fn new(machines: Vec<Machine>) -> Self {
        Self {
            machines,
            projects: Vec::new(),
            sessions: Vec::new(),
            problem: None,
            chats: HashMap::new(),
            active: None,
            seq: 0,
        }
    }

    pub fn active(&self) -> Option<&Session> {
        self.session(self.active.as_ref()?)
    }

    /// The open session's conversation; none when it is a terminal or was never loaded.
    pub fn chat(&self) -> Option<&Chat> {
        let s = self.active()?;
        (s.info.view == SessionView::Chat).then(|| self.chats.get(&s.id)).flatten()
    }

    pub fn session(&self, id: &str) -> Option<&Session> {
        self.sessions.iter().find(|s| s.id == id)
    }

    pub fn machine(&self, key: &str) -> Option<&Machine> {
        self.machines.iter().find(|m| m.key == key)
    }

    pub fn is_open(&self, machine: &str) -> bool {
        self.machine(machine).is_some_and(|m| m.link == Link::Open)
    }

    pub fn groups(&self) -> Vec<Group<'_>> {
        let mut out: Vec<(Option<String>, Vec<&str>, Group)> = Vec::new();
        let (own, other): (Vec<_>, Vec<_>) = self.projects.iter().partition(|p| p.machine.is_empty());
        for p in own.into_iter().chain(other) {
            let key = origin(&p.info);
            if let Some(g) = out.iter_mut().find(|g| key.is_some() && g.0 == key) {
                g.1.push(&p.info.id);
                continue;
            }
            let group = Group {
                key: p.info.id.clone().into(),
                name: p.info.name.clone().into(),
                sessions: Vec::new(),
            };
            out.push((key, vec![&p.info.id], group));
        }
        out.into_iter()
            .map(|(_, ids, mut g)| {
                g.sessions = self.threads().filter(|s| ids.contains(&s.info.project_id.as_str())).collect();
                g.sessions.sort_by_key(|s| std::cmp::Reverse(s.info.last_activity));
                g
            })
            .collect()
    }

    /// Agent sessions the user started; the ones an agent started belong to that agent's chat.
    fn threads(&self) -> impl Iterator<Item = &Session> {
        self.sessions
            .iter()
            .filter(|s| s.info.kind == SessionKind::Agent && s.info.parent_id.is_none())
    }

    pub fn open(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.session(id).is_some() {
            self.active = Some(id.to_owned().into());
            self.load_chat(id);
            cx.notify();
        }
    }

    /// Sends to the open chat, after the messages that already wait. False when it cannot, so the caller keeps the draft.
    pub fn send(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) -> bool {
        let text = text.into();
        let Some(s) = self.active() else { return false };
        if text.trim().is_empty() || s.info.view != SessionView::Chat {
            return false;
        }
        let (id, machine) = (s.id.clone(), s.machine.clone());
        if !self.is_open(&machine) {
            let name = self.machine(&machine).map(|m| m.name.clone()).unwrap_or_default();
            self.problem = Some(format!("{name} is offline. The message was not sent.").into());
            cx.notify();
            return false;
        }
        self.problem = None;
        self.seq += 1;
        let queued = Queued { id: self.seq, text };
        self.chats.entry(id.clone()).or_default().queue.push(queued);
        self.flush(&id);
        cx.notify();
        true
    }

    /// Puts a waiting message first and stops the agent, if it works, so the message is sent at once.
    pub fn send_now(&mut self, queued: u64, cx: &mut Context<Self>) {
        let Some(id) = self.active.clone() else { return };
        let Some(chat) = self.chats.get_mut(&id).filter(|c| !c.sending) else {
            return;
        };
        let Some(i) = chat.queue.iter().position(|q| q.id == queued) else {
            return;
        };
        chat.queue[..=i].rotate_right(1);
        chat.held = false;
        if chat.busy {
            self.interrupt(cx);
        } else {
            self.flush(&id);
        }
        cx.notify();
    }

    pub fn unqueue(&mut self, queued: u64, cx: &mut Context<Self>) {
        let Some(chat) = self.active.as_ref().and_then(|id| self.chats.get_mut(id)) else {
            return;
        };
        let on_its_way = chat.sending.then(|| chat.queue.first().map(|q| q.id)).flatten();
        if on_its_way != Some(queued) {
            chat.queue.retain(|q| q.id != queued);
            chat.held &= !chat.queue.is_empty();
            cx.notify();
        }
    }

    pub fn interrupt(&mut self, cx: &mut Context<Self>) {
        self.tell("chat.interrupt", json!({}), cx);
    }

    pub fn approve(&mut self, approval: &str, decision: ApprovalDecision, cx: &mut Context<Self>) {
        self.tell("chat.approve", json!({ "approval": approval, "decision": decision }), cx);
    }

    pub fn dismiss(&mut self, cx: &mut Context<Self>) {
        self.problem = None;
        cx.notify();
    }

    /// Calls any saturnd method on a machine. `done` runs in order with the events around the answer.
    pub fn call(
        &mut self,
        machine: &str,
        method: &str,
        params: Value,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, Result<Value, String>, &mut Context<Self>) + Send + 'static,
    ) {
        if self.is_open(machine) {
            self.request(machine, method, params, move |r| Box::new(move |s, cx| done(s, r, cx)));
        } else {
            done(self, Err("the machine is offline".into()), cx);
        }
    }

    fn request(&self, machine: &str, method: &str, params: Value, answer: impl FnOnce(Result<Value, String>) -> Change + Send + 'static) {
        if let Some(m) = self.machine(machine) {
            let _ = m.requests.try_send(Request {
                method: method.to_owned(),
                params,
                answer: Box::new(answer),
            });
        }
    }

    /// Something for the open session, where only a failure is worth telling.
    fn tell(&mut self, method: &str, mut params: Value, cx: &mut Context<Self>) {
        let Some(s) = self.active() else { return };
        let machine = s.machine.clone();
        params["id"] = s.id.as_str().into();
        self.call(&machine, method, params, cx, |s, r, cx| {
            if let Err(e) = r {
                s.fail(e, cx);
            }
        });
    }

    fn fail(&mut self, e: String, cx: &mut Context<Self>) {
        self.problem = Some(e.into());
        cx.notify();
    }

    fn flush(&mut self, id: &str) {
        let Some(machine) = self.session(id).map(|s| s.machine.clone()).filter(|m| self.is_open(m)) else {
            return;
        };
        let Some(chat) = self.chats.get_mut(id) else { return };
        if !chat.fresh || !chat.ready || chat.busy || chat.sending || chat.held {
            return;
        }
        let Some(next) = chat.queue.first() else { return };
        chat.sending = true;
        let params = json!({ "id": id, "text": next.text.as_str() });
        let id = id.to_owned();
        self.request(&machine, "chat.send", params, move |r| {
            Box::new(move |s, cx| {
                let Some(chat) = s.chats.get_mut(id.as_str()) else { return };
                chat.sending = false;
                match r {
                    Ok(_) => {
                        chat.queue.remove(0);
                        s.flush(&id);
                    }
                    Err(e) => {
                        chat.held = true;
                        s.fail(format!("The message was not confirmed: {e}"), cx);
                    }
                }
                cx.notify();
            })
        });
    }

    fn load_chat(&mut self, id: &str) {
        let Some(s) = self
            .session(id)
            .filter(|s| s.info.view == SessionView::Chat && self.is_open(&s.machine))
        else {
            return;
        };
        let machine = s.machine.clone();
        let chat = self.chats.entry(s.id.clone()).or_default();
        if chat.fresh || chat.loading {
            return;
        }
        chat.loading = true;
        let id = id.to_owned();
        self.request(&machine, "chat.get", json!({ "id": id }), move |r| {
            let state = r.map(|v| State::parse(&v));
            Box::new(move |s, cx| {
                let Some(chat) = s.chats.get_mut(id.as_str()) else { return };
                chat.loading = false;
                match state {
                    Ok(state) => {
                        chat.reset(state);
                        s.flush(&id);
                    }
                    Err(e) => s.fail(e, cx),
                }
                cx.notify();
            })
        });
    }

    /// The connection to a machine opened or closed. Opening it loads everything anew, since events were missed.
    pub fn link(&mut self, machine: &str, link: Link, problem: Option<String>, cx: &mut Context<Self>) {
        let Some(m) = self.machines.iter_mut().find(|m| m.key == machine) else {
            return;
        };
        if link == Link::Connecting && m.problem.is_some() {
            return;
        }
        m.link = link;
        if link == Link::Open {
            m.problem = None;
        } else if problem.is_some() {
            m.problem = problem.map(Into::into);
        }
        for s in self.sessions.iter().filter(|s| s.machine == machine) {
            if let Some(chat) = self.chats.get_mut(&s.id) {
                chat.fresh = false;
            }
        }
        if link == Link::Open {
            self.load(machine);
        }
        cx.notify();
    }

    fn load(&self, machine: &str) {
        let key: SharedString = machine.to_owned().into();
        let get = |method: &str, apply: fn(&mut Store, SharedString, &Value, &mut Context<Store>)| {
            let key = key.clone();
            self.request(machine, method, json!({}), move |r| {
                Box::new(move |s, cx| match r {
                    Ok(v) => {
                        apply(s, key, &v, cx);
                        cx.notify();
                    }
                    Err(e) => s.fail(e, cx),
                })
            });
        };
        get("hello", |s, key, v, _| {
            if let (true, Some(name)) = (key.is_empty(), v["machine"].as_str())
                && let Some(m) = s.machines.iter_mut().find(|m| m.key == key)
            {
                m.name = name.to_owned().into();
            }
        });
        get("projects.list", |s, key, v, _| {
            s.projects.retain(|p| p.machine != key);
            for p in rows(v) {
                s.put_project(&key, p);
            }
        });
        get("sessions.list", |s, key, v, cx| {
            let list: Vec<protocol::Session> = rows(v);
            s.sessions.retain(|x| x.machine != key || list.iter().any(|y| x.id == y.id));
            for x in list {
                s.put_session(&key, x);
            }
            s.tidy(cx);
            let waiting = |(id, c): (&SharedString, &Chat)| (!c.queue.is_empty()).then(|| id.clone());
            for id in s.chats.iter().filter_map(waiting).collect::<Vec<_>>() {
                s.load_chat(&id);
            }
        });
        get("chat.statuses", |s, key, v, _| {
            let list: Vec<ChatStatus> = rows(v);
            for x in s.sessions.iter_mut().filter(|x| x.machine == key) {
                x.waiting = list.iter().any(|y| x.id == y.session_id && !y.approvals.is_empty());
            }
        });
    }

    fn put_project(&mut self, machine: &SharedString, info: protocol::Project) {
        if !machine.is_empty() && info.id == WIKI {
            return;
        }
        match self.projects.iter_mut().find(|p| p.info.id == info.id && p.machine == *machine) {
            Some(p) => p.info = info,
            None => self.projects.push(Project {
                machine: machine.clone(),
                info,
            }),
        }
    }

    fn put_session(&mut self, machine: &SharedString, info: protocol::Session) {
        let old = self.sessions.iter().position(|s| s.id == info.id);
        let session = Session {
            machine: machine.clone(),
            id: info.id.clone().into(),
            title: info.title.clone().into(),
            waiting: old.is_some_and(|i| self.sessions[i].waiting),
            info,
        };
        match old {
            Some(i) => self.sessions[i] = session,
            None => self.sessions.push(session),
        }
    }

    /// Forgets the chats of removed sessions, and opens the latest chat when nothing is open.
    fn tidy(&mut self, cx: &mut Context<Self>) {
        let sessions = &self.sessions;
        self.chats.retain(|id, _| sessions.iter().any(|s| s.id == *id));
        if self.active().is_none() {
            let live = self
                .threads()
                .filter(|s| s.info.view == SessionView::Chat && s.info.status != SessionStatus::Exited);
            self.active = live.max_by_key(|s| s.info.last_activity).map(|s| s.id.clone());
        }
        if let Some(id) = self.active.clone() {
            self.load_chat(&id);
        }
        cx.notify();
    }

    /// The change an event makes; none when the store does not follow it.
    pub fn event(machine: &SharedString, name: &str, data: &Value) -> Option<Change> {
        let machine = machine.clone();
        let text = |k: &str| data[k].as_str().map(str::to_owned);
        Some(match name {
            "session.changed" => {
                let info: protocol::Session = read(data)?;
                Box::new(move |s, cx| {
                    if info.archived {
                        s.sessions.retain(|x| x.id != info.id);
                    } else {
                        s.put_session(&machine, info);
                    }
                    s.tidy(cx);
                })
            }
            "session.removed" => {
                let id = text("id")?;
                Box::new(move |s, cx| {
                    s.sessions.retain(|x| x.id != id);
                    s.tidy(cx);
                })
            }
            "project.changed" => {
                let info: protocol::Project = read(data)?;
                Box::new(move |s, cx| {
                    s.put_project(&machine, info);
                    cx.notify();
                })
            }
            "project.removed" => {
                let id = text("id")?;
                Box::new(move |s, cx| {
                    s.projects.retain(|p| p.info.id != id || p.machine != machine);
                    cx.notify();
                })
            }
            "chat.reset" => {
                let (id, state) = (text("sessionId")?, State::parse(data));
                Box::new(move |s, cx| s.on_chat(&id, cx, |c| c.reset(state)))
            }
            "chat.item" => {
                let (id, item) = (text("sessionId")?, Item::from(read::<ChatItem>(&data["item"])?));
                Box::new(move |s, cx| s.on_chat(&id, cx, |c| c.put(item)))
            }
            "chat.delta" => {
                let (id, item, more) = (text("sessionId")?, text("itemId")?, text("text")?);
                Box::new(move |s, cx| s.on_chat(&id, cx, |c| c.grow(&item, &more)))
            }
            "chat.status" => {
                let (id, busy) = (text("sessionId")?, data["busy"] == true);
                let approvals: Vec<ChatApproval> = rows(&data["approvals"]);
                Box::new(move |s, cx| {
                    if let Some(x) = s.sessions.iter_mut().find(|x| x.id == id) {
                        x.waiting = !approvals.is_empty();
                    }
                    s.on_chat(&id, cx, |c| {
                        c.busy = busy;
                        c.approvals = approvals;
                    });
                    cx.notify();
                })
            }
            _ => return None,
        })
    }

    /// Only a loaded chat follows events; the others get everything when they are loaded.
    fn on_chat(&mut self, id: &str, cx: &mut Context<Self>, change: impl FnOnce(&mut Chat)) {
        if let Some(chat) = self.chats.get_mut(id).filter(|c| c.fresh) {
            change(chat);
            self.flush(id);
            cx.notify();
        }
    }
}

/// The events [`Store::event`] follows.
pub const EVENTS: [&str; 8] = [
    "session.changed",
    "session.removed",
    "project.changed",
    "project.removed",
    "chat.reset",
    "chat.item",
    "chat.delta",
    "chat.status",
];

fn read<T: for<'de> Deserialize<'de>>(v: &Value) -> Option<T> {
    T::deserialize(v).ok()
}

/// Names a project by where its repos come from, so it is the same on every machine.
fn origin(p: &protocol::Project) -> Option<String> {
    let mut keys = p
        .repos
        .iter()
        .map(|r| r.remote.as_deref().map(repo_key))
        .collect::<Option<Vec<_>>>()?;
    keys.sort();
    (!keys.is_empty()).then(|| keys.join("\n"))
}

/// git@github.com:a/b.git, https://github.com/a/b and ssh://git@github.com:22/a/b all name github.com/a/b.
fn repo_key(url: &str) -> String {
    let url = url.trim().to_lowercase();
    let rest = url.split_once("://").map_or(url.as_str(), |(_, r)| r);
    let rest = match rest.split_once('@') {
        Some((user, r)) if !user.contains('/') => r,
        _ => rest,
    };
    let (host, path) = rest.split_once(['/', ':']).unwrap_or((rest, ""));
    let path = match path.split_once('/') {
        Some((port, p)) if rest[host.len()..].starts_with(':') && !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => p,
        _ => path,
    };
    let path = path.trim_end_matches('/');
    format!("{host}/{}", path.strip_suffix(".git").unwrap_or(path))
}

#[cfg(test)]
mod tests;
