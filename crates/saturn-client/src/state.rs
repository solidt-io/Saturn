//! Synchronous receiver-side reconciliation. The WebSocket reader applies
//! snapshots and events in wire order before waking UI listeners.
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::atomic::{AtomicU64, Ordering},
};

use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::{ClientState, protocol::*};

pub(crate) const EVENTS: &[&str] = &[
    "hub.environments",
    "hub.connection",
    "hub.event",
    "hub.pty.data",
    "hub.pty.exit",
    "session.changed",
    "session.removed",
    "project.changed",
    "project.removed",
    "board.changed",
    "chat.reset",
    "chat.item",
    "chat.delta",
    "chat.status",
    "chat.suggestion",
    "app.changed",
    "pty.data",
    "pty.exit",
];

static SERIAL: AtomicU64 = AtomicU64::new(1);

pub(crate) fn sequence() -> u64 {
    SERIAL.fetch_add(1, Ordering::Relaxed)
}

pub(crate) fn decode<T: DeserializeOwned>(data: Value, kind: &'static str) -> ClientResult<T> {
    serde_json::from_value(data).map_err(|_| ClientError::Invalid(kind))
}

fn field<'a>(data: &'a Value, key: &'static str) -> ClientResult<&'a str> {
    data[key].as_str().ok_or(ClientError::Invalid(key))
}

#[derive(Clone, Debug)]
pub(crate) struct Stamp {
    pub machine: Machine,
    pub socket: u64,
    pub epoch: u64,
}

pub(crate) enum Followup {
    Sync(Stamp),
    Chat(Stamp, String),
}

#[derive(Default)]
struct Touched {
    projects: BTreeSet<String>,
    sessions: BTreeSet<String>,
    statuses: BTreeSet<String>,
    app: bool,
}

struct ApprovalState {
    value: Approval,
    occurrence: u64,
    submitted: bool,
}

#[derive(Default)]
pub(crate) struct ChatRead {
    pub ticket: u64,
    pub dirty: bool,
}

pub(crate) struct Route {
    pub view: MachineState,
    pub epoch: u64,
    pub failure: Option<ClientError>,
    touched: Touched,
    approvals: BTreeMap<(String, String), ApprovalState>,
    pub watching: BTreeSet<String>,
    pub reading: BTreeMap<String, ChatRead>,
    pub scheduled: BTreeSet<String>,
    pub agents_ticket: u64,
    pub attaching: BTreeMap<String, (u64, Terminal)>,
}

pub(crate) struct Memory {
    pub socket: u64,
    pub direct: Machine,
    pub routes: BTreeMap<Machine, Route>,
    pub drafts: BTreeMap<Target, (u64, String)>,
    pub sending: BTreeSet<Target>,
    pub environment_revision: u64,
}

impl Memory {
    pub fn new(direct: Machine) -> Self {
        Self {
            socket: 0,
            routes: [(direct.clone(), Route::new(direct.clone()))].into(),
            direct,
            drafts: BTreeMap::new(),
            sending: BTreeSet::new(),
            environment_revision: 0,
        }
    }

    pub fn stamp(&self, machine: &Machine) -> ClientResult<Stamp> {
        let route = self.routes.get(machine).ok_or(ClientError::Offline)?;
        if route.view.connection != Connection::Ready {
            return Err(ClientError::Offline);
        }
        Ok(Stamp {
            machine: machine.clone(),
            socket: self.socket,
            epoch: route.epoch,
        })
    }

    pub fn route(&mut self, stamp: &Stamp) -> ClientResult<&mut Route> {
        self.routes
            .get_mut(&stamp.machine)
            .filter(|route| self.socket == stamp.socket && route.epoch == stamp.epoch)
            .ok_or(ClientError::Stale)
    }

    fn begin(&mut self, machine: Machine) -> Stamp {
        let route = self
            .routes
            .entry(machine.clone())
            .or_insert_with(|| Route::new(machine.clone()));
        route.reset(Connection::Syncing);
        Stamp {
            machine,
            socket: self.socket,
            epoch: route.epoch,
        }
    }

    pub fn connection(&mut self, socket: u64, connection: ClientState) -> Vec<Followup> {
        if self.socket > socket {
            return Vec::new();
        }
        self.socket = socket;
        if connection == ClientState::Open {
            return vec![Followup::Sync(self.begin(self.direct.clone()))];
        }
        for route in self.routes.values_mut() {
            route.reset(
                if connection == ClientState::Connecting && route.view.machine == self.direct {
                    Connection::Connecting
                } else {
                    Connection::Offline
                },
            );
        }
        Vec::new()
    }

    pub fn discover(
        &mut self,
        environments: Vec<HubEnvironment>,
        full: bool,
    ) -> ClientResult<Vec<Followup>> {
        let mut confirmed = BTreeSet::new();
        for row in &environments {
            if row.name.trim().is_empty()
                || row.name.len() > 256
                || !confirmed.insert(row.name.as_str())
            {
                return Err(ClientError::Invalid("Hub environment"));
            }
        }
        if full {
            self.routes.retain(|machine, _| {
                machine
                    .environment
                    .as_ref()
                    .is_none_or(|name| confirmed.contains(name.as_str()))
            });
        }
        self.environment_revision += 1;
        let mut pending = Vec::new();
        for env in environments {
            let machine = Machine {
                pairing: self.direct.pairing.clone(),
                environment: Some(env.name),
            };
            let route = self
                .routes
                .entry(machine.clone())
                .or_insert_with(|| Route::new(machine.clone()));
            if env.online {
                if matches!(
                    route.view.connection,
                    Connection::Offline | Connection::Failed
                ) {
                    pending.push(Followup::Sync(self.begin(machine)));
                }
            } else {
                route.reset(Connection::Offline);
            }
        }
        Ok(pending)
    }

    pub fn event(&mut self, socket: u64, event: &str, data: &Value) -> ClientResult<Vec<Followup>> {
        if self.socket != socket
            || !matches!(
                self.routes[&self.direct].view.connection,
                Connection::Syncing | Connection::Ready
            )
        {
            return Ok(vec![]);
        }
        let (machine, event, data) = match event {
            "hub.environments" => {
                return self.discover(decode(data.clone(), "Hub environments")?, true);
            }
            "hub.connection" => {
                return self.discover(vec![decode(data.clone(), "Hub environment")?], false);
            }
            "hub.event" | "hub.pty.data" | "hub.pty.exit" => {
                let name = field(data, "name")?.to_owned();
                let machine = Machine {
                    pairing: self.direct.pairing.clone(),
                    environment: Some(name),
                };
                match event {
                    "hub.pty.data" => (machine, "pty.data", data),
                    "hub.pty.exit" => (machine, "pty.exit", data),
                    _ => {
                        let kind = field(data, "event")?;
                        // Terminal bytes belong to the separate, scoped hub.pty
                        // subscription. A relayed event cannot publish routes.
                        if kind.starts_with("hub.") || kind.starts_with("pty.") {
                            return Ok(vec![]);
                        }
                        (machine, kind, &data["data"])
                    }
                }
            }
            _ => (self.direct.clone(), event, data),
        };
        let Some(route) = self.routes.get_mut(&machine) else {
            return Ok(vec![]);
        };
        if !matches!(
            route.view.connection,
            Connection::Syncing | Connection::Ready
        ) {
            return Ok(vec![]);
        }
        let reload = route.event(event, data)?;
        Ok(
            if let Some(id) = reload
                && route.view.connection == Connection::Ready
            {
                vec![Followup::Chat(
                    Stamp {
                        machine,
                        socket,
                        epoch: route.epoch,
                    },
                    id,
                )]
            } else {
                Vec::new()
            },
        )
    }
}

impl Terminal {
    pub(crate) fn append(&mut self, text: &str) {
        const LIMIT: usize = 2 * 1024 * 1024;
        self.scrollback.push_str(text);
        if self.scrollback.len() > LIMIT {
            let mut split = self.scrollback.len() - LIMIT;
            while !self.scrollback.is_char_boundary(split) {
                split += 1;
            }
            self.scrollback.drain(..split);
            self.truncated = true;
        }
    }
}

impl Route {
    fn new(machine: Machine) -> Self {
        Self {
            epoch: sequence(),
            failure: None,
            touched: Default::default(),
            approvals: Default::default(),
            watching: Default::default(),
            reading: Default::default(),
            scheduled: Default::default(),
            agents_ticket: 0,
            attaching: Default::default(),
            view: MachineState {
                machine,
                connection: Connection::Offline,
                error: None,
                hello: None,
                projects: Default::default(),
                project_revision: 0,
                board_revision: 0,
                sessions: Default::default(),
                app: json!({}),
                agents: Vec::new(),
                live: Default::default(),
                chats: Default::default(),
                terminals: Default::default(),
            },
        }
    }

    fn reset(&mut self, state: Connection) {
        self.epoch = sequence();
        self.view.project_revision = self.epoch;
        self.view.board_revision = self.epoch;
        self.view.connection = state;
        self.view.error = None;
        self.failure = None;
        self.view.live.clear();
        self.view.chats.clear();
        self.view.hello = None;
        self.view.app = json!({});
        self.view.agents.clear();
        self.approvals.clear();
        self.touched = Default::default();
        self.reading.clear();
        self.scheduled.clear();
        self.attaching.clear();
        for terminal in self.view.terminals.values_mut() {
            terminal.attached = false;
        }
    }

    pub fn require(&self, capability: &'static str) -> ClientResult<()> {
        if self.view.connection != Connection::Ready {
            return Err(ClientError::Offline);
        }
        if !self
            .view
            .hello
            .as_ref()
            .is_some_and(|h| h.supports(capability, 1))
        {
            return Err(ClientError::Unsupported(capability));
        }
        Ok(())
    }

    pub fn session(&self, id: &str) -> ClientResult<&Session> {
        self.view.sessions.get(id).ok_or(ClientError::Stale)
    }

    pub fn projects(&mut self, projects: Vec<Project>) {
        self.view.project_revision = sequence();
        self.view
            .projects
            .retain(|id, _| self.touched.projects.contains(id));
        for project in projects {
            if !self.touched.projects.contains(&project.id) {
                self.view.projects.insert(project.id.clone(), project);
            }
        }
    }

    pub fn sessions(&mut self, sessions: Vec<Session>) {
        self.view
            .sessions
            .retain(|id, _| self.touched.sessions.contains(id));
        for session in sessions {
            if !session.archived && !self.touched.sessions.contains(&session.id) {
                self.view.sessions.insert(session.id.clone(), session);
            }
        }
        self.watching
            .retain(|id| self.view.sessions.contains_key(id));
        self.view.terminals.retain(|id, terminal| {
            let Some(session) = self.view.sessions.get(id) else {
                return false;
            };
            if terminal.exited && session.status != "exited" {
                terminal.exited = false;
                terminal.exit_code = None;
            }
            session.view == "terminal"
        });
    }

    pub fn app(&mut self, app: Value) {
        if !self.touched.app {
            self.view.app = app;
        }
    }

    pub fn statuses(&mut self, statuses: Vec<ChatStatus>) {
        for status in statuses {
            if !self.touched.statuses.contains(&status.session_id) {
                self.status(status);
            }
        }
    }

    pub fn ready(&mut self) {
        self.view.connection = Connection::Ready;
        self.view
            .live
            .retain(|id, _| self.view.sessions.contains_key(id));
        self.approvals
            .retain(|(id, _), _| self.view.sessions.contains_key(id));
        // app.get runs after the main snapshot. Keep any intervening
        // app.changed event authoritative until the next socket epoch.
        self.touched = Touched {
            app: self.touched.app,
            ..Default::default()
        };
    }

    pub fn pending(&self, target: &Target) -> Vec<PendingApproval> {
        if self.view.connection != Connection::Ready
            || !self.view.sessions.contains_key(&target.session)
        {
            return vec![];
        }
        self.approvals
            .iter()
            .filter(|((session, _), state)| session == &target.session && !state.submitted)
            .map(|(_, state)| PendingApproval {
                target: target.clone(),
                approval: state.value.clone(),
                epoch: self.epoch,
                occurrence: state.occurrence,
            })
            .collect()
    }

    pub fn submit(&mut self, pending: &PendingApproval, value: bool) -> ClientResult<()> {
        self.require("approvals")?;
        self.session(&pending.target.session)?;
        let state = self
            .approvals
            .get_mut(&(pending.target.session.clone(), pending.approval.id.clone()))
            .filter(|s| {
                self.epoch == pending.epoch
                    && s.occurrence == pending.occurrence
                    && s.value == pending.approval
            })
            .ok_or(ClientError::Stale)?;
        if state.submitted && value {
            return Err(ClientError::Busy);
        }
        state.submitted = value;
        Ok(())
    }

    fn clear_live(&mut self, id: &str) {
        self.view.live.remove(id);
        self.view.chats.remove(id);
        self.approvals.retain(|(session, _), _| session != id);
        self.reading.remove(id);
        self.scheduled.remove(id);
        if self.view.connection == Connection::Syncing {
            self.touched.statuses.insert(id.to_owned());
        }
    }

    fn remove(&mut self, id: &str) {
        self.view.sessions.remove(id);
        self.clear_live(id);
        self.watching.remove(id);
        self.attaching.remove(id);
        self.view.terminals.remove(id);
    }

    fn status(&mut self, status: ChatStatus) {
        let id = &status.session_id;
        self.approvals
            .retain(|(session, _), state| session != id || status.approvals.contains(&state.value));
        for approval in &status.approvals {
            self.approvals
                .entry((id.clone(), approval.id.clone()))
                .or_insert_with(|| ApprovalState {
                    value: approval.clone(),
                    occurrence: sequence(),
                    submitted: false,
                });
        }
        if let Some(chat) = self.view.chats.get_mut(id) {
            chat.approvals = status.approvals.clone();
            chat.busy = status.busy;
            chat.background = status.background;
            if chat.busy {
                chat.suggestion = None;
            }
        }
        self.view.live.insert(id.clone(), status);
    }

    pub fn chat(&mut self, chat: Chat) {
        let id = chat.session_id.clone();
        let status = chat.status();
        if self.watching.contains(&id) {
            self.view.chats.insert(id, chat);
        }
        self.status(status);
    }

    fn event(&mut self, kind: &str, data: &Value) -> ClientResult<Option<String>> {
        let syncing = self.view.connection == Connection::Syncing;
        if kind.starts_with("chat.") {
            let session = field(data, "sessionId")?;
            if !syncing
                && self
                    .view
                    .sessions
                    .get(session)
                    .is_none_or(|s| s.view != "chat")
            {
                return Ok(None);
            }
            if let Some(read) = self.reading.get_mut(session) {
                read.dirty = true;
            }
            if syncing && matches!(kind, "chat.status" | "chat.reset") {
                self.touched.statuses.insert(session.to_owned());
            }
        }
        match kind {
            "session.changed" => {
                let session: Session = decode(data.clone(), "session")?;
                let id = session.id.clone();
                if syncing {
                    self.touched.sessions.insert(id.clone());
                }
                if session.archived {
                    self.remove(&id);
                    return Ok(None);
                }
                let changed = self.view.sessions.get(&id).is_some_and(|old| {
                    old.agent != session.agent
                        || old.view != session.view
                        || old.driver != session.driver
                        || old.reference.is_some() && old.reference != session.reference
                });
                if changed {
                    self.clear_live(&id);
                    self.attaching.remove(&id);
                    self.view.terminals.remove(&id);
                }
                if session.status == "exited"
                    && let Some(terminal) = self.view.terminals.get_mut(&id)
                {
                    terminal.exited = true;
                    terminal.attached = false;
                }
                let refresh = changed && session.view == "chat" && self.watching.contains(&id);
                self.view.sessions.insert(id.clone(), session);
                if refresh {
                    return Ok(Some(id));
                }
            }
            "session.removed" => {
                let id = field(data, "id")?;
                if syncing {
                    self.touched.sessions.insert(id.to_owned());
                }
                self.remove(id);
            }
            "project.changed" => {
                let project: Project = decode(data.clone(), "project")?;
                if syncing {
                    self.touched.projects.insert(project.id.clone());
                }
                self.view.projects.insert(project.id.clone(), project);
                self.view.project_revision = sequence();
            }
            "project.removed" => {
                let id = field(data, "id")?;
                if syncing {
                    self.touched.projects.insert(id.to_owned());
                }
                self.view.projects.remove(id);
                self.view.project_revision = sequence();
            }
            "board.changed" => self.view.board_revision = sequence(),
            "app.changed" => {
                self.touched.app = true;
                self.view.app = data.clone();
            }
            "chat.reset" => self.chat(decode(data.clone(), "chat reset")?),
            "chat.status" => self.status(decode(data.clone(), "chat status")?),
            "chat.suggestion" => {
                if let Some(chat) = self.view.chats.get_mut(field(data, "sessionId")?) {
                    chat.suggestions = data["enabled"].as_bool().unwrap_or_default();
                    chat.suggestion = data["text"].as_str().map(String::from);
                }
            }
            "chat.item" => {
                if let Some(chat) = self.view.chats.get_mut(field(data, "sessionId")?) {
                    let item: ChatItem = decode(data["item"].clone(), "chat item")?;
                    if let Some(existing) = chat.items.iter_mut().rev().find(|i| i.id == item.id) {
                        *existing = item;
                    } else {
                        chat.items.push(item);
                    }
                }
            }
            "chat.delta" => {
                let id = field(data, "sessionId")?;
                if let Some(chat) = self.view.chats.get_mut(id) {
                    let item_id = field(data, "itemId")?;
                    let Some(item) = chat.items.iter_mut().rev().find(|i| i.id == item_id) else {
                        return Ok((!self.reading.contains_key(id)).then(|| id.to_owned()));
                    };
                    let text = field(data, "text")?;
                    match item.kind.as_str() {
                        "tool" => item.output.get_or_insert_default().push_str(text),
                        "assistant" | "reasoning" | "user" | "notice" => {
                            item.text.get_or_insert_default().push_str(text)
                        }
                        _ => (),
                    }
                }
            }
            "pty.data" => {
                let id = field(data, "id")?;
                let text = field(data, "data")?;
                if let Some((_, buffer)) = self.attaching.get_mut(id) {
                    buffer.append(text);
                } else if let Some(t) = self.view.terminals.get_mut(id)
                    && t.attached
                {
                    t.append(text);
                }
            }
            "pty.exit" => {
                if let Some(t) = self.view.terminals.get_mut(field(data, "id")?) {
                    t.exited = true;
                    t.attached = false;
                    t.exit_code = decode(data["code"].clone(), "terminal exit code")?;
                }
            }
            _ => (),
        }
        Ok(None)
    }
}
