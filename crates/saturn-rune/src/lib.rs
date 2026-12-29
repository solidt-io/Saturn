//! Trusted personal scripts only. The worker isolates VM state and scheduling,
//! not process memory. Daemon callers exchange owned data and validated actions.
pub mod actions;
pub mod mcp;
pub mod editor;
mod file;
mod modules;
pub mod commands;
pub mod options;
pub use modules::{Modules, ProjectFile};
pub mod package;
pub mod provider;
mod script;
pub mod ui;
pub mod workflows;

pub use file::{ScriptChanges, ScriptFile};

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
    mpsc,
};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, ensure};
use script::Script;
use serde::{Deserialize, Serialize};
use tokio::sync::oneshot;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Command {
    pub id: String,
    pub label: String,
    pub keys: Option<String>,
    #[serde(default)]
    pub source: String,
}

#[derive(Default, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Status {
    pub enabled: bool,
    pub revision: u64,
    pub error: Option<String>,
    pub commands: Vec<Command>,
    pub mappings: Vec<options::Mapping>,
    pub options: Vec<options::OptionValue>,
    pub modules: Vec<String>,
    pub overrides: Vec<String>,
    pub messages: VecDeque<String>,
    pub dropped_events: u64,
}

#[derive(Clone, rune::ToValue)]
pub struct Invocation {
    pub session_id: String,
    pub tests: Vec<Test>,
}

#[derive(Clone, rune::ToValue)]
pub struct Test {
    pub id: String,
    pub session_id: String,
    pub name: String,
    pub status: String,
}

#[derive(Default, Clone, rune::ToValue)]
pub struct SessionSummary {
    pub id: String,
    pub title: String,
    pub branch: Option<String>,
    pub agent: Option<String>,
    pub model: Option<String>,
}

#[derive(Default, Clone)]
pub struct Context {
    pub session: SessionSummary,
    pub suites: Vec<String>,
    pub desktop: bool,
}

#[derive(Debug, PartialEq)]
pub enum Action {
    Message(String),
    RunTest(String),
    ShowResults,
    Sequence(Vec<Action>),
}

type Job = Box<dyn FnOnce(&mut Worker) + Send>;

pub struct Host {
    tx: mpsc::SyncSender<Job>,
    revision: Arc<AtomicU64>,
    dropped: Arc<AtomicU64>,
}

const POLL: Duration = Duration::from_millis(150);

impl Host {
    pub fn start(path: PathBuf, changed: impl Fn(u64) + Send + 'static) -> Result<Self> {
        let (tx, rx) = mpsc::sync_channel::<Job>(32);
        let host = Self {
            tx,
            revision: Arc::default(),
            dropped: Arc::default(),
        };
        let revision = host.revision.clone();
        let dropped = host.dropped.clone();
        std::thread::Builder::new()
            .name("saturn-rune".into())
            .spawn(move || {
                let mut worker = Worker {
                    file: ProjectFile::new(path),
                    defaults: Script::defaults(),
                    changed: Box::new(changed),
                    revision,
                    dropped,
                    script: Script::default(),
                    error: None,
                    messages: VecDeque::new(),
                };
                worker.refresh(true);
                let mut next = Instant::now() + POLL;
                loop {
                    if Instant::now() >= next {
                        worker.refresh(false);
                        next = Instant::now() + POLL;
                    }
                    match rx.recv_timeout(next.saturating_duration_since(Instant::now())) {
                        Ok(job) => job(&mut worker),
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        Err(mpsc::RecvTimeoutError::Timeout) => (),
                    }
                }
            })?;
        Ok(host)
    }

    async fn request<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Worker) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let (tx, rx) = oneshot::channel();
        self.tx
            .try_send(Box::new(move |worker| {
                if !tx.is_closed() {
                    let _ = tx.send(f(worker));
                }
            }))
            .map_err(|e| anyhow!("Rune worker unavailable: {e}"))?;
        tokio::time::timeout(Duration::from_secs(3), rx).await??
    }

    pub async fn status(&self) -> Result<Status> {
        self.request(|w| Ok(w.status())).await
    }

    pub async fn reload(&self) -> Result<Status> {
        self.request(|w| {
            ensure!(
                w.refresh(true),
                "init.rn changed during reload, retrying automatically"
            );
            Ok(w.status())
        })
        .await
    }

    pub async fn check(&self) -> Result<Status> {
        self.request(|w| {
            let checked = w.file.check(Script::compile)?.unwrap_or_default();
            Ok(checked.describe())
        }).await
    }

    pub async fn run(&self, id: String, revision: Option<u64>, ctx: Invocation) -> Result<Action> {
        self.invoke(id,revision,ctx,Context::default()).await
    }

    pub async fn invoke(&self,id:String,revision:Option<u64>,ctx:Invocation,details:Context) -> Result<Action> {
        ensure!(
            id.len() <= 96
                && ctx.tests.len() <= 50
                && details.suites.len() <= 256
                && details.suites.iter().all(|n| n.len() <= 256)
                && [Some(&details.session.title), details.session.branch.as_ref(),details.session.agent.as_ref(),details.session.model.as_ref()]
                    .into_iter().flatten().all(|s|s.len() <= 4096)
                && ctx.session_id.len() <= 256
                && ctx
                    .tests
                    .iter()
                    .all(|t| t.name.len() <= 256 && t.session_id == ctx.session_id),
            "Invalid command context"
        );
        let (generation, result) = self
            .request(move |w| {
                let current = w.revision.load(Ordering::Acquire);
                ensure!(
                    revision.is_none_or(|v| v == current),
                    "Rune commands changed, refresh and try again"
                );
                Ok((current, w.script.run(&w.defaults, &id, ctx, details)?))
            })
            .await?;
        ensure!(
            generation == self.revision.load(Ordering::Acquire),
            "Rune command changed during execution"
        );
        Ok(result)
    }

    pub fn finished(&self, test: Test) {
        let too_large = test.name.len() > 256 || test.session_id.len() > 256 || test.id.len() > 256;
        if too_large
            || self
                .tx
                .try_send(Box::new(move |w| w.finished(test)))
                .is_err()
        {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }
}

fn diagnostic(e: anyhow::Error) -> String {
    format!("{e:#}").chars().take(4096).collect()
}

struct Worker {
    file: ProjectFile,
    defaults: Script,
    changed: Box<dyn Fn(u64)>,
    revision: Arc<AtomicU64>,
    dropped: Arc<AtomicU64>,
    script: Script,
    error: Option<String>,
    messages: VecDeque<String>,
}

impl Worker {
    fn finished(&mut self, test: Test) {
        let message = match self.script.finished(test) {
            Ok(None) => return,
            Ok(Some(text)) => text,
            Err(e) => format!("test.finished: {}", diagnostic(e)),
        };
        if self.messages.len() == 32 {
            self.messages.pop_front();
        }
        self.messages.push_back(message);
        (self.changed)(self.revision.load(Ordering::Acquire));
    }

    fn status(&self) -> Status {
        Status {
            enabled: true,
            revision: self.revision.load(Ordering::Acquire),
            error: self.error.clone(),
            messages: self.messages.clone(),
            dropped_events: self.dropped.load(Ordering::Relaxed),
            ..self.script.describe()
        }
    }

    fn refresh(&mut self, force: bool) -> bool {
        let Some(candidate) = self.file.poll(force, Script::compile) else {
            return false;
        };
        match candidate {
            Ok(script) => {
                self.script = script.unwrap_or_default();
                self.error = None;
                self.revision.fetch_add(1, Ordering::Release);
            }
            Err(e) => self.error = Some(format!("init.rn: {}", diagnostic(e))),
        }
        (self.changed)(self.revision.load(Ordering::Acquire));
        true
    }
}
