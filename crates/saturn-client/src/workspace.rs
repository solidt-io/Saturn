//! Session-aware client. One instance owns one authenticated pairing and
//! zero or more Hub environments multiplexed on its single WebSocket.
mod chat;
mod sync;
mod terminal;

use serde_json::{Value, json};
use std::{
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};
use tokio::{
    sync::{oneshot, watch},
    time::timeout,
};

use crate::{
    ClientState, SaturnClient,
    protocol::*,
    state::{EVENTS, Memory, Route, Stamp},
    transport::Delivery,
};

const WAIT: Duration = Duration::from_secs(12);

struct Endpoint {
    rpc: SaturnClient,
    memory: Mutex<Memory>,
    changed: watch::Sender<u64>,
}

impl Endpoint {
    fn lock(&self) -> MutexGuard<'_, Memory> {
        self.memory.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn notify(&self) {
        self.changed.send_modify(|rev| *rev = rev.wrapping_add(1));
    }
}

impl Drop for Endpoint {
    fn drop(&mut self) {
        self.rpc.close();
    }
}

#[derive(Clone)]
pub struct Workspace(Arc<Endpoint>);

fn failure(error: Delivery, write: bool) -> ClientError {
    match error {
        Delivery::Offline => ClientError::Offline,
        Delivery::Disconnected if write => ClientError::Uncertain,
        Delivery::Disconnected => ClientError::Offline,
        Delivery::Rejected(message) => ClientError::Rejected(message),
        Delivery::Busy => ClientError::Busy,
        Delivery::TooLarge => ClientError::Invalid("request exceeds 16 MiB"),
    }
}

impl Workspace {
    /// Pick a stable, locally unique name for this pairing. Changing the
    /// credentials to point at another owner should create a new pairing.
    pub fn new(
        pairing: &str,
        url: &str,
        token: Option<&str>,
        reconnect: bool,
    ) -> ClientResult<Self> {
        if pairing.trim().is_empty() || pairing.len() > 256 || pairing.chars().any(char::is_control)
        {
            return Err(ClientError::Invalid("pairing key"));
        }
        let rpc = SaturnClient::new(url, token, reconnect)
            .map_err(|e| ClientError::Endpoint(e.to_string()))?;
        let direct = Machine {
            pairing: pairing.to_owned(),
            environment: None,
        };
        let workspace = Self(Arc::new(Endpoint {
            rpc,
            memory: Mutex::new(Memory::new(direct)),
            changed: watch::channel(0).0,
        }));
        let owner = Arc::downgrade(&workspace.0);
        let _ = workspace.0.rpc.listen_state(move |socket, state| {
            if let Some(owner) = owner.upgrade() {
                let work = owner.lock().connection(socket, state);
                owner.notify();
                Self(owner).schedule(work);
            }
        });
        for &event in EVENTS {
            let owner = Arc::downgrade(&workspace.0);
            let _ = workspace.0.rpc.listen(event, move |socket, data| {
                if let Some(owner) = owner.upgrade() {
                    let result = owner.lock().event(socket, event, data);
                    if let Ok(work) = result {
                        owner.notify();
                        Self(owner).schedule(work);
                    }
                }
            });
        }
        Ok(workspace)
    }

    pub fn direct(&self) -> Machine {
        self.0.lock().direct.clone()
    }

    pub fn via(&self, environment: &str) -> Machine {
        Machine {
            pairing: self.direct().pairing,
            environment: Some(environment.to_string()),
        }
    }

    /// Coalesced change notifications. Read the current snapshot after each
    /// wakeup. No frame has to pass through the UI thread.
    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.0.changed.subscribe()
    }

    pub fn snapshot(&self) -> Vec<MachineState> {
        self.0
            .lock()
            .routes
            .values()
            .map(|r| r.view.clone())
            .collect()
    }

    pub fn state(&self, machine: &Machine) -> Option<MachineState> {
        self.0.lock().routes.get(machine).map(|r| r.view.clone())
    }

    /// Wait for the authenticated direct peer's initial session snapshot.
    /// Hub environments reconcile independently and never delay this call.
    pub async fn connect(&self) -> ClientResult<()> {
        self.0
            .rpc
            .connect()
            .await
            .map_err(|e| ClientError::Endpoint(e.to_string()))?;
        self.wait_ready(&self.direct()).await
    }

    pub async fn wait_ready(&self, machine: &Machine) -> ClientResult<()> {
        if machine.pairing != self.direct().pairing {
            return Err(ClientError::Offline);
        }
        let mut listener = self.subscribe();
        timeout(WAIT, async {
            loop {
                {
                    let memory = self.0.lock();
                    if let Some(route) = memory.routes.get(machine) {
                        if let Some(error) = &route.failure {
                            return Err(error.clone());
                        }
                        if route.view.connection == Connection::Ready {
                            return Ok(());
                        }
                    }
                    if memory.routes[&memory.direct].view.connection == Connection::Offline
                        && !self.0.rpc.reconnect()
                    {
                        return Err(ClientError::Offline);
                    }
                }
                listener.changed().await.map_err(|_| ClientError::Offline)?;
            }
        })
        .await
        .map_err(|_| ClientError::Timeout)?
    }

    /// Suspend a connection without killing sessions or replying to pending
    /// approvals. Calling connect again restores the desired subscriptions.
    pub fn close(&self) {
        self.0.rpc.close();
        {
            let mut memory = self.0.lock();
            let socket = memory.socket;
            memory.connection(socket, ClientState::Closed);
        }
        self.0.notify();
    }

    /// Send one documented RPC to a selected route. Never retries. For
    /// approvals and terminal subscriptions use the typed methods instead.
    pub async fn request(
        &self,
        machine: &Machine,
        method: &str,
        params: Value,
    ) -> ClientResult<Value> {
        if method.is_empty() || method.len() > 256 || !params.is_object() {
            return Err(ClientError::Invalid("method or request parameters"));
        }
        if matches!(
            method,
            "hub.call" | "hub.pty" | "chat.approve" | "chat.answer"
        ) || method.starts_with("pty.")
        {
            return Err(ClientError::Unsupported("use a scoped workspace method"));
        }
        let stamp = self.0.lock().stamp(machine)?;
        self.write(&stamp, method, params, |_| Ok(())).await
    }

    async fn read<T: Send + 'static>(
        &self,
        stamp: &Stamp,
        method: &str,
        params: Value,
        apply: impl FnOnce(&mut Memory, &Stamp, Value) -> ClientResult<T> + Send + 'static,
    ) -> ClientResult<T> {
        self.exchange(stamp, method, params, false, |_| Ok(()), apply)
            .await
    }

    async fn write(
        &self,
        stamp: &Stamp,
        method: &str,
        params: Value,
        check: impl FnOnce(&mut Route) -> ClientResult<()>,
    ) -> ClientResult<Value> {
        self.exchange(stamp, method, params, true, check, |_, _, value| Ok(value))
            .await
    }

    /// The caller validates the selected target under the same lock used to
    /// enqueue the request. The transport checks the socket epoch as well.
    /// Apply the reply synchronously on the reader before the next event.
    async fn exchange<T: Send + 'static>(
        &self,
        stamp: &Stamp,
        method: &str,
        params: Value,
        write: bool,
        check: impl FnOnce(&mut Route) -> ClientResult<()>,
        apply: impl FnOnce(&mut Memory, &Stamp, Value) -> ClientResult<T> + Send + 'static,
    ) -> ClientResult<T> {
        let (wire, body) = if let Some(name) = &stamp.machine.environment {
            (
                if method.starts_with("pty.") {
                    "hub.pty"
                } else {
                    "hub.call"
                },
                json!({"name":name,"method":method,"params":params}),
            )
        } else {
            (method, params)
        };
        let (sender, receiver) = oneshot::channel();
        let owner = Arc::downgrade(&self.0);
        let selected = stamp.clone();
        let callback = Box::new(move |reply: Result<Value, Delivery>| {
            let result = reply.map_err(|e| failure(e, write)).and_then(|value| {
                let owner = owner.upgrade().ok_or(ClientError::Offline)?;
                let result = {
                    let mut memory = owner.lock();
                    memory.route(&selected)?;
                    apply(&mut memory, &selected, value)
                };
                owner.notify();
                result
            });
            let _ = sender.send(result);
        });
        let id = {
            let mut memory = self.0.lock();
            check(memory.route(stamp)?)?;
            self.0
                .rpc
                .queue(Some(stamp.socket), wire, body, callback)
                .map_err(|(error, _)| failure(error, write))?
        };
        let _waiting = self.0.rpc.waiting(id);
        match timeout(WAIT, receiver).await {
            Ok(Ok(reply)) => reply,
            _ if write => Err(ClientError::Uncertain),
            Ok(Err(_)) => Err(ClientError::Offline),
            Err(_) => Err(ClientError::Timeout),
        }
    }
}
