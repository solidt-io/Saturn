use std::collections::HashSet;
use std::sync::Mutex;

use serde::Serialize;
use tokio::sync::mpsc::UnboundedSender;

pub struct Client {
    pub(crate) uploads: crate::uploads::Uploads,
    pub id: u64,
    pub relay: std::sync::atomic::AtomicBool,
    pub tx: UnboundedSender<String>,
    pub attached: Mutex<HashSet<String>>,
}

/// Fans events out to connected clients; terminal output only goes to the clients showing that terminal.
#[derive(Default)]
pub struct Emitter {
    clients: Mutex<Vec<std::sync::Arc<Client>>>,
}

impl Emitter {
    pub fn add(&self, c: std::sync::Arc<Client>) {
        self.clients.lock().unwrap().push(c);
    }

    pub fn remove(&self, id: u64) {
        self.clients.lock().unwrap().retain(|c| c.id != id);
    }

    pub fn close_all(&self) {
        self.clients.lock().unwrap().clear();
    }

    pub fn emit<T: Serialize>(&self, event: &str, data: &T) {
        let Ok(msg) = serde_json::to_string(&serde_json::json!({ "event": event, "data": data }))
        else {
            return;
        };
        self.send(event, None, msg);
    }

    pub fn pty_data(&self, id: &str, data: &str) {
        let Ok(msg) = serde_json::to_string(
            &serde_json::json!({ "event": "pty.data", "data": { "id": id, "data": data } }),
        ) else {
            return;
        };
        self.send("pty.data", Some(id), msg);
    }

    fn send(&self, event: &str, target: Option<&str>, msg: String) {
        for c in self.clients.lock().unwrap().iter() {
            if event.starts_with("hub.") && !c.relay.load(std::sync::atomic::Ordering::Relaxed) {
                continue;
            }
            if let Some(t) = target
                && !c.attached.lock().unwrap().contains(t)
            {
                continue;
            }
            let _ = c.tx.send(msg.clone());
        }
    }
}
