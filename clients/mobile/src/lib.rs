//! Saturn's native mobile client. The layout ships with the binary and
//! network data never selects a script, local executable or arbitrary RPC.
#![deny(unsafe_code)]
mod actions;
mod agents;
mod alerts;
mod capture;
mod host;
mod jobs;
mod links;
mod markdown;
mod outbox;
mod pictures;
mod platform;
mod qr;
mod review;
mod secure;
mod tools;
mod updates;
mod view;

#[cfg(test)]
mod tests;

use jobs::Jobs;
use rune_ui::{
    App, AppSpec, Key, KeyEvent, SecretInput, TextEdit, Tx, Waker, credentials::Credentials,
};
use saturn_client::{
    Connection, ImageUpload, Machine, MachineState, Pairing, PendingApproval, Target, Workspace,
};
use secure::Saved;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
enum Page {
    #[default]
    Sessions,
    Workspace,
    Connect,
    Machines,
    Chat,
    New,
    Review,
}

struct Response {
    prompt: PendingApproval,
    choices: BTreeMap<String, BTreeSet<String>>,
    fields: BTreeMap<String, TextEdit>,
    secrets: BTreeMap<String, SecretInput>,
}

impl Response {
    fn new(prompt: PendingApproval) -> Self {
        let mut fields = BTreeMap::new();
        let mut secrets = BTreeMap::new();
        for q in &prompt.approval().questions {
            if q.secret {
                secrets.insert(q.id.clone(), SecretInput::new(""));
            } else if q.other || q.options.is_empty() {
                fields.insert(q.id.clone(), TextEdit::new(""));
            }
        }
        Self {
            prompt,
            choices: BTreeMap::new(),
            fields,
            secrets,
        }
    }
}

#[derive(Default)]
struct State {
    native: platform::Native,
    capture: capture::Capture,
    pictures: pictures::Pictures,
    outbox: outbox::Outbox,
    alerts: alerts::Alerts,
    review: review::Review,
    tools: tools::Tools,
    updates: updates::Updates,
    next_update: Option<std::time::Instant>,
    jobs: Option<Jobs>,
    unlocked: bool,
    storage_error: Option<&'static str>,
    saved: Saved,
    clients: BTreeMap<String, Workspace>,
    machines: Vec<MachineState>,
    machine: Option<Machine>,
    page: Page,
    composer: TextEdit,
    pair_text: SecretInput,
    offer: Option<Pairing>,
    message: Option<String>,
    hidden: bool,
    offline: bool,
    response: Option<Response>,
    deciding: Option<PendingApproval>,
    sending: BTreeSet<Target>,
    loading: Option<Target>,
    photos: BTreeMap<Target, Vec<ImageUpload>>,
    forget: Option<String>,
    history_count: usize,
    new: actions::NewChat,
    agent_refresh: Option<(Machine, uuid::Uuid)>,
    wanted: Option<Target>,
    notification: Option<uuid::Uuid>,
    queried: BTreeSet<String>,
    legacy_route: Option<(String, String)>,
}

impl State {
    fn setup(&mut self, wake: Waker) {
        #[cfg(any(target_os = "android", target_os = "ios"))]
        {
            self.native.inbox = Some(host::listen(wake.clone()));
        }
        #[cfg(target_os = "ios")]
        {
            self.native.speech = Some(rune_speech::Speech::with_waker(wake.clone()));
        }
        #[cfg(any(target_os = "android", target_os = "ios"))]
        let store = Credentials::system();
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        let store = Credentials::memory();
        self.start(wake, store);
    }

    fn start(&mut self, wake: Waker, store: Credentials) {
        match Jobs::start(wake, store) {
            Ok(jobs) => self.jobs = Some(jobs),
            Err(_) => self.storage_error = Some("The network worker could not start."),
        }
    }

    fn loaded(&mut self, result: Result<Saved, &'static str>) {
        match result {
            Err(message) => {
                self.storage_error = Some(message);
                return;
            }
            Ok(saved) => self.saved = saved,
        }
        self.unlocked = true;
        self.publish_alert_policy();
        self.storage_error = None;
        self.alerts.request_apns = self.saved.mode == alerts::Mode::Apple;
        let last = self.saved.active.take();
        if self.notification.is_none() && self.legacy_route.is_none() {
            self.wanted = self.wanted.take().or(last);
        }
        for record in &self.saved.profiles {
            if let Ok(client) = record
                .pairing()
                .and_then(|p| p.workspace(&record.id, true).map_err(|_| "Invalid profile"))
            {
                self.clients.insert(record.id.clone(), client);
            }
        }
        for client in self.clients.values() {
            if let Some(jobs) = &self.jobs {
                jobs.watch(client);
            }
            self.resume(client);
        }
        if self.clients.is_empty() || self.offer.is_some() {
            self.page = Page::Connect;
        }
        self.refresh();
    }

    fn persist(&self) {
        if self.unlocked
            && let Some(jobs) = &self.jobs
        {
            jobs.persist(&self.saved);
        }
    }

    fn current(&self) -> Option<&MachineState> {
        self.machines
            .iter()
            .find(|state| Some(&state.machine) == self.machine.as_ref())
    }

    fn active(&self) -> Option<&Target> {
        self.saved.active.as_ref()
    }

    fn owner(&self, machine: &Machine) -> Option<Workspace> {
        self.clients.get(&machine.pairing).cloned()
    }

    fn label<'a>(&'a self, machine: &'a Machine) -> &'a str {
        if let Some(environment) = &machine.environment {
            return environment;
        }
        self.saved
            .profiles
            .iter()
            .find(|p| p.id == machine.pairing)
            .map_or("Saturn", |p| &p.name)
    }

    fn refresh(&mut self) {
        self.machines = self
            .clients
            .values()
            .flat_map(Workspace::snapshot)
            .collect();
        self.resolve_links();
        self.sync_alerts();
        if self.machine.is_none() {
            self.machine = self
                .saved
                .profiles
                .first()
                .and_then(|p| self.clients.get(&p.id))
                .map(Workspace::direct);
        }
        if let Some(target) = self.wanted.clone()
            && self.offer.is_none()
            && self.machines.iter().any(|m| {
                m.machine == target.machine
                    && m.connection == Connection::Ready
                    && m.sessions
                        .get(&target.session)
                        .is_some_and(|s| s.view == "chat")
            })
        {
            self.wanted = None;
            self.open(target);
        }
        if self
            .current()
            .is_some_and(|m| m.connection == Connection::Ready)
            && self.message.as_deref() == Some(UNREACHABLE)
        {
            self.message = None;
        }
        let pending = self
            .active()
            .filter(|_| !self.hidden && self.page == Page::Chat)
            .and_then(|t| self.owner(&t.machine)?.pending(t).into_iter().next());
        if self.response.as_ref().map(|r| &r.prompt) != pending.as_ref() {
            self.response = pending.map(Response::new);
        }
    }

    fn draft_changed(&mut self) -> bool {
        let Some(target) = self.active().cloned() else {
            return false;
        };
        if self.saved.draft(&target) == self.composer.text {
            return false;
        }
        self.saved.set_draft(&target, &self.composer.text);
        self.persist();
        true
    }

    fn poll(&mut self, _now: f64, tx: &mut Tx) -> bool {
        let mut changed = self.draft_changed();
        while let Some(payload) = self
            .native
            .inbox
            .as_ref()
            .and_then(|inbox| inbox.try_recv().ok())
        {
            self.platform_event(&payload);
            changed = true;
        }
        while let Some(done) = self.jobs.as_ref().and_then(Jobs::next) {
            done(self);
            changed = true;
        }
        changed |= self.poll_updates(_now, tx);
        changed |= self.poll_outbox();
        changed |= self.poll_pictures();
        changed |= self.poll_capture(_now, tx);
        changed |= self.poll_tools(_now, tx);
        changed |= self.poll_review(_now, tx);
        if std::mem::take(&mut self.alerts.request_apns) {
            tx.register_remote_notifications();
        }
        #[cfg(any(target_os = "ios", test))]
        if let Some(speech) = &self.native.speech {
            let events = speech.take_events();
            if !events.is_empty() && !speech.is_active() {
                if events
                    .iter()
                    .any(|e| matches!(e, rune_speech::SpeechEvent::Failed { .. }))
                {
                    self.cancel_voice();
                    self.message = Some("Voice playback is unavailable.".into());
                }
                changed |= self.native.speaking.take().is_some();
            }
        }
        changed
    }

    fn resume(&self, client: &Workspace) {
        if !self.hidden
            && !self.offline
            && let Some(jobs) = &self.jobs
        {
            let client = client.clone();
            let id = client.direct();
            jobs.run(async move { client.connect().await }, move |s, result| {
                if result.is_err() && s.machine.as_ref() == Some(&id) && !s.hidden && !s.offline {
                    s.message = Some(UNREACHABLE.into());
                }
            });
        }
    }

    fn connectivity(&mut self, hidden: bool, offline: bool) {
        let before = self.hidden || self.offline;
        if hidden || offline {
            self.outbox.pause();
            self.cancel_voice();
        }
        if hidden {
            self.cancel_scan();
        }
        self.hidden = hidden;
        self.offline = offline;
        self.draft_changed();
        if hidden {
            self.stop_speech();
            self.response = None;
            self.pair_text.clear_and_hide();
        }
        if before == (hidden || offline) {
            return;
        }
        for client in self.clients.values() {
            if hidden || offline {
                client.close();
            } else {
                self.resume(client);
            }
        }
        self.refresh();
    }

    fn back(&mut self) -> bool {
        if self.pictures.open.take().is_some() {
            return true;
        }
        if self.capture.scanner.is_some() {
            self.cancel_scan();
            return true;
        }
        if self.capture.voice.is_some() {
            self.cancel_voice();
            return true;
        }
        self.message = None;
        self.forget = None;
        match self.page {
            Page::Sessions => return false,
            Page::Workspace => return self.tools_back(),
            Page::Chat => self.close_chat(),
            Page::Connect => {
                self.pair_text.clear_and_hide();
                self.offer = None;
                if self.clients.is_empty() {
                    return false;
                }
                self.page = Page::Machines;
            }
            _ => {
                self.page = if self.active().is_some() {
                    Page::Chat
                } else {
                    Page::Sessions
                }
            }
        }
        self.refresh();
        true
    }

    fn key(&mut self, key: &KeyEvent, tx: &mut Tx) -> bool {
        if key.key == Key::Escape {
            if tx.focused().is_some() {
                tx.blur();
                return true;
            }
            return self.back();
        }
        false
    }
}

const UNREACHABLE: &str = "Cannot reach this machine. Check its address and pairing.";

fn app() -> App<State> {
    App::new(AppSpec {
        min_size: Some((300., 400.)),
        setup: Some(State::setup),
        poll: Some(State::poll),
        on_key: Some(State::key),
        ..AppSpec::new("Saturn", (390., 844.), State::default, view::render)
    })
    .on_open_url(|s, url, _| s.open_url(url))
    .on_remote_notification_token(|s, token, _| s.apple_token(token))
    .on_remote_notification(|s, payload, _completion, _| s.notification(&payload))
    .on_visibility(|s, shown, _| s.connectivity(!shown, s.offline))
    .on_network_change(|s, status, _| s.connectivity(s.hidden, status.is_offline()))
    .on_memory_warning(|s, _| {
        s.history_count = 30;
        s.pictures = Default::default();
        s.pictures.low_memory = true;
        s.photos
            .retain(|target, _| s.saved.active.as_ref() == Some(target));
        true
    })
    .on_close(|s, _| s.connectivity(true, s.offline))
}

pub fn run() {
    app().run();
}

rune_ui::android_main!(run);
