//! Only the owning host turns identities and selected projects into store keys.
use super::*;
use saturn_plugin_store::{Deletion, GRANT, Migration, Storage, StoreKey};
use saturn_rune::package::Scope;

pub(super) struct Service {
    root: PathBuf,
    storage: Mutex<Option<Storage>>,
}

impl Provider {
    fn store_key(&self, machine: &str, workspace: Option<&str>, name: &str) -> Result<StoreKey> {
        let manifest = &self.release.manifest;
        ensure!(manifest.can(GRANT), "Storage permission denied");
        let db = manifest
            .databases
            .iter()
            .find(|db| db.name == name)
            .context("Unknown logical database")?;
        let workspace = match db.scope {
            Scope::Workspace => {
                let workspace = workspace.context("Select a workspace")?;
                ensure!(
                    self.workspaces.contains(workspace),
                    "No storage grant in this workspace"
                );
                workspace.to_owned()
            }
            Scope::Machine => "@machine".into(),
            Scope::Device => anyhow::bail!("Device-only storage is local to the client"),
        };
        Ok(StoreKey {
            plugin: self.id().into(),
            identity: self.identity.clone(),
            machine: machine.into(),
            workspace,
            name: name.into(),
        })
    }

    fn schemas(&self, machine: &str) -> Result<Vec<(StoreKey, Vec<Migration>)>> {
        let mut set = Vec::new();
        for database in &self.release.manifest.databases {
            let targets = match database.scope {
                Scope::Device => continue,
                Scope::Machine => vec![None],
                Scope::Workspace => {
                    ensure!(
                        !self.workspaces.is_empty(),
                        "Choose a workspace for {}",
                        database.name
                    );
                    self.workspaces.iter().map(|w| Some(w.as_str())).collect()
                }
            };
            for workspace in targets {
                let key = self.store_key(machine, workspace, &database.name)?;
                let migrations = database
                    .migrations
                    .iter()
                    .enumerate()
                    .map(|(i, f)| {
                        Ok(Migration {
                            version: i as u32 + 1,
                            sql: self.release.file(f)?.into(),
                        })
                    })
                    .collect::<Result<Vec<_>>>()?;
                set.push((key, migrations));
            }
        }
        Ok(set)
    }
}

impl Service {
    pub(super) fn new(root: PathBuf) -> Self {
        Self {
            root,
            storage: Mutex::new(None),
        }
    }

    pub(super) fn get(&self) -> Result<Storage> {
        let mut guard = self.storage.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(storage) = &*guard {
            return Ok(storage.clone());
        }
        let storage = Storage::open(&self.root)?;
        *guard = Some(storage.clone());
        Ok(storage)
    }

    pub(super) fn recover(&self) -> Result<()> {
        if self.root.try_exists()? {
            self.get()?.retry_pending()?;
        }
        Ok(())
    }

    /// The package journal is durable before this call. Repeating it after
    /// power loss reuses the already published store generation.
    pub(super) fn transition(
        &self,
        old: &Lock,
        before: &Generation,
        next: &Lock,
        after: &Generation,
    ) -> Result<()> {
        let mut activate = Vec::new();
        let mut keep = BTreeSet::new();
        let mut disabled = BTreeSet::new();
        let mut uninstalled = BTreeSet::new();
        for provider in &after.active {
            if provider.release.manifest.databases.is_empty() {
                continue;
            }
            let schemas = provider.schemas(&next.machine)?;
            for (key, _) in &schemas {
                keep.insert((
                    key.identity.clone(),
                    key.workspace.clone(),
                    key.name.clone(),
                ));
            }
            if before.active.iter().any(|old| {
                old.identity == provider.identity
                    && old.release.manifest.databases == provider.release.manifest.databases
                    && old.workspaces == provider.workspaces
                    && old.release.editable_with(&provider.release)
            }) {
                continue;
            }
            activate.extend(schemas);
        }
        for (id, p) in &old.installed {
            if !next.installed.contains_key(id) {
                uninstalled.insert(p.identity.clone());
            } else if before
                .active
                .iter()
                .any(|old| old.identity == p.identity && !old.release.manifest.databases.is_empty())
            {
                disabled.insert(p.identity.clone());
            }
        }
        if activate.is_empty()
            && (!self.root.try_exists()? || (uninstalled.is_empty() && disabled.is_empty()))
        {
            return Ok(());
        }
        let storage = self.get()?;
        let stores = storage.list()?;
        let mut retain = Vec::new();
        let mut remove = Vec::new();
        for s in &stores {
            if s.machine != next.machine {
                continue;
            }
            if keep.contains(&(s.identity.clone(), s.workspace.clone(), s.name.clone())) {
                continue;
            }
            if uninstalled.contains(&s.identity) && s.state != "uninstalled" {
                remove.push(s.id.as_str());
            }
            if disabled.contains(&s.identity) && s.state == "active" {
                retain.push(s.id.as_str());
            }
        }
        if !activate.is_empty() || !retain.is_empty() || !remove.is_empty() {
            storage.transition(&activate, &retain, &remove, true)?;
        }
        Ok(())
    }
}

impl Core {
    pub(crate) async fn handle_storage(
        self: Arc<Self>,
        method: &str,
        params: Value,
    ) -> Result<Value> {
        let method = method.to_string();
        tokio::task::spawn_blocking(move || {
            let packages = &self.packages;
            let _guard = packages.serial.lock().unwrap_or_else(|e| e.into_inner());
            if method == "storage.list" && !packages.storage.root.try_exists()? {
                return Ok(json!([]));
            }
            let storage = packages.storage.get()?;
            let id = || params["id"].as_str().context("Expected a managed store ID");
            let backup = params["backupId"].as_str();
            let response = match method.as_str() {
                "storage.list" => return self.managed_stores(&storage),
                "storage.export" | "storage.previewImport" | "storage.import" => {
                    self.transfer_records(&storage, &method, params)?
                }

                "storage.backup" => json!(storage.backup(id()?)?),
                "storage.restore" => {
                    let id = id()?;
                    let info = storage
                        .list()?
                        .into_iter()
                        .find(|s| s.id == id)
                        .context("Unknown store")?;
                    ensure!(
                        info.state != "active",
                        "Disable the package before restoring its data"
                    );
                    ensure!(
                        params["revision"].as_u64() == Some(info.revision),
                        "The store changed. Inspect it again."
                    );
                    storage.restore_if_current(
                        id,
                        backup.context("Expected backup ID")?,
                        info.revision,
                    )?;
                    json!({"restored":id})
                }
                "storage.previewDelete" => {
                    let preview = if let Some(backup) = backup {
                        storage.preview_delete_backup(id()?, backup)?
                    } else {
                        storage.preview_delete(id()?)?
                    };
                    return Ok(json!(preview));
                }
                "storage.delete" => {
                    let approved: Deletion =
                        serde_json::from_value(params["confirmation"].clone())?;
                    ensure!(
                        approved.backup_id.is_some() || approved.store.state != "active",
                        "Disable the package before deleting its data"
                    );
                    storage.delete(&approved)?;
                    json!({"removed":approved.store.id,"backupId":approved.backup_id})
                }
                _ => anyhow::bail!("Unknown storage method"),
            };
            self.emit("storage.changed", &json!({}));
            Ok(response)
        })
        .await?
    }
}

impl Packages {
    pub(super) fn active_database(
        &self,
        current: &Arc<Generation>,
        id: &str,
        workspace: Option<&str>,
        database: &str,
    ) -> Result<saturn_plugin_store::Database> {
        let _guard = self.serial.lock().unwrap_or_else(|e| e.into_inner());
        let state = self.current();
        ensure!(
            Arc::ptr_eq(&state.generation, current),
            "This package generation is no longer active"
        );
        let provider = state
            .generation
            .active
            .iter()
            .find(|p| p.id() == id)
            .context("Package disabled")?;
        let key = provider.store_key(&state.lock.machine, workspace, database)?;
        Ok(self
            .storage
            .get()?
            .active(&key, provider.release.manifest.can(GRANT))?)
    }
}
