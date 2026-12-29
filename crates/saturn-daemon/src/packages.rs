//! Daemon-owned Rune distribution. Only the user's local installation
//! directory and the shipped distribution are candidates for activation.
use crate::core::Core;
use anyhow::{Context, Result, ensure};
use saturn_base::paths::Paths;
use saturn_rune::{
    package::{self, Directory, Release, Snapshot},
    workflows::{self, Source},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, RwLock},
};

mod agents;
mod commands;
mod distribution;
mod lifecycle;
mod mcp;
pub(crate) use mcp::AgentCheck;
mod routes;
mod storage;
mod transfer;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Profile {
    #[default]
    Standard,
    Minimal,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Install {
    #[serde(default,skip_serializing_if="Option::is_none")]
    executable:Option<PathBuf>,
    identity: String,
    stamp: Option<String>,
    release: Snapshot,
    #[serde(default)]
    previous: Option<Snapshot>,
    #[serde(default)]
    pinned: bool,
    #[serde(default)]
    editable: bool,
    #[serde(default)]
    workspaces: BTreeSet<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Lock {
    api: u32,
    machine: String,
    profile: Profile,
    revision: u64,
    /// Explicit choices survive profile changes and distribution updates.
    choices: BTreeMap<String, bool>,
    installed: BTreeMap<String, Install>,
    #[serde(default)]
    receipts: BTreeMap<String, Receipt>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    id: String,
    #[serde(default)]
    formats: BTreeMap<String, Vec<package::Portable>>,
    stamp: String,
    checksum: String,
}

impl Lock {
    fn fresh(profile: Profile) -> Self {
        Self {
            api: 1,
            machine: uuid::Uuid::new_v4().to_string(),
            profile,
            revision: 1,
            choices: Default::default(),
            installed: Default::default(),
            receipts: Default::default(),
        }
    }

    fn enabled(&self, id: &str) -> bool {
        self.choices
            .get(id)
            .copied()
            .unwrap_or(self.profile == Profile::Standard)
    }
}

#[derive(Default)]
struct Generation {
    agents:BTreeMap<String,Arc<saturn_chat::provider::Provider>>,
    replaced:BTreeMap<String,String>,
    mcp: Arc<saturn_rune::mcp::Registry>,
    active: Vec<Provider>,
    routes: BTreeMap<String, routes::Route>,
    commands: BTreeMap<String, Arc<saturn_rune::actions::Commands>>,
    workflows: Vec<Source>,
    resolved: Vec<workflows::Workflow>,
}

#[derive(Clone)]
struct Provider {
    identity: String,
    release: Release,
    workspaces: BTreeSet<String>,
}

impl Provider {
    fn id(&self) -> &str {
        &self.release.manifest.id
    }
    fn workflow(&self) -> Result<Option<Source>> {
        let m = &self.release.manifest;
        let Some(file) = &m.entry.workflows else {
            return Ok(None);
        };
        Ok(Some(Source {
            package: m.id.clone(),
            identity: self.identity.clone(),
            version: m.version.clone(),
            file: file.clone(),
            code: self.release.file(file)?.into(),
            grants: m.grants.clone(),
        }))
    }
}

impl Generation {
    fn build(lock: &Lock) -> Result<Self> {
        let mut providers = BTreeMap::new();
        let mut identities = BTreeSet::new();
        for (id, install) in &lock.installed {
            ensure!(
                install.release.id == *id && identities.insert(&install.identity),
                "Invalid installation identity"
            );
            if !lock.enabled(id) {
                continue;
            }
            let release = install.release.release()?;
            providers.insert(
                id.clone(),
                Provider {
                    identity: install.identity.clone(),
                    release,
                    workspaces: install.workspaces.clone(),
                },
            );
        }
        let resolution = package::resolve(providers.values().map(|p| &p.release.manifest))?;
        let mut agents=BTreeMap::new();
        let mut active = Vec::new();
        let mut commands = BTreeMap::new();
        let mut workflows = Vec::new();
        for id in resolution.active {
            let item = providers.remove(&id).unwrap();
            if let Some(agent)=agents::compile(&item.release,&lock.installed[&id])?{
                agents.insert(id.clone(),Arc::new(agent));
            }
            if let Some(source) = item.workflow()? {
                workflows.push(source);
            }
            if let Some(file) = &item.release.manifest.entry.actions {
                let set = saturn_rune::actions::Commands::compile(file, item.release.file(file)?)
                    .with_context(|| format!("{} · {file}", item.id()))?;
                commands.insert(item.id().to_owned(), Arc::new(set));
            }
            active.push(item);
        }
        let resolved = workflows::compose(&workflows)?;
        let mut generation = Self {
            agents,
            replaced:resolution.replaced,
            mcp: mcp::compile(&active, &commands)?,
            active,
            routes: Default::default(),
            workflows,
            commands,
            resolved,
        };
        routes::resolve(&mut generation)?;
        Ok(generation)
    }
}

pub(crate) struct Packages {
    root: PathBuf,
    lock_path: PathBuf,
    recovery: bool,
    serial: Mutex<()>,
    storage: storage::Service,
    capacity: Arc<tokio::sync::Semaphore>,
    state: RwLock<Arc<State>>,
}

#[derive(Clone)]
struct State {
    lock: Lock,
    generation: Arc<Generation>,
    error: Option<String>,
    problems: BTreeMap<String, String>,
}

impl State {
    fn diagnostic(&self) -> Option<String> {
        let messages = self.error.iter().cloned()
            .chain(self.problems.iter().map(|(id, reason)| format!("{id}: {reason}")))
            .collect::<Vec<_>>().join("\n");
        (!messages.is_empty()).then_some(messages)
    }
}

impl Packages {
    pub(crate) fn accepts_providers(&self) -> bool { !self.recovery }

    pub(crate) fn open(paths: &Paths, recovery: bool) -> Self {
        let lock_path = paths.state.join("rune/daemon-packages.json");
        let root = paths.config.join("extensions");
        let empty = |error| State {
            lock: Lock::fresh(Profile::Minimal),
            generation: Arc::default(),
            problems: Default::default(),
            error,
        };
        let storage = storage::Service::new(paths.data.join("rune-stores"));
        let state = if recovery {
            empty(None)
        } else {
            distribution::load(&lock_path, &paths.config, &storage)
                .unwrap_or_else(|e| empty(Some(format!("Package recovery: {e:#}"))))
        };
        Self {
            root,
            lock_path,
            recovery,
            serial: Mutex::new(()),
            storage,
            capacity: Arc::new(tokio::sync::Semaphore::new(8)),
            state: RwLock::new(Arc::new(state)),
        }
    }

    fn current(&self) -> Arc<State> {
        self.state.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn set(&self, state: State) {
        *self.state.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(state);
    }
}

impl Core {
    pub(crate) fn workflow_catalog(
        &self,
    ) -> (Vec<Source>, Vec<workflows::Workflow>, Option<String>) {
        let state = self.packages.current();
        (
            state.generation.workflows.clone(),
            state.generation.resolved.clone(),
            state.diagnostic(),
        )
    }

    pub(crate) fn workflow_sources(&self) -> Result<Vec<Source>> {
        Ok(self.packages.current().generation.workflows.clone())
    }
}
