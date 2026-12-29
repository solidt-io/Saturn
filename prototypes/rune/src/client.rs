//! Bridge Saturn's existing ordered WebSocket client to the Rune UI thread.
//! The background tasks never touch UI state or call script handlers.
mod scope;
use scope::Scope;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    env,
    sync::mpsc,
    thread,
};

use anyhow::Result;
use rune_ui::Waker;
use saturn_base::{
    config::{load_config, resolve_machines},
    paths,
    protocol::MachineInfo,
    token::read_token,
};
use saturn_client::{ClientState, SaturnClient};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::sync::{mpsc as async_mpsc, oneshot};

use crate::Machine;

pub type Reply = Result<Value, String>;

pub struct Request {
    pub id: u64,
    pub method: String,
    pub params: Value,
}

pub enum Response {
    Link(String, bool, Option<String>),
    Answer(u64, Reply),
    Event(String, &'static str, Value),
}

#[derive(Clone)]
struct Sender(mpsc::Sender<(usize, Response)>, Waker, Scope);

impl Sender {
    fn send(&self, msg: Response) {
        if self.0.send((self.2.0, msg)).is_ok() {
            (self.1)();
        }
    }
}

struct Connection {
    scope: Scope,
    identity: [u8; 32],
    requests: async_mpsc::UnboundedSender<Request>,
    waiting: HashSet<u64>,
    // Dropping the owner cancels an outstanding handshake too.
    _stop: oneshot::Sender<()>,
}
struct Start {
    machine: MachineInfo,
    requests: async_mpsc::UnboundedReceiver<Request>,
    stop: oneshot::Receiver<()>,
    scope: Scope,
}

pub struct Client {
    links: HashMap<String, Connection>,
    inbox: mpsc::Receiver<(usize, Response)>,
    start: async_mpsc::UnboundedSender<Start>,
    cancelled: VecDeque<Response>,
    next: usize,
    pub(crate) revision: u64,
    primary: String,
}

fn identity(info: &MachineInfo) -> [u8; 32] {
    // Do not retain a second copy of daemon credentials in view state.
    Sha256::digest(serde_json::to_vec(&(&info.url, &info.token)).unwrap()).into()
}

impl Client {
    // Bind private draft keys to the actual connection. Identities include
    // credentials and never leave this module, including in serialized form.
    pub(crate) fn draft_key(&self, machine: &str, data: &[u8]) -> Option<String> {
        let identity = &self.links.get(machine)?.identity;
        Some(format!(
            "{:x}",
            Sha256::new()
                .chain_update(b"saturn-draft-v1")
                .chain_update(identity)
                .chain_update(data)
                .finalize()
        ))
    }

    pub fn start(wake: Waker) -> Result<(Self, Vec<Machine>)> {
        let p = paths::paths();
        let cfg = load_config(&p.config)?;
        let (url, token) = match env::var("SATURN_URL") {
            Ok(url) => (url, env::var("SATURN_TOKEN").ok()),
            Err(_) => (format!("ws://127.0.0.1:{}", cfg.port), read_token(&p)),
        };
        let (tx, inbox) = mpsc::channel();
        let (start, mut open) = async_mpsc::unbounded_channel::<Start>();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        thread::Builder::new()
            .name("saturn-network".into())
            .spawn(move || {
                runtime.block_on(async move {
                    while let Some(link) = open.recv().await {
                        let output = Sender(tx.clone(), wake.clone(), link.scope);
                        tokio::spawn(serve(link, output));
                    }
                });
            })?;
        let mut client = Self {
            links: HashMap::new(),
            inbox,
            start,
            cancelled: VecDeque::new(),
            next: 0,
            revision: 0,
            primary: url.clone(),
        };
        let local = client.attach(MachineInfo {
            name: String::new(),
            url,
            token,
            icon: None,
            error: None,
        });
        // A primary daemon that is temporarily offline must not prevent
        // already configured peers from reconnecting independently.
        let mut machines = vec![local];
        client.remotes(&mut machines, resolve_machines(&cfg.machines));
        Ok((client, machines))
    }

    fn attach(&mut self, machine: MachineInfo) -> Machine {
        let scope = Scope(self.next);
        self.next += 1;
        let key = machine.name.clone();
        let (send, requests) = async_mpsc::unbounded_channel();
        let (cancel, stop) = oneshot::channel();
        self.links.insert(
            key.clone(),
            Connection {
                scope,
                identity: identity(&machine),
                requests: send,
                waiting: HashSet::new(),
                _stop: cancel,
            },
        );
        let _ = self.start.send(Start {
            machine,
            requests,
            stop,
            scope,
        });
        Machine {
            name: if key.is_empty() {
                "saturnd".into()
            } else {
                key.clone()
            },
            key,
            online: false,
        }
    }

    // IDs are never recycled. A delayed response from an old socket cannot
    // populate a new connection, even if its machine name has been reused.
    pub fn remotes(
        &mut self,
        machines: &mut Vec<Machine>,
        mut rows: Vec<MachineInfo>,
    ) -> Vec<String> {
        self.revision = self.revision.wrapping_add(1);
        let mut names = HashSet::new();
        rows.retain(|m| {
            !m.name.is_empty() && m.url != self.primary && names.insert(m.name.clone())
        });
        let mut removed = vec![];
        machines.retain(|m| {
            if m.key.is_empty()
                || rows.iter().any(|row| {
                    row.name == m.key
                        && self
                            .links
                            .get(&m.key)
                            .is_some_and(|link| link.identity == identity(row))
                })
            {
                return true;
            }
            if let Some(old) = self.links.remove(&m.key) {
                self.cancelled.extend(
                    old.waiting
                        .into_iter()
                        .map(|id| Response::Answer(id, Err("Machine connection changed.".into()))),
                );
            }
            removed.push(m.key.clone());
            false
        });
        for row in rows {
            if !self.links.contains_key(&row.name) {
                machines.push(self.attach(row));
            }
        }
        removed
    }

    pub fn next_response(&mut self) -> Option<Response> {
        if let Some(response) = self.cancelled.pop_front() {
            return Some(response);
        }
        while let Ok((scope, response)) = self.inbox.try_recv() {
            let Some(link) = self.links.values_mut().find(|l| l.scope.0 == scope) else {
                continue;
            };
            if let Response::Answer(id, _) = &response {
                link.waiting.remove(id);
            }
            return Some(response);
        }
        None
    }

    pub fn send(&mut self, machine: &str, request: Request) -> bool {
        let Some(link) = self.links.get_mut(machine) else {
            return false;
        };
        let id = request.id;
        link.requests.send(request).is_ok() && link.waiting.insert(id)
    }
}

async fn serve(link: Start, output: Sender) {
    let Start {
        machine: m,
        mut requests,
        mut stop,
        scope,
    } = link;
    let key = m.name.clone();
    let client = match m.token.as_deref() {
        Some(token) => SaturnClient::new(&m.url, Some(token), true).map_err(|e| e.to_string()),
        None => Err(m
            .error
            .unwrap_or_else(|| "No daemon token. Start saturnd and reconnect.".into())),
    };
    let client = match client {
        Ok(client) => client,
        Err(error) => {
            requests.close();
            output.send(Response::Link(key, false, Some(error)));
            while let Some(request) = requests.recv().await {
                output.send(Response::Answer(
                    request.id,
                    Err("Machine unavailable.".into()),
                ));
            }
            return;
        }
    };
    let (events, k) = (output.clone(), key.clone());
    let _ = client.on_state(move |state| {
        let online = state == ClientState::Open;
        let problem = (state == ClientState::Closed).then(|| "Connection lost. Retrying…".into());
        events.send(Response::Link(k.clone(), online, problem));
    });
    for name in [
        "session.changed",
        "session.removed",
        "session.settled",
        "project.changed",
        "project.removed",
        "chat.reset",
        "chat.item",
        "chat.delta",
        "chat.status",
        "chat.limited",
        "chat.suggestion",
        "rune.changed",
        "keys.changed",
        "test.changed",
        "services.changed",
        "device.changed",
        "usage.changed",
        "pty.data",
        "pty.exit",
        "board.changed",
        "snapshots.changed",
        "wiki.changed",
        "wiki.pages",
        "forge.changed",
        "design.changed",
        "machines.changed",
        "app.changed",
        "plugins.changed",
        "packages.changed",
        "storage.changed",
        "workflows.changed",
        "workflows.runChanged",
        "mcp.changed",
        "mcp.browser",
        "update.changed",
        "hub.environments",
        "hub.pty.data",
        "hub.pty.exit",
    ] {
        if matches!(
            name,
            "machines.changed"
                | "plugins.changed"
                | "packages.changed"
                | "storage.changed"
                | "workflows.changed"
                | "workflows.runChanged"
                | "mcp.changed"
                | "mcp.browser"
        ) && !key.is_empty()
        {
            continue;
        }
        let (events, key) = (output.clone(), key.clone());
        let _ = client.on(name, move |data| {
            if !key.is_empty()
                && matches!(name, "project.changed" | "project.removed")
                && data["id"] == "wiki"
            {
                return;
            }
            let mut data = data.clone();
            scope.event(name, &mut data);
            events.send(Response::Event(key.clone(), name, data))
        });
    }
    tokio::select! {
        biased;
        _=&mut stop => {client.close(); return;}
        _=client.connect()=>{}
    }
    loop {
        let mut request = tokio::select! {
            biased;
            _=&mut stop => break,
            Some(request)=requests.recv()=>request,
            else=>break,
        };
        if let Err(e) = scope.request(&request.method, &mut request.params) {
            output.send(Response::Answer(request.id, Err(e)));
            continue;
        }
        let output = output.clone();
        let method = request.method.clone();
        client.call_then(&request.method, request.params, move |mut reply| {
            if let Ok(value) = &mut reply {
                scope.reply(&method, value);
            }
            output.send(Response::Answer(request.id, reply))
        });
    }
    client.close();
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn info(name: &str, token: &str) -> MachineInfo {
        MachineInfo {
            name: name.into(),
            url: format!("ws://{name}"),
            token: Some(token.to_owned()),
            icon: None,
            error: None,
        }
    }

    #[test]
    fn token_rotation_cancels_pending_work_and_drops_stale_replies_and_events() {
        let (tx, inbox) = mpsc::channel();
        let (start, mut open) = async_mpsc::unbounded_channel::<Start>();
        let mut client = Client {
            links: HashMap::new(),
            inbox,
            start,
            cancelled: VecDeque::new(),
            next: 0,
            revision: 0,
            primary: "ws://local".into(),
        };
        let mut machines = vec![client.attach(info("", "local"))];
        let _local = open.try_recv().unwrap();
        assert!(
            client
                .remotes(&mut machines, vec![info("peer", "old")])
                .is_empty()
        );
        let mut first = open.try_recv().unwrap();
        let old_draft = client.draft_key("peer", b"draft").unwrap();
        assert!(client.send(
            "peer",
            Request {
                id: 7,
                method: "workspace.transfer".into(),
                params: json!({"op":"prepare","id":"@1:chat"})
            }
        ));
        assert_eq!(first.requests.try_recv().unwrap().id, 7);
        assert!(
            client
                .remotes(&mut machines, vec![info("peer", "old")])
                .is_empty()
        );
        assert!(open.try_recv().is_err());
        assert_eq!(
            client.remotes(&mut machines, vec![info("peer", "new")]),
            ["peer"]
        );
        let next = open.try_recv().unwrap();
        assert!(matches!(
            first.stop.try_recv(),
            Err(oneshot::error::TryRecvError::Closed)
        ));
        assert_ne!(first.scope.0, next.scope.0);
        assert_ne!(old_draft, client.draft_key("peer", b"draft").unwrap());
        assert!(
            next.scope
                .request(
                    "workspace.transfer",
                    &mut json!({"op":"prepare","id":"@1:chat"})
                )
                .is_err()
        );
        tx.send((first.scope.0, Response::Answer(7, Ok(json!({"ok":true})))))
            .unwrap();
        for id in [first.scope.0, next.scope.0] {
            tx.send((
                id,
                Response::Event("peer".into(), "project.changed", json!({"id":id})),
            ))
            .unwrap();
        }
        assert!(matches!(
            client.next_response(),
            Some(Response::Answer(7, Err(_)))
        ));
        assert!(
            matches!(client.next_response(),Some(Response::Event(_,_,v)) if v["id"]==next.scope.0)
        );
        assert!(client.next_response().is_none());
    }
}
