//! Direct alerts use a private, receive-only WebSocket. UnifiedPush and
//! APNs enroll only the direct machine and ask it to relay its Hub events.
use super::{Connection, Pairing, State, Workspace, host};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;
use tokio::task::JoinHandle;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Off,
    Direct,
    Unified,
    Apple,
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct Policy {
    pub approvals: bool,
    pub done: bool,
    pub previews: bool,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            approvals: true,
            done: true,
            previews: false,
        }
    }
}

#[derive(Clone, Deserialize, PartialEq, Eq)]
struct Endpoint {
    endpoint: String,
    #[serde(default)]
    p256dh: String,
    #[serde(default)]
    auth: String,
}

impl Endpoint {
    fn apple(token: Vec<u8>) -> Option<Self> {
        if !(16..=256).contains(&token.len()) {
            return None;
        }
        let mut endpoint = String::from("apns:");
        for byte in token {
            use std::fmt::Write;
            write!(endpoint, "{byte:02x}").ok()?;
        }
        Some(Self {
            endpoint,
            p256dh: String::new(),
            auth: String::new(),
        })
    }

    fn valid_web_push(&self) -> bool {
        self.endpoint.len() <= 4096
            && (1..=512).contains(&self.p256dh.len())
            && (1..=256).contains(&self.auth.len())
            && url::Url::parse(&self.endpoint).is_ok_and(|url| {
                url.scheme() == "https"
                    && url.username().is_empty()
                    && url.password().is_none()
                    && url.fragment().is_none()
            })
    }

    fn registration(&self, policy: Policy) -> Value {
        let name = if self.endpoint.starts_with("apns:") {
            "iOS"
        } else {
            "Android"
        };
        json!({"endpoint": self.endpoint, "p256dh": self.p256dh, "auth": self.auth,
            "name": name, "approvals": policy.approvals, "done": policy.done, "previews": policy.previews, "relay": true})
    }
}

#[derive(Default)]
pub struct Alerts {
    pub request_apns: bool,
    pub pending: Option<Mode>,
    apple: Option<Endpoint>,
    unified: BTreeMap<String, Endpoint>,
    direct: BTreeMap<String, JoinHandle<()>>,
    service: bool,
    attempted: BTreeSet<String>,
    confirmed: BTreeMap<String, (Endpoint, Policy)>,
    pub confirm_previews: bool,
    pub testing: bool,
    in_flight: BTreeSet<String>,
    failed: BTreeSet<String>,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum Event {
    NativeReady,
    Allowed {
        mode: Mode,
    },
    Refused,
    NoDistributor,
    Endpoint {
        pairing: String,
        #[serde(flatten)]
        record: Endpoint,
    },
    PushFailed {
        pairing: String,
    },
    Unavailable,
}

impl State {
    pub fn set_alert_policy(&mut self, change: fn(&mut Policy)) {
        let old = self.saved.preferences.alerts;
        change(&mut self.saved.preferences.alerts);
        if !self.saved.preferences.alerts.approvals && !self.saved.preferences.alerts.done {
            self.saved.preferences.alerts = old;
            self.message = Some("Choose at least one event, or turn off notifications.".into());
            return;
        }
        for (_, job) in std::mem::take(&mut self.alerts.direct) {
            job.abort();
        }
        self.alerts.confirm_previews = false;
        self.alerts.failed.clear();
        self.publish_alert_policy();
        self.persist();
        self.sync_alerts();
    }

    pub fn publish_alert_policy(&self) {
        if self.unlocked {
            host::post(
                json!({"kind":"alertPolicy","mode":self.saved.mode,"policy":self.saved.preferences.alerts}),
            );
        }
    }

    pub fn test_alert(&mut self) {
        if self.alerts.testing || self.saved.mode == Mode::Off {
            return;
        }
        let Some(id) = self.machine.as_ref().map(|m| m.pairing.clone()) else {
            return;
        };
        if self.saved.mode == Mode::Direct {
            if !host::post(
                json!({"kind":"notify","pairing":id,"note":{"kind":"test","session":""}}),
            ) {
                self.message = Some("Direct notifications unavailable.".into());
            }
            return;
        }
        let (Some(client), Some(endpoint), Some(jobs)) = (
            self.clients.get(&id).cloned(),
            self.saved.registrations.get(&id).cloned(),
            &self.jobs,
        ) else {
            self.message = Some("This machine has not finished registering notifications.".into());
            return;
        };
        self.alerts.testing = true;
        jobs.run(
            async move {
                client
                    .request(&client.direct(), "push.test", json!({"endpoint":endpoint}))
                    .await
            },
            move |s, result| {
                s.alerts.testing = false;
                if s.machine.as_ref().is_some_and(|m| m.pairing == id) {
                    s.message = Some(
                        if result.is_ok() {
                            "Test sent. Check the phone for delivery."
                        } else {
                            "Notification test failed. Check this pairing and the delivery service."
                        }
                        .into(),
                    );
                }
            },
        );
    }

    pub fn enable_alerts(&mut self, mode: Mode) {
        if self.alerts.pending.is_some() || self.clients.is_empty() {
            return;
        }
        if mode == Mode::Off {
            self.apply_alerts(Mode::Off);
            return;
        }
        self.alerts.pending = Some(mode);
        #[cfg(any(target_os = "ios", test))]
        if mode == Mode::Apple
            && let Some(jobs) = &self.jobs
        {
            let (send, receive) = tokio::sync::oneshot::channel();
            rune_notify::request_permission_with_options(
                rune_notify::PermissionOptions::new().sound(true),
                move |result| {
                    let _ = send.send(result.is_allowed());
                },
            );
            jobs.run(
                async move { receive.await.unwrap_or(false) },
                |s, allowed| {
                    if s.alerts.pending != Some(Mode::Apple) {
                        return;
                    }
                    if allowed {
                        s.apply_alerts(Mode::Apple);
                    } else {
                        s.alert_error("Allow notifications in Settings to use APNs.");
                    }
                },
            );
            return;
        }
        if !host::post(json!({"kind": "permission", "mode":mode})) {
            self.alert_error("Could not request notification access.");
        }
    }

    fn alert_error(&mut self, message: &str) {
        self.alerts.pending = None;
        self.message = Some(message.into());
    }

    fn apply_alerts(&mut self, mode: Mode) {
        let before = self.saved.mode;
        self.alerts.pending = None;
        self.saved.mode = mode;
        self.alerts.confirm_previews = false;
        self.publish_alert_policy();
        self.alerts.attempted.clear();
        self.alerts.failed.clear();
        self.alerts.confirmed.clear();
        if before == Mode::Unified && mode != before {
            self.alerts.unified.clear();
            for pairing in self.clients.keys() {
                host::post(json!({"kind":"unregister","pairing":pairing}));
            }
        }
        if mode == Mode::Apple {
            self.alerts.request_apns = true;
        } else {
            self.alerts.apple = None;
            self.alerts.request_apns = false;
        }
        self.message = None;
        self.persist();
        self.sync_alerts();
    }

    pub fn apple_token(&mut self, result: Result<Vec<u8>, String>) {
        if self.saved.mode != Mode::Apple {
            return;
        }
        let Some(endpoint) = result.ok().and_then(Endpoint::apple) else {
            self.alert_error("APNs registration failed. Check this build’s signing and network.");
            return;
        };
        self.alerts.apple = Some(endpoint);
        self.alerts.failed.clear();
        self.sync_alerts();
    }

    pub fn alert_event(&mut self, payload: &str) {
        let Ok(event) = serde_json::from_str::<Event>(payload) else {
            return;
        };
        match event {
            Event::NativeReady => {
                self.publish_alert_policy();
                self.alerts.service = false;
                self.alerts.attempted.clear();
                self.sync_alerts();
            }
            Event::Allowed { mode }
                if self.alerts.pending == Some(mode)
                    && matches!(mode, Mode::Direct | Mode::Unified)
                    && !self.clients.is_empty() =>
            {
                self.apply_alerts(mode)
            }
            Event::Refused => {
                if self.saved.mode == Mode::Direct && self.alerts.pending.is_none() {
                    self.apply_alerts(Mode::Off);
                }
                self.alert_error("Allow notifications in Android Settings to receive alerts.");
            }
            Event::NoDistributor => {
                self.alert_error("Install a UnifiedPush distributor such as ntfy and try again.")
            }
            Event::Endpoint { pairing, record }
                if self.clients.contains_key(&pairing)
                    && self.saved.mode == Mode::Unified
                    && self.alerts.attempted.contains(&pairing) =>
            {
                if !record.valid_web_push() {
                    self.alert_error("This distributor did not provide a secure push endpoint.");
                    return;
                }
                self.alerts.failed.remove(&pairing);
                self.alerts.unified.insert(pairing, record);
                self.sync_alerts();
            }
            Event::PushFailed { pairing }
                if self.clients.contains_key(&pairing) && self.saved.mode == Mode::Unified =>
            {
                self.alert_error(
                    "UnifiedPush registration failed. Check your distributor and try again.",
                );
            }
            Event::Unavailable => self.alert_error("This platform action is unavailable."),
            _ => {}
        }
    }

    pub fn sync_alerts(&mut self) {
        if !self.unlocked {
            return;
        }
        let mode = self.saved.mode;
        let policy = self.saved.preferences.alerts;
        if mode != Mode::Direct || self.clients.is_empty() {
            for (_, job) in std::mem::take(&mut self.alerts.direct) {
                job.abort();
            }
            if std::mem::take(&mut self.alerts.service) {
                host::post(json!({"kind":"stopDirect"}));
            }
        } else if !self.hidden && !self.alerts.service {
            self.alerts.service = host::post(json!({"kind":"startDirect"}));
        }
        let Some(jobs) = &self.jobs else { return };
        for profile in &self.saved.profiles {
            let id = &profile.id;
            let Some(client) = self.clients.get(id) else {
                continue;
            };
            if mode == Mode::Direct
                && self.alerts.service
                && !self.alerts.direct.contains_key(id)
                && let Ok(pair) = profile.pairing()
            {
                let task = jobs.background(listen(id.clone(), pair, policy));
                self.alerts.direct.insert(id.clone(), task);
            }
            if !self
                .machines
                .iter()
                .any(|m| m.machine == client.direct() && m.connection == Connection::Ready)
            {
                self.alerts.attempted.remove(id);
                self.alerts.failed.remove(id);
                self.alerts.confirmed.remove(id);
                continue;
            }
            if mode == Mode::Unified && self.alerts.attempted.insert(id.clone()) {
                let id = id.clone();
                let remote = client.clone();
                jobs.run(
                    async move {
                        remote
                            .request(&remote.direct(), "push.key", json!({}))
                            .await
                    },
                    move |s, result| {
                        if s.saved.mode != Mode::Unified || !s.clients.contains_key(&id) {
                            return;
                        }
                        if let Ok(value) = result
                            && let Some(key) = value.get("key").and_then(Value::as_str)
                            && (32..=512).contains(&key.len())
                            && host::post(json!({"kind":"register","pairing":id,"key":key}))
                        {
                            return;
                        }
                        s.alert_error("Could not request a UnifiedPush registration.");
                    },
                );
            }
            let endpoint = match mode {
                Mode::Unified => self.alerts.unified.get(id),
                Mode::Apple => self.alerts.apple.as_ref(),
                _ => None,
            };
            let old = self.saved.registrations.get(id).cloned();
            if endpoint.is_none() && (old.is_none() || matches!(mode, Mode::Apple | Mode::Unified))
            {
                continue;
            }
            if self
                .alerts
                .confirmed
                .get(id)
                .is_some_and(|(old, previous)| Some(old) == endpoint && *previous == policy)
                || self.alerts.failed.contains(id)
                || !self.alerts.in_flight.insert(id.clone())
            {
                continue;
            }
            let client = client.clone();
            let id = id.clone();
            let endpoint = endpoint.cloned();
            jobs.run(
                async move {
                    let result = register(&client, old.as_deref(), endpoint.as_ref(), policy).await;
                    (endpoint, result)
                },
                move |s, (endpoint, result)| {
                    s.alerts.in_flight.remove(&id);
                    if !s.clients.contains_key(&id) {
                        return;
                    }
                    if result.is_err() {
                        s.alerts.failed.insert(id);
                        s.alert_error(
                            "Could not update alerts on this machine. Reconnect to retry.",
                        );
                        return;
                    }
                    if let Some(record) = endpoint {
                        s.saved
                            .registrations
                            .insert(id.clone(), record.endpoint.clone());
                        s.alerts.confirmed.insert(id, (record, policy));
                    } else {
                        s.saved.registrations.remove(&id);
                        s.alerts.confirmed.remove(&id);
                    }
                    s.persist();
                    s.sync_alerts();
                },
            );
        }
    }

    pub fn remove_alerts(&mut self, id: &str, client: Workspace) {
        if let Some(job) = self.alerts.direct.remove(id) {
            job.abort();
        }
        self.alerts.unified.remove(id);
        self.alerts.attempted.remove(id);
        self.alerts.confirmed.remove(id);
        self.alerts.failed.remove(id);
        if self.saved.mode == Mode::Unified {
            host::post(json!({"kind":"unregister","pairing":id}));
        }
        if let Some(old) = self.saved.registrations.remove(id)
            && let Some(jobs) = &self.jobs
        {
            jobs.run(
                async move {
                    let result = register(&client, Some(&old), None,Policy::default()).await;
                    client.close();
                    result
                },
                |s, result| if result.is_err() {
                    s.message = Some("Removed this pairing locally. Remove its alerts on the offline machine as well.".into());
                },
            );
        } else {
            client.close();
        }
    }
}

async fn register(
    client: &Workspace,
    old: Option<&str>,
    new: Option<&Endpoint>,
    policy: Policy,
) -> saturn_client::ClientResult<()> {
    let machine = client.direct();
    if let Some(old) = old
        && new.is_none_or(|record| record.endpoint != old)
    {
        client
            .request(&machine, "push.unregister", json!({"endpoint":old}))
            .await?;
    }
    if let Some(record) = new {
        client
            .request(&machine, "push.register", record.registration(policy))
            .await?;
    }
    Ok(())
}

async fn listen(pairing: String, pair: Pairing, policy: Policy) {
    let mut cursor = None;
    let mut pause = 2;
    loop {
        if let Ok(mut feed) = pair.notifications(cursor.clone(), policy.previews).await {
            while let Ok(batch) = feed.next_batch().await {
                pause = 2;
                for note in batch.notes {
                    if note.kind == saturn_client::NotificationKind::Approval && !policy.approvals {
                        continue;
                    }
                    let kind = if note.kind == saturn_client::NotificationKind::Done && !policy.done
                    {
                        saturn_client::NotificationKind::Dismiss
                    } else {
                        note.kind
                    };
                    host::post(json!({"kind":"notify","pairing":pairing,
                        "note":{"kind":kind,"session":note.session,"environment":note.environment,
                            "title":if policy.previews{&note.title}else{""},"body":if policy.previews{&note.body}else{""}}}));
                }
                cursor = Some(batch.cursor);
            }
        }
        tokio::time::sleep(Duration::from_secs(pause)).await;
        pause = (pause * 2).min(60);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn push_registration_is_private_and_requires_the_selected_mode() {
        let record = Endpoint::apple(vec![0xaf; 32]).unwrap();
        assert_eq!(record.endpoint, format!("apns:{}", "af".repeat(32)));
        assert_eq!(record.registration(Policy::default())["previews"], false);
        assert!(Endpoint::apple(vec![0; 8]).is_none());
        let mut state = State::default();
        state.apple_token(Ok(vec![0; 32]));
        assert!(state.alerts.apple.is_none());
        state.alert_event(r#"{"kind":"allowed","mode":"direct"}"#);
        assert_eq!(state.saved.mode, Mode::Off);
        state.alert_event(r#"{"kind":"endpoint","pairing":"unknown","endpoint":"https://example.test","p256dh":"key","auth":"a"}"#);
        assert!(state.alerts.unified.is_empty());
    }
}
