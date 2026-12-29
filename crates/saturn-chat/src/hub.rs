use std::collections::HashMap;
use std::future::Future;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use saturn_base::argv::{fill_template, vars};
use saturn_base::images::ImageStore;
use saturn_base::protocol::{
    ApprovalDecision, ChatAnswers, ChatDriver, ChatItem, ChatState, ChatStatus, Session, Tone,
};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::acp::AcpDriver;
use crate::claude::{
    ClaudeDriver, claude_history, claude_resume_argv, claude_transcript, projects_dir,
};
use crate::codex::{CodexDriver, codex_history, codex_resume_argv};
use crate::detect::{codex_home, codex_rollout};
use crate::driver::{AgentOpts, Driver, DriverHooks, Prompt, effort_args};
use crate::log::{ChatEvent, ChatLog, SharedLog, Sink};
use crate::pi::{PiDriver, pi_history, pi_resume_argv, pi_session_file, pi_sessions_dir};

const IDLE_STOP: Duration = Duration::from_secs(15 * 60);

pub type Emit = Arc<dyn Fn(ChatEvent) + Send + Sync>;
pub type OptsFn = Arc<dyn Fn(&Session) -> AgentOpts + Send + Sync>;

/// What the hub needs from the daemon.
#[derive(Clone)]
pub struct HubHost {
    /// Every event, in order, from a task of its own; it may call back into the hub.
    pub emit: Emit,
    /// How to start the agent for a session: binary, env and so on. Called with the hub locked, so it must not call the hub.
    pub opts: OptsFn,
    pub images: ImageStore,
    /// Conversations brought in from elsewhere, one JSON file per session, shown before what the agent has itself.
    pub saved: PathBuf,
    pub handoff: Arc<dyn Fn(&str) -> Option<crate::log::Handoff> + Send + Sync>,
}

/// The CLI command that opens a session's conversation; ACP agents need a resume template from their config.
pub fn resume_argv(s: &Session, bin: &str, template: Option<&str>) -> anyhow::Result<Vec<String>> {
    let Some(r) = s.ref_.as_deref() else {
        anyhow::bail!("this session has no agent session to resume yet")
    };
    match s.driver {
        Some(ChatDriver::Claude) => {
            let mut argv = claude_resume_argv(bin, r, s.model.as_deref(), s.access);
            argv.extend(effort_args(s.driver, s.effort));
            return Ok(argv);
        }
        Some(ChatDriver::Codex) => {
            let mut argv = codex_resume_argv(bin, r, s.model.as_deref(), s.access);
            argv.extend(effort_args(s.driver, s.effort));
            return Ok(argv);
        }
        Some(ChatDriver::Pi) => {
            let mut argv = pi_resume_argv(bin, r, s.model.as_deref());
            argv.extend(crate::pi::pi_access_args(s.access)?);
            argv.extend(effort_args(s.driver, s.effort));
            return Ok(argv);
        }
        Some(ChatDriver::Acp) => {
            if let Some(t) = template.filter(|t| !t.is_empty()) {
                return fill_template(t, &vars(&[("ref", Some(r)), ("model", s.model.as_deref())]));
            }
        }
        Some(ChatDriver::Provider) => anyhow::bail!("This package supplies chat only"),
        None => {}
    }
    anyhow::bail!(
        "{} has no command to open its conversation in a terminal; set resume for it in config.toml",
        s.agent.as_deref().unwrap_or("this agent")
    )
}

struct Running {
    serial: u64,
    driver: Arc<dyn Driver>,
}

#[derive(Default)]
struct State {
    logs: HashMap<String, SharedLog>,
    drivers: HashMap<String, Running>,
    used: HashMap<String, Instant>,
    serial: u64,
}

struct Inner {
    host: HubHost,
    tx: mpsc::UnboundedSender<ChatEvent>,
    state: Mutex<State>,
    reaper: Mutex<Option<JoinHandle<()>>>,
}

/// Keeps one chat log per session and starts the agent's process only while it is needed.
#[derive(Clone)]
pub struct ChatHub {
    inner: Arc<Inner>,
}

impl ChatHub {
    /// Needs a tokio runtime: events go out from a task, and idle agents are stopped from another.
    pub fn new(host: HubHost) -> Self {
        let (tx, mut rx) = mpsc::unbounded_channel::<ChatEvent>();
        let emit = host.emit.clone();
        tokio::spawn(async move {
            while let Some(e) = rx.recv().await {
                emit(e);
            }
        });
        let inner = Arc::new(Inner {
            host,
            tx,
            state: Mutex::new(State::default()),
            reaper: Mutex::new(None),
        });
        let weak: Weak<Inner> = Arc::downgrade(&inner);
        let reaper = tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(60));
            tick.tick().await;
            loop {
                tick.tick().await;
                let Some(inner) = weak.upgrade() else { return };
                ChatHub { inner }.reap();
            }
        });
        if let Ok(mut r) = inner.reaper.lock() {
            *r = Some(reaper);
        }
        Self { inner }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.inner.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn log_in(&self, st: &mut State, sid: &str) -> SharedLog {
        st.logs
            .entry(sid.to_string())
            .or_insert_with(|| {
                let tx = self.inner.tx.clone();
                let sink: Sink = Arc::new(move |e| {
                    let _ = tx.send(e);
                });
                let mut log = ChatLog::new(sid, sink);
                log.handoff = (self.inner.host.handoff)(sid);
                // A handoff already includes the saved branch or imported conversation.
                if log.handoff.is_none() {
                    log.prefix = self.saved(sid);
                }
                Arc::new(Mutex::new(log))
            })
            .clone()
    }

    fn start_in(&self, st: &mut State, s: &Session) -> anyhow::Result<Arc<dyn Driver>> {
        if let Some(cur) = st.drivers.get(&s.id).filter(|r| r.driver.alive()) {
            return Ok(cur.driver.clone());
        }
        let Some(kind) = s.driver else {
            anyhow::bail!("this agent has no chat view")
        };
        let log = self.log_in(st, &s.id);
        let mut agent = (self.inner.host.opts)(s);
        let provider=agent.provider.take();
        let opts=agent.into_driver(s.ref_.clone(),self.inner.host.images.clone());
        if let Ok(mut l) = log.lock() {
            if kind==ChatDriver::Provider && !l.ready {
                crate::provider::history::load(&self.inner.host.saved,s,&mut l);
            }
            l.set_suggestions(opts.suggestions);
        }
        st.serial += 1;
        let serial = st.serial;
        let weak = Arc::downgrade(&self.inner);
        let (sid, tx) = (s.id.clone(), self.inner.tx.clone());
        let (msid, mtx) = (s.id.clone(), self.inner.tx.clone());
        let (usid, utx) = (s.id.clone(), self.inner.tx.clone());
        let exit_log = log.clone();
        let hooks = DriverHooks {
            log: log.clone(),
            ref_: Arc::new(move |r| {
                let _ = tx.send(ChatEvent::Ref {
                    session_id: sid.clone(),
                    ref_: r,
                });
            }),
            model: Arc::new(move |label| {
                let _ = mtx.send(ChatEvent::Model {
                    session_id: msid.clone(),
                    label,
                });
            }),
            usage: Arc::new(move |used| {
                let _ = utx.send(ChatEvent::Usage {
                    session_id: usid.clone(),
                    used,
                });
            }),
            exit: {
                let sid = s.id.clone();
                Arc::new(move |error| {
                    if let Some(inner) = weak.upgrade() {
                        let mut st = inner.state.lock().unwrap_or_else(|e| e.into_inner());
                        if st.drivers.get(&sid).is_some_and(|r| r.serial == serial) {
                            st.drivers.remove(&sid);
                        }
                    }
                    if let Some(e) = error
                        && let Ok(mut l) = exit_log.lock()
                    {
                        l.notice(&e, Tone::Error);
                    }
                })
            },
        };
        let driver: Arc<dyn Driver> = match kind {
            ChatDriver::Claude => Arc::new(ClaudeDriver::new(opts, hooks)),
            ChatDriver::Acp => Arc::new(AcpDriver::new(opts, hooks)),
            ChatDriver::Provider => Arc::new(crate::provider::ProviderDriver::start(
                provider.ok_or_else(||anyhow::anyhow!("The agent package is unavailable or disabled"))?,opts,hooks,&self.inner.host.saved)?),
            ChatDriver::Codex => Arc::new(CodexDriver::new(opts, hooks)),
            ChatDriver::Pi => Arc::new(PiDriver::new(opts, hooks)?),
        };
        st.drivers.insert(
            s.id.clone(),
            Running {
                serial,
                driver: driver.clone(),
            },
        );
        st.used.insert(s.id.clone(), Instant::now());
        // The provider connection records its own startup error exactly once,
        // before closing the on-disk transcript.
        if kind == ChatDriver::Provider {return Ok(driver);}
        let (ready, d) = (driver.ready(), driver.clone());
        tokio::spawn(async move {
            if let Some(Err(msg)) = ready.wait().await {
                if let Ok(mut l) = log.lock() {
                    if !l.ready {
                        l.reset_history(Vec::new());
                    }
                    l.notice(&msg, Tone::Error);
                    l.set_busy(false);
                }
                d.stop();
            }
        });
        Ok(driver)
    }

    /// A turn keeps its translator during an upgrade. Only the next turn
    /// opens a new connection, using the previously confirmed session ID.
    pub async fn reconcile_provider(&self,sid:&str,revision:&str) {
        let stale=self.lock().drivers.get(sid).is_some_and(|r|
            !r.driver.alive() || !r.driver.reusable() || r.driver.provider_revision()!=Some(revision));
        if stale && !self.busy(sid) { self.stop(sid).await; }
    }

    pub fn running_pids(&self) -> Vec<(String, u32)> {
        let drivers: Vec<_> = self.lock().drivers.iter()
            .map(|(id, d)| (id.clone(), d.driver.clone())).collect();
        drivers.into_iter().filter(|(_, driver)| driver.alive())
            .filter_map(|(id, driver)| Some((id, driver.pid()?))).collect()
    }

    /// Do not start a provider process just to mirror its conversation.
    pub fn loaded_ids(&self) -> Vec<String> {
        self.lock().logs.keys().cloned().collect()
    }

    pub fn cached(&self, sid: &str) -> Option<ChatState> {
        let log = self.lock().logs.get(sid)?.clone();
        let state = log.lock().ok()?.state();
        (state.ready && !state.busy).then_some(state)
    }

    fn codex_rollout(&self, s: &Session, id: &str) -> Option<PathBuf> {
        let home = (self.inner.host.opts)(s)
            .env
            .get("CODEX_HOME")
            .map_or_else(codex_home, PathBuf::from);
        codex_rollout(id, &home)
    }

    /// Read only a known Saturn chat. Never start, resume or attach a provider.
    pub fn snapshot(&self, s: &Session, include_saved: bool) -> Option<ChatState> {
        if !include_saved || self.lock().logs.contains_key(&s.id) {
            return self.cached(&s.id);
        }
        if s.driver == Some(ChatDriver::Provider) {
            let state=self.provider_history(s).state();
            // The chat may have started a new turn while reading the file.
            return if self.lock().logs.contains_key(&s.id) {self.cached(&s.id)}
            else {(!state.items.is_empty()).then_some(state)};
        }
        let r = s.ref_.as_deref()?;
        if r.is_empty()
            || !r
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return None;
        }
        let items = match s.driver {
            Some(ChatDriver::Claude) => {
                claude_history(&claude_transcript(r, &projects_dir())?, &s.cwd, None)
            }
            Some(ChatDriver::Codex) => codex_history(&self.codex_rollout(s, r)?),
            Some(ChatDriver::Pi) => {
                pi_history(&pi_session_file(r, &pi_sessions_dir())?, &s.cwd, None)
            }
            _ => return None,
        };
        // A live turn may have started while reading the file.
        if self.lock().logs.contains_key(&s.id) {
            return self.cached(&s.id);
        }
        let mut log = ChatLog::detached(&s.id);
        log.handoff = (self.inner.host.handoff)(&s.id);
        log.reset_history(items);
        Some(log.state())
    }

    /// The conversation so far. Claude's is read from its transcript; Codex, Pi and ACP agents have to be asked, so their process starts.
    pub fn state(&self, s: &Session) -> ChatState {
        let mut st = self.lock();
        let log = self.log_in(&mut st, &s.id);
        let ready = log.lock().map(|l| l.ready).unwrap_or(true);
        if !ready && !st.drivers.contains_key(&s.id) {
            if s.driver==Some(ChatDriver::Provider) {
                if let Ok(mut l)=log.lock(){
                    crate::provider::history::load(&self.inner.host.saved,s,&mut l);
                }
            } else if matches!(
                s.driver,
                Some(ChatDriver::Codex | ChatDriver::Pi | ChatDriver::Acp)
            ) && s.ref_.is_some()
            {
                let _ = self.start_in(&mut st, s);
            } else {
                let file = match (s.driver, s.ref_.as_deref()) {
                    (Some(ChatDriver::Claude), Some(r)) => claude_transcript(r, &projects_dir()),
                    _ => None,
                };
                let mut items = Vec::new();
                items.extend(
                    file.map(|f| claude_history(&f, &s.cwd, Some(&self.inner.host.images)))
                        .unwrap_or_default(),
                );
                if let Ok(mut l) = log.lock() {
                    l.reset_history(items);
                }
            }
        }
        drop(st);
        log.lock()
            .map(|l| l.state())
            .unwrap_or_else(|e| e.into_inner().state())
    }

    /// When a thread is replayed, only its history can tell us whether the
    /// context was already sent before the daemon restarted.
    pub async fn prepare_send(&self, s: &Session) -> anyhow::Result<()> {
        let log = self.log_in(&mut self.lock(), &s.id);
        let needs_history = log.lock().is_ok_and(|l| !l.ready && l.handoff.is_some());
        if needs_history {
            self.loaded(s).await?;
        }
        Ok(())
    }

    pub async fn loaded(&self, s: &Session) -> anyhow::Result<ChatState> {
        let state = self.state(s);
        if state.ready {
            return Ok(state);
        }
        let ready = self.lock().drivers.get(&s.id).map(|d| d.driver.ready());
        if let Some(ready) = ready {
            match tokio::time::timeout(Duration::from_secs(30), ready.wait()).await? {
                Some(Ok(_)) => return Ok(self.state(s)),
                Some(Err(e)) => anyhow::bail!("{e}"),
                None => {}
            }
        }
        anyhow::bail!("could not load chat history")
    }

    /// The chats that are working or waiting on someone, read without loading any conversation.
    pub fn statuses(&self) -> Vec<ChatStatus> {
        let logs: Vec<SharedLog> = self.lock().logs.values().cloned().collect();
        logs.iter()
            .filter_map(|l| {
                let l = l.lock().unwrap_or_else(|e| e.into_inner());
                (l.busy || !l.approvals.is_empty() || l.background() > 0).then(|| ChatStatus {
                    session_id: l.session_id().to_string(),
                    busy: l.busy,
                    approvals: l.approvals.clone(),
                    background: l.background(),
                })
            })
            .collect()
    }

    pub fn notice(&self, s: &Session, text: &str, tone: Tone) {
        self.state(s);
        let log = self.log_in(&mut self.lock(), &s.id);
        if let Ok(mut l) = log.lock() {
            l.notice(text, tone);
        }
    }

    pub fn send(&self, s: &Session, p: impl Into<Prompt>) -> anyhow::Result<()> {
        let mut p = p.into();
        let driver = {
            let mut st = self.lock();
            let d = self.start_in(&mut st, s)?;
            if let Ok(mut log) = self.log_in(&mut st, &s.id).lock() {
                log.prepare(&mut p.text);
            }
            st.used.insert(s.id.clone(), Instant::now());
            d
        };
        driver.send(p)
    }

    pub fn approve(&self, sid: &str, approval: &str, decision: ApprovalDecision) {
        let d = {
            let mut st = self.lock();
            st.used.insert(sid.to_string(), Instant::now());
            st.drivers.get(sid).map(|r| r.driver.clone())
        };
        if let Some(d) = d {
            d.approve(approval, decision);
        }
    }

    /// Answers an agent's questions; the answers to `secret` ones are masked wherever this chat shows them.
    pub fn answer(&self, sid: &str, approval: &str, answers: ChatAnswers, secret: &[String]) {
        let (d, log) = {
            let mut st = self.lock();
            st.used.insert(sid.to_string(), Instant::now());
            (
                st.drivers.get(sid).map(|r| r.driver.clone()),
                st.logs.get(sid).cloned(),
            )
        };
        if let Some(log) = log
            && let Ok(mut log) = log.lock()
        {
            for v in secret.iter().filter_map(|q| answers.get(q)).flatten() {
                log.hide(v);
            }
        }
        if let Some(d) = d {
            d.answer(approval, answers);
        }
    }

    pub async fn compact(&self, s: &Session) -> anyhow::Result<()> {
        let d = self.start_in(&mut self.lock(), s)?;
        d.ready()
            .wait()
            .await
            .ok_or_else(|| anyhow::anyhow!("Agent stopped"))?
            .map_err(anyhow::Error::msg)?;
        anyhow::ensure!(!self.busy(&s.id), "Wait for this turn to finish");
        d.compact()
    }

    pub fn interrupt(&self, sid: &str) {
        let d = self.lock().drivers.get(sid).map(|r| r.driver.clone());
        if let Some(d) = d {
            d.interrupt();
        }
    }

    pub fn set_suggestions(&self, sid: &str, enabled: bool) {
        let log = self.log_in(&mut self.lock(), sid);
        if let Ok(mut l) = log.lock() {
            l.set_suggestions(enabled);
        }
    }

    pub fn busy(&self, sid: &str) -> bool {
        let log = self.lock().logs.get(sid).cloned();
        log.and_then(|l| l.lock().ok().map(|l| l.busy))
            .unwrap_or(false)
    }

    fn background(&self, sid: &str) -> usize {
        let log = self.lock().logs.get(sid).cloned();
        log.and_then(|l| l.lock().ok().map(|l| l.background()))
            .unwrap_or(0)
    }

    /// Stops at once; the future resolves once the agent's process is gone, or after a few seconds if it does not go.
    pub fn stop(&self, sid: &str) -> impl Future<Output = ()> + Send + 'static {
        let (d, log) = {
            let mut st = self.lock();
            (
                st.drivers.remove(sid).map(|r| r.driver),
                st.logs.get(sid).cloned(),
            )
        };
        if let Some(d) = &d {
            d.stop();
        }
        if let Some(l) = log
            && let Ok(mut l) = l.lock()
        {
            l.set_busy(false);
            l.set_background(0);
        }
        let done = d.map(|d| d.done());
        async move {
            if let Some(done) = done {
                let _ = tokio::time::timeout(Duration::from_secs(3), done.wait()).await;
            }
        }
    }

    /// Stops the agent and drops the log, so the next look reloads it from the agent's own history.
    pub fn forget(&self, sid: &str) {
        drop(self.stop(sid));
        let mut st = self.lock();
        st.logs.remove(sid);
        st.used.remove(sid);
    }

    /// The conversation as text, from the loaded log or else from the agent's own files, so it works for terminal sessions too.
    pub fn text(&self, s: &Session) -> String {
        let log = self.lock().logs.get(&s.id).cloned();
        if let Some(t) = log.and_then(|l| l.lock().ok().filter(|l| l.ready).map(|l| l.text())) {
            return t;
        }
        if s.driver==Some(ChatDriver::Provider) {return self.provider_history(s).text();}
        let own = s.ref_.as_deref().and_then(|r| match s.driver {
            Some(ChatDriver::Claude) => claude_transcript(r, &projects_dir())
                .map(|f| claude_history(&f, &s.cwd, Some(&self.inner.host.images))),
            Some(ChatDriver::Codex) => self.codex_rollout(s, r).map(|f| codex_history(&f)),
            Some(ChatDriver::Pi) => pi_session_file(r, &pi_sessions_dir())
                .map(|f| pi_history(&f, &s.cwd, Some(&self.inner.host.images))),
            _ => None,
        });
        let mut items = self.saved(&s.id);
        items.extend(own.unwrap_or_default());
        let mut tmp = ChatLog::detached(&s.id);
        tmp.handoff = (self.inner.host.handoff)(&s.id);
        tmp.reset_history(items);
        tmp.text()
    }

    fn provider_history(&self,s:&Session)->ChatLog {
        let mut tmp=ChatLog::detached(&s.id);
        tmp.handoff=(self.inner.host.handoff)(&s.id);
        if tmp.handoff.is_none(){tmp.prefix=self.saved(&s.id);}
        crate::provider::history::load(&self.inner.host.saved,s,&mut tmp);
        tmp
    }

    fn saved(&self, sid: &str) -> Vec<ChatItem> {
        std::fs::read(self.inner.host.saved.join(format!("{sid}.json")))
            .ok()
            .and_then(|raw| serde_json::from_slice(&raw).ok())
            .unwrap_or_default()
    }

    /// Keeps a conversation the session's agent has no history of.
    pub fn save(&self, sid: &str, items: &[ChatItem]) -> anyhow::Result<()> {
        let dir = &self.inner.host.saved;
        std::fs::create_dir_all(dir)?;
        std::fs::write(dir.join(format!("{sid}.json")), serde_json::to_vec(items)?)?;
        Ok(())
    }

    fn reap(&self) {
        let now = Instant::now();
        let idle: Vec<String> = {
            let st = self.lock();
            st.drivers
                .keys()
                .filter(|sid| {
                    st.used
                        .get(*sid)
                        .is_none_or(|u| now.duration_since(*u) >= IDLE_STOP)
                })
                .cloned()
                .collect()
        };
        for sid in idle {
            // Stopping the agent would also stop what it left running in the background.
            if self.busy(&sid) || self.background(&sid) > 0 {
                continue;
            }
            let d = self.lock().drivers.remove(&sid);
            if let Some(r) = d {
                r.driver.stop();
            }
        }
    }

    pub fn shutdown(&self) {
        if let Some(r) = self.inner.reaper.lock().ok().and_then(|mut r| r.take()) {
            r.abort();
        }
        let drivers: Vec<Running> = self.lock().drivers.drain().map(|(_, r)| r).collect();
        for r in drivers {
            r.driver.stop();
        }
    }
}
