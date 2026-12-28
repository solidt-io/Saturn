//! Owner-only mobile relay. Each environment gets one upstream connection,
//! shared by subscribed phones. Issue member keys never reach this dispatcher.
use crate::core::{Core, R};
use crate::push::{Cursor, Kind, Note, Replay};
use crate::util::now;
use saturn_base::protocol::ChatState;
use saturn_base::{config::resolve_machines, protocol::MachineInfo};
use saturn_cli::client::{ClientState, SaturnClient};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

#[derive(Default)]
pub struct Relay(Mutex<BTreeMap<String, Link>>);
enum HistoryJob {
    Reconcile,
    Save(String),
    Forget(String),
}
struct Link {
    queue: tokio::sync::mpsc::Sender<HistoryJob>,
    machine: MachineInfo,
    key: String,
    notifications: tokio::task::JoinHandle<()>,
    history: tokio::task::JoinHandle<()>,
    client: SaturnClient,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Link {
    fn drop(&mut self) {
        self.notifications.abort();
        self.history.abort();
        self.task.abort();
        self.client.close();
    }
}

impl Relay {
    pub fn terminal_client(&self, name: &str, key: &str) -> R<SaturnClient> {
        let links = self.0.lock().unwrap();
        let link = links.get(name).filter(|l| l.key == key && l.client.state() == ClientState::Open)
            .ok_or_else(|| anyhow::anyhow!("Environment offline"))?;
        SaturnClient::new(&link.machine.url, link.machine.token.as_deref(), false)
    }

    pub fn worker(&self, name: &str, key: &str) -> R<SaturnClient> {
        self.0
            .lock()
            .unwrap()
            .get(name)
            .filter(|l| l.key == key && l.client.state() == ClientState::Open)
            .map(|l| l.client.clone())
            .ok_or_else(|| anyhow::anyhow!("Worker unavailable"))
    }

    pub fn key(&self, name: &str) -> R<String> {
        self.0
            .lock()
            .unwrap()
            .get(name)
            .map(|link| link.key.clone())
            .ok_or_else(|| anyhow::anyhow!("Environment unavailable"))
    }

    pub fn reconcile(&self) {
        for link in self.0.lock().unwrap().values() {
            let _ = link.queue.try_send(HistoryJob::Reconcile);
        }
    }

    pub fn clear(&self) {
        self.0.lock().unwrap().clear();
    }
    pub fn list(&self) -> Value {
        Value::Array(
            self.0
                .lock()
                .unwrap()
                .iter()
                .map(|(name, l)| json!({"name":name,"online":l.client.state()==ClientState::Open}))
                .collect(),
        )
    }

    pub async fn call(&self, name: &str, method: &str, params: Value) -> R<Value> {
        anyhow::ensure!(
            matches!(
                method,
                "hello"
                    | "projects.list"
                    | "projects.create"
                    | "board.list"
                    | "board.get"
                    | "board.create"
                    | "board.update"
                    | "board.subtask"
                    | "forge.get"
                    | "forge.detail"
                    | "forge.patch"
                    | "forge.reviewerCandidates"
                    | "forge.setReviewers"
                    | "forge.approve"
                    | "sessions.list"
                    | "sessions.view"
                    | "agents.list"
                    | "app.get"
                    | "chat.get"
                    | "chat.suggestions"
                    | "chat.statuses"
                    | "chat.send"
                    | "chat.approve"
                    | "chat.answer"
                    | "chat.interrupt"
                    | "images.get"
                    | "images.file"
                    | "compose.start"
                    | "voice.transcribe"
                    | "design.proposals"
                    | "design.preview"
                    | "design.dismiss"
                    | "design.history"
                    | "design.read"
                    | "design.save"
                    | "usage.get"
                    | "usage.spend"
            ),
            "Method unavailable through the mobile Hub"
        );
        let client = self
            .0
            .lock()
            .unwrap()
            .get(name)
            .map(|l| l.client.clone())
            .ok_or_else(|| anyhow::anyhow!("Environment unavailable"))?;
        client.call(method, params).await
    }
}

impl Core {
    pub fn sync_relay(self: &Arc<Self>) {
        let mut links = self.relay.0.lock().unwrap();
        let enabled = self.hub.lock().unwrap().settings().is_ok_and(|s| s.enabled);
        let machines = if enabled {
            resolve_machines(&self.config().machines)
        } else {
            Vec::new()
        };
        links.retain(|_, l| {
            if machines.contains(&l.machine) {
                return true;
            }
            l.history.abort();
            if enabled {
                self.store.del(&format!("push-cursor:{}", l.key));
                let _ = self.archive.lock().unwrap().forget(&l.key, None);
            }
            false
        });
        for machine in machines {
            if links.contains_key(&machine.name)
                || machine.error.is_some()
                || machine.token.is_none()
                || machine.url == self.m().url
            {
                continue;
            }
            let Ok(client) = SaturnClient::new(&machine.url, machine.token.as_deref(), true) else {
                continue;
            };
            let generation = client.clone();
            let key = format!(
                "{:x}",
                Sha256::digest(format!(
                    "{}\0{}\0{}",
                    machine.name,
                    machine.url,
                    machine.token.as_deref().unwrap_or_default()
                ))
            );
            // Serialise recovery and live delivery so notifications arriving
            // during a snapshot are never sent a second time.
            let (send_note, mut notes) = tokio::sync::mpsc::channel::<(Note, Option<Cursor>)>(128);
            let recover = Arc::new(tokio::sync::Notify::new());
            let overflow = recover.clone();
            let _unsubscribe = client.on("push.note", move |value| {
                if let Ok(note) = serde_json::from_value::<Note>(value.clone())
                    && note.environment.is_none()
                    && note.kind != Kind::Test
                {
                    let cursor = serde_json::from_value(value["cursor"].clone()).ok();
                    if send_note.try_send((note, cursor)).is_err() {
                        overflow.notify_one();
                    }
                }
            });
            let cursor_key = format!("push-cursor:{key}");
            let mut cursor: Option<Cursor> = self
                .store
                .get(&cursor_key)
                .and_then(|v| serde_json::from_str(&v).ok());
            let weak = Arc::downgrade(self);
            let source = client.clone();
            let name = machine.name.clone();
            let wake = recover.clone();
            let notifications = tokio::spawn(async move {
                let mut live_only = std::collections::HashSet::new();
                loop {
                    let (batch, head) = tokio::select! {
                        biased;
                        _=wake.notified()=>{
                            let result=tokio::time::timeout(std::time::Duration::from_secs(5),source.call_as::<Replay>("push.missed",json!({"after":cursor}))).await;
                            let Ok(Ok(snapshot))=result else {continue};
                            if cursor.as_ref().is_none_or(|old| old.epoch != snapshot.cursor.epoch) {
                                live_only = snapshot.live_only;
                            }
                            (snapshot.notes,Some(snapshot.cursor))
                        }
                        packet=notes.recv()=>{
                            let Some((note,mut head))=packet else {break};
                            if let (Some(last),Some(next))=(&cursor,&head) {
                                if next.epoch==last.epoch && next.seq<=last.seq {
                                    if !live_only.remove(&next.seq) {continue;}
                                    // The saved watermark already covers this live packet.
                                    head = None;
                                } else {
                                    live_only.clear();
                                }
                            }
                            (vec![note],head)
                        }
                    };
                    let Some(core) = weak.upgrade() else { break };
                    let push = core.push.clone();
                    drop(core);
                    for mut note in batch {
                        if note.environment.is_some() || note.kind == Kind::Test {
                            continue;
                        }
                        note.environment = Some(name.clone());
                        push.send_all(note).await;
                    }
                    if let Some(head) = head
                        && let Some(core) = weak.upgrade()
                    {
                        core.store
                            .set(&cursor_key, &serde_json::to_string(&head).unwrap());
                        cursor = Some(head);
                    }
                }
            });
            let history_key = key.clone();
            let (queue, mut jobs) = tokio::sync::mpsc::channel::<HistoryJob>(128);
            let owner = Arc::downgrade(self);
            let upstream = client.clone();
            let history = tokio::spawn(async move {
                let timeout = std::time::Duration::from_secs(10);
                while let Some(job) = jobs.recv().await {
                    let Some(core) = owner.upgrade() else { break };
                    if !core.archive.lock().unwrap().enabled().unwrap_or(false) {
                        continue;
                    }
                    let saved = matches!(job, HistoryJob::Reconcile)
                        && core
                            .archive
                            .lock()
                            .unwrap()
                            .include_saved()
                            .unwrap_or(false);
                    drop(core);
                    let ids = match job {
                        HistoryJob::Forget(id) => {
                            if let Some(core) = owner.upgrade() {
                                let _ =
                                    core.archive.lock().unwrap().forget(&history_key, Some(&id));
                            }
                            continue;
                        }
                        HistoryJob::Save(id) => vec![id],
                        HistoryJob::Reconcile => {
                            // Saved files are opt-in. Neither path resumes a CLI.
                            let index = upstream
                                .call_as::<(std::collections::HashSet<String>, Vec<String>)>(
                                    "chat.cacheIndex",
                                    json!({"includeSaved":saved}),
                                );
                            let Ok(Ok((active, loaded))) =
                                tokio::time::timeout(timeout, index).await
                            else {
                                continue;
                            };
                            let Some(core) = owner.upgrade() else { break };
                            let db = core.archive.lock().unwrap();
                            if let Ok(saved) = db.recent(&history_key) {
                                for (id, _, _) in saved {
                                    if !active.contains(&id) {
                                        let _ = db.forget(&history_key, Some(&id));
                                    }
                                }
                            }
                            loaded
                                .into_iter()
                                .filter(|id| active.contains(id))
                                .collect()
                        }
                    };
                    for id in ids {
                        if !owner.upgrade().is_some_and(|core| {
                            let db = core.archive.lock().unwrap();
                            db.enabled().unwrap_or(false)
                                && (!saved || db.include_saved().unwrap_or(false))
                        }) {
                            break;
                        }
                        if !owner.upgrade().is_some_and(|core| {
                            !core
                                .archive
                                .lock()
                                .unwrap()
                                .excluded(&history_key, &id)
                                .unwrap_or(true)
                        }) {
                            continue;
                        }
                        let read = upstream.call_as::<Option<ChatState>>(
                            "chat.cached",
                            json!({"id":id,"includeSaved":saved}),
                        );
                        if let Ok(Ok(Some(chat))) = tokio::time::timeout(timeout, read).await
                            && chat.session_id == id
                            && let Some(core) = owner.upgrade()
                        {
                            let db = core.archive.lock().unwrap();
                            if !saved || db.include_saved().unwrap_or(false) {
                                let _ = db.remember(&history_key, now(), &chat);
                            }
                        }
                    }
                }
            });
            for event in [
                "session.changed",
                "session.removed",
                "board.changed",
                "project.changed",
                "project.removed",
                "app.changed",
                "chat.reset",
                "chat.suggestion",
                "chat.item",
                "chat.delta",
                "chat.status",
            ] {
                let weak = Arc::downgrade(self);
                let name = machine.name.clone();
                let jobs = queue.clone();
                let expected = key.clone();
                let _unsubscribe = client.on(event, move |data| {
                    let Some(core) = weak.upgrade() else { return };
                    if core.relay.key(&name).as_ref().ok() != Some(&expected) {
                        return;
                    }
                    let removed = event == "session.removed"
                        || (event == "session.changed" && data["archived"] == true);
                    if (removed
                        || ((event == "chat.status" || event == "chat.reset")
                            && data["busy"] == false))
                        && let Some(id) = data[if removed { "id" } else { "sessionId" }].as_str()
                    {
                        let _ = jobs.try_send(if removed {
                            HistoryJob::Forget(id.to_string())
                        } else {
                            HistoryJob::Save(id.to_string())
                        });
                    }
                    core.emit("hub.event", &json!({"name":name,"event":event,"data":data}));
                });
            }
            let weak = Arc::downgrade(self);
            let name = machine.name.clone();
            let expected = key.clone();
            let refresh = queue.clone();
            let _unsubscribe = client.on_state(move |state| {
                if let Some(core) = weak.upgrade()
                    && core.relay.key(&name).as_ref().ok() == Some(&expected)
                {
                    if state == ClientState::Open {
                        recover.notify_one();
                        let _ = refresh.try_send(HistoryJob::Reconcile);
                    }
                    core.emit(
                        "hub.connection",
                        &json!({"name":name,"online":state==ClientState::Open}),
                    );
                }
            });
            let task = tokio::spawn(async move {
                let _ = generation.connect().await;
            });
            links.insert(
                machine.name.clone(),
                Link {
                    machine,
                    key,
                    history,
                    queue,
                    notifications,
                    client,
                    task,
                },
            );
        }
        drop(links);
        self.emit("hub.environments", &self.relay.list());
    }
}
