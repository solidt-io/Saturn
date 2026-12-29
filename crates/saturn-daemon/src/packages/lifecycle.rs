use super::*;
use std::time::Duration;

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Operation {
    Install,
    Upgrade,
    Enable,
    Disable,
    Rollback,
    Pin,
    Unpin,
    Uninstall,
    Profile,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Change {
    op: Operation,
    #[serde(default)]
    id: String,
    profile: Option<Profile>,
    workspace: Option<String>,
    #[serde(default)]
    editable: bool,
    /// Reconnecting retained data is an explicit choice, independent of the
    /// package's public name.
    reconnect: Option<String>,
    #[serde(skip_serializing)]
    approval: Option<String>,
}

impl Packages {
    fn catalog(&self) -> Result<Value> {
        let state = self.current();
        let lock = &state.lock;
        let bundled=distribution::available()?;
        // Public view names are part of the compatibility map, even in
        // recovery where we do not compile or activate any optional provider.
        let mut views=BTreeSet::new();
        for release in &bundled { views.extend(release.release()?.manifest.views); }
        let mut packages = Vec::new();
        let mut diagnostics = Vec::new();
        for (id, p) in &lock.installed {
            let release = p.release.release()?;
            let enabled = state.generation.active.iter().any(|p|p.id()==id);
            let mut item = json!({"id":id, "manifest":release.manifest, "enabled":enabled,
                "installed":true, "identity":p.identity, "editable":p.editable,
                "requested":lock.enabled(id),"replacedBy":state.generation.replaced.get(id),"executable":p.executable,
                "pinned":p.pinned, "bundled":p.stamp.is_none(), "workspaces":p.workspaces,
                "checksum":release.checksum,"daemonChecksum":release.daemon_checksum(), "rollback":p.previous.is_some()});
            if let Some(stamp) = &p.stamp {
                match self.local(id) {
                    Ok((next, now)) if *stamp == now => {
                        if next.daemon_checksum() != release.daemon_checksum() {
                            item["candidate"] = json!(next.manifest);
                        }
                    }
                    Ok(_) => {
                        item["error"] = json!(
                            "The package directory was replaced. An independent installation is required."
                        )
                    }
                    Err(e) => item["error"] = json!(e.to_string()),
                }
            } else if let Some(candidate) = bundled.iter()
                .find(|r| r.id == *id && **r != p.release)
            {
                item["candidate"] = json!(candidate.release()?.manifest);
            }
            if let Some(problem) = state.problems.get(id) {
                item["error"] = json!(problem);
            }
            if let Some(commands) = state.generation.commands.get(id) {
                item["commands"] = Value::Array(
                    commands
                        .list()
                        .map(|(command, label)| json!({"id":command,"label":label}))
                        .collect(),
                );
            }
            packages.push(item);
        }
        let mut local = Vec::new();
        if !self.recovery {
            match package::entries(&self.root) {
                Err(e) => diagnostics.push(e.to_string()),
                Ok(ids) => {
                    for id in ids {
                        if lock.installed.contains_key(&id) {
                            continue;
                        }
                        match Directory::open(&self.root,&id).and_then(|d|if d.is_bar()? {Ok(None)}else{d.manifest().map(Some)}) {
                            Ok(Some(m)) if m.entry.daemon() || !m.aliases.is_empty() => {
                                local.push(json!({"id":id,"manifest":m,"installed":false,"enabled":false,"bundled":false}));
                            }
                            Ok(_) => (),
                            Err(e) => diagnostics.push(format!("{id}: {e:#}")),
                        }
                    }
                }
            }
        }
        packages.extend(local);
        Ok(
            json!({"revision":lock.revision,"profile":lock.profile,"recovery":self.recovery,
            "packages":packages,"bundledViews":views,"error":state.diagnostic(),"diagnostics":diagnostics,
            "retained":lock.receipts.iter().map(|(key,r)|json!({"identity":key,"id":r.id})).collect::<Vec<_>>(),
            "permissions":package::PERMISSIONS}),
        )
    }

    fn local(&self, id: &str) -> Result<(Release, String)> {
        let directory = Directory::open(&self.root, id)?;
        Ok((directory.snapshot()?.release()?, directory.stamp()?))
    }

    fn proposal(&self, lock: &Lock, request: &Change) -> Result<(Lock, Value)> {
        use Operation::*;
        let id = &request.id;
        let mut next = lock.clone();
        let mut digest = None;
        let mut stamp = None;
        if !matches!(request.op, Profile) {
            ensure!(package::id(id), "Expected a package ID");
        }
        match request.op {
            Profile => {
                next.profile = request.profile.clone().context("Expected a profile")?;
            }
            Install => {
                ensure!(
                    !next.installed.contains_key(id),
                    "Package already installed"
                );
                ensure!(
                    next.installed.len() < package::MAX_PACKAGES,
                    "Too many packages"
                );
                let (release, directory) = self.local(id)?;
                let manifest = &release.manifest;
                ensure!(
                    manifest.entry.daemon() || !manifest.aliases.is_empty(),
                    "Choose local UI packages in the desktop"
                );
                let identity = if let Some(identity) = &request.reconnect {
                    let receipt = next
                        .receipts
                        .remove(identity)
                        .context("No retained installation")?;
                    ensure!(
                        receipt.id == *id
                            && receipt.stamp == directory
                            && receipt.checksum == release.checksum,
                        "Retained installation does not match this package"
                    );
                    identity.clone()
                } else {
                    uuid::Uuid::new_v4().to_string()
                };
                stamp = Some(directory.clone());
                digest = Some(release.checksum.clone());
                next.installed.insert(
                    id.clone(),
                    super::Install {
                        executable:None,
                        identity,
                        stamp: Some(directory),
                        release: release.snapshot,
                        previous: None,
                        pinned: false,
                        editable: request.editable,
                        workspaces: Default::default(),
                    },
                );
                next.choices.insert(id.clone(), true);
            }
            Uninstall => {
                let install = next
                    .installed
                    .remove(id)
                    .context("Package is not installed")?;
                let directory = install
                    .stamp
                    .context("Disable a bundled package to omit it from your profile")?;
                next.receipts.insert(
                    install.identity,
                    Receipt {
                        id: id.clone(),
                        formats: install
                            .release
                            .release()?
                            .manifest
                            .databases
                            .into_iter()
                            .map(|db| (db.name, db.formats))
                            .collect(),
                        stamp: directory,
                        checksum: install.release.release()?.checksum,
                    },
                );
                next.choices.remove(id);
            }
            op => {
                let selected = next
                    .installed
                    .get_mut(id)
                    .context("Package is not installed")?;
                match op {
                    Upgrade => {
                        ensure!(!selected.pinned, "Unpin before upgrading");
                        let release = if let Some(original) = &selected.stamp {
                            let (release, directory) = self.local(id)?;
                            ensure!(
                                original == &directory,
                                "Package directory changed. Install separately."
                            );
                            stamp = Some(directory);
                            release
                        } else {
                            distribution::available()?
                                .into_iter()
                                .find(|r| r.id == *id)
                                .context("Package is no longer bundled")?
                                .release()?
                        };
                        digest = Some(release.checksum.clone());
                        if selected.release != release.snapshot {
                            selected.previous =
                                Some(std::mem::replace(&mut selected.release, release.snapshot));
                        }
                        selected.editable = request.editable;
                    }
                    Rollback => {
                        let previous = selected
                            .previous
                            .take()
                            .context("No previous version to restore")?;
                        selected.previous =
                            Some(std::mem::replace(&mut selected.release, previous));
                        selected.pinned = true;
                        selected.editable = false;
                    }
                    Pin => selected.pinned = true,
                    Unpin => selected.pinned = false,
                    Enable | Disable => {
                        next.choices.insert(id.clone(), matches!(op, Enable));
                    }
                    _ => unreachable!(),
                }
            }
        }
        if let Some(workspace) = &request.workspace {
            ensure!(
                matches!(request.op, Install | Enable | Upgrade),
                "Unexpected workspace"
            );
            next.installed
                .get_mut(id)
                .unwrap()
                .workspaces
                .insert(workspace.clone());
        }
        let manifest = next
            .installed
            .get(id)
            .or_else(|| lock.installed.get(id))
            .map(|p| p.release.release().map(|r| r.manifest))
            .transpose()?;
        if let Some(m)=manifest.as_ref() && let Some(spec)=&m.provider {
            ensure!(!request.editable,"A native provider requires a reviewed snapshot. Upgrade it to apply edits.");
            if matches!(request.op,Install|Upgrade|Rollback|Enable){
                next.installed.get_mut(id).unwrap().executable=Some(agents::program(&spec.program)?);
            }
        }
        let executable=next.installed.get(id).and_then(|i|i.executable.as_ref());
        let requested=next.installed.iter().filter(|(id,_)|next.enabled(id))
            .map(|(_,i)|i.release.release().map(|r|r.manifest)).collect::<Result<Vec<_>>>()?;
        let resolution=package::resolve(&requested)?;
        let authorized: Vec<_> = next
            .installed
            .iter()
            .filter(|(id, _)| resolution.active.contains(id))
            .map(|(id, p)| (id, &p.workspaces))
            .collect();
        let approval = package::digest(serde_json::to_vec(&(
            lock.revision,
            &lock.machine,
            request,
            &digest,
            &stamp,
            &authorized,
            &executable,
        ))?);
        let summary = json!({"revision":lock.revision,"approval":approval,"op":request.op,
            "id":id,"manifest":manifest,"profile":next.profile,"editable":request.editable,"executable":executable,"replaced":resolution.replaced,
            "checksum":digest,"workspace":request.workspace,"active":authorized});
        next.revision += 1;
        Ok((next, summary))
    }

    fn inspect(&self, id: &str) -> Result<Value> {
        let state = self.current();
        let release = if let Some(install) = state.lock.installed.get(id) {
            install.release.release()?
        } else {
            self.local(id)?.0
        };
        Ok(
            json!({"checksum":release.checksum,"manifest":release.manifest,"source":release.snapshot}),
        )
    }
}

impl Core {
    pub(crate) async fn handle_packages(
        self: Arc<Self>,
        method: &str,
        params: Value,
    ) -> Result<Value> {
        let method = method.to_string();
        tokio::task::spawn_blocking(move || {
            let packages = &self.packages;
            if method == "packages.list" {
                return packages.catalog();
            }
            ensure!(
                !packages.recovery,
                "Restart without --no-rune to manage packages"
            );
            if method == "packages.checkProvider" {
                let request: agents::Check=serde_json::from_value(params)?;
                ensure!(package::id(&request.id),"Expected a provider package ID");
                let state=packages.current();
                let (release,source)=match state.lock.installed.get(&request.id) {
                    Some(installed) if installed.stamp.is_none() => (installed.release.release()?,"bundled"),
                    _ => (packages.local(&request.id)?.0,"local")
                };
                return agents::check(&release,source,&request);
            }
            if method == "packages.inspect" {
                return packages.inspect(params["id"].as_str().context("Expected package ID")?);
            }
            let request: Change = serde_json::from_value(params)?;
            if let Some(workspace) = &request.workspace {
                ensure!(self.store.project(workspace).is_some(), "Unknown workspace");
            }
            let _guard = packages.serial.lock().unwrap_or_else(|e| e.into_inner());
            let state = packages.current();
            ensure!(
                state
                    .error
                    .as_ref()
                    .is_none_or(|e| !e.starts_with("Package recovery:")),
                "Repair the package lock before editing"
            );
            let (next, summary) = packages.proposal(&state.lock, &request)?;
            if next.enabled(&request.id) && summary["manifest"]["provider"].is_object()
                && matches!(request.op,Operation::Install|Operation::Enable|Operation::Upgrade|Operation::Rollback) {
                let cfg=saturn_base::config::load_config(&self.paths.config)?;
                ensure!(!cfg.agents.iter().any(|a|a.name==request.id) && !cfg.disabled_agents.contains(&request.id),
                    "The agent name {} is reserved or disabled in config.toml. Choose another package ID or change the agent configuration.",request.id);
            }
            if method == "packages.preview" {
                return Ok(summary);
            }
            ensure!(
                matches!(
                    method.as_str(),
                    "packages.apply" | "workflows.previewUpgrade"
                ) && request.approval.as_deref().is_some()
                    && request.approval.as_deref() == summary["approval"].as_str(),
                "The package, grant request or profile changed. Review a new preview."
            );
            if method == "workflows.previewUpgrade" {
                ensure!(
                    matches!(
                        request.op,
                        Operation::Upgrade
                            | Operation::Install
                            | Operation::Rollback
                            | Operation::Enable
                            | Operation::Disable
                            | Operation::Profile
                    ),
                    "Expected a package change affecting workflow registration"
                );
                // Only an explicitly authorized inspection may run registration
                // code. It cannot publish the staging generation or migrate data.
                let staged = Generation::build(&next)?;
                return Core::preview_workflow_upgrade(
                    &state.generation.resolved,
                    &staged.resolved,
                );
            }
            self.publish_packages(&state, next)?;
            Ok(summary)
        })
        .await?
    }

    fn publish_packages(&self, old: &State, next: Lock) -> Result<()> {
        let mut generation = Generation::build(&next)?;
        let revision = next.revision;
        Arc::get_mut(&mut generation.mcp)
            .context("MCP candidate is already shared")?
            .inherit(&old.generation.mcp, revision);
        let path = &self.packages.lock_path;
        let pending = path.with_extension("pending");
        distribution::write(&pending, &next)?;
        if let Err(e) =
            self.packages
                .storage
                .transition(&old.lock, &old.generation, &next, &generation)
        {
            fs::remove_file(pending)?;
            return Err(e);
        }
        fs::rename(&pending, path)?;
        fs::File::open(path.parent().unwrap())?.sync_all()?;
        let mut problems = old.problems.clone();
        problems.retain(|id, _| next.installed.contains_key(id) && next.enabled(id)
                && old.lock.installed.get(id) == next.installed.get(id));
        let state = State {
            lock: next,
            generation: Arc::new(generation),
            problems,
            error: None,
        };
        let error = state.diagnostic();
        self.packages.set(state);
        self.emit(
            "packages.changed",
            &json!({"revision":revision,"error":error}),
        );
        self.emit_workflow_catalog();
        self.emit_mcp(None);
        Ok(())
    }

    pub(crate) fn start_package_watch(self: &Arc<Self>) {
        if self.packages.recovery {
            return;
        }
        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            let mut samples = BTreeMap::new();
            loop {
                tokio::time::sleep(Duration::from_millis(250)).await;
                let Some(core) = weak.upgrade() else { return };
                if core.is_closed() {
                    return;
                }
                let state = core.packages.current();
                if !state
                    .lock
                    .installed
                    .iter()
                    .any(|(id, p)| eligible(&state.lock, id, p))
                {
                    samples.clear();
                    continue;
                }
                samples = tokio::task::spawn_blocking(move || {
                    core.reload_packages(&mut samples, false);
                    samples
                })
                .await
                .unwrap_or_default();
            }
        });
    }

    pub(crate) async fn refresh_workflow_packages(&self) -> Result<()> {
        if self.packages.recovery {
            return Ok(());
        }
        let core = self.arc();
        tokio::task::spawn_blocking(move || {
            let mut samples = BTreeMap::new();
            core.reload_packages(&mut samples, true);
            if !samples.is_empty() {
                std::thread::sleep(Duration::from_millis(150));
                core.reload_packages(&mut samples, true);
            }
        })
        .await?;
        Ok(())
    }

    fn reload_packages(
        &self,
        samples: &mut BTreeMap<String, (String, bool)>,
        workflows_only: bool,
    ) {
        let packages = &self.packages;
        let _guard = if workflows_only {
            packages.serial.lock().unwrap_or_else(|e| e.into_inner())
        } else {
            let Ok(guard) = packages.serial.try_lock() else {
                return;
            };
            guard
        };
        let state = packages.current();
        samples.retain(|id, _| {
            state
                .lock
                .installed
                .get(id)
                .is_some_and(|p| eligible(&state.lock, id, p))
        });
        for id in state.lock.installed.keys() {
            // Each activation can replace the generation. Never overwrite a
            // preceding edit or another provider's diagnostic with old state.
            let state = packages.current();
            let Some(p) = state.lock.installed.get(id) else { continue };
            if !eligible(&state.lock, id, p)
                || (workflows_only
                    && !state
                        .generation
                        .workflows
                        .iter()
                        .any(|workflow| &workflow.package == id))
            {
                continue;
            }
            let candidate = packages.local(id);
            let key = match &candidate {
                Ok((r, stamp)) => format!("{stamp}/{}", r.daemon_checksum()),
                Err(e) => format!("{e:#}"),
            };
            let stable = matches!(samples.get(id),Some((last,false)) if *last==key);
            if !stable {
                if samples.get(id).is_none_or(|(last, _)| *last != key) {
                    samples.insert(id.clone(), (key, false));
                }
                continue;
            }
            samples.insert(id.clone(), (key, true));
            let result = (|| -> Result<()> {
                let (r, stamp) = candidate?;
                ensure!(
                    p.stamp.as_ref() == Some(&stamp),
                    "The package directory was replaced"
                );
                let installed = p.release.release()?;
                if r.daemon_checksum()==installed.daemon_checksum() {
                    if state.problems.contains_key(id) {
                        let mut updated = (*state).clone();
                        updated.problems.remove(id);
                        let error = updated.diagnostic();
                        packages.set(updated);
                        self.emit("packages.changed", &json!({"revision":state.lock.revision,"error":error}));
                        self.emit_workflow_catalog();
                    }
                    return Ok(());
                }
                ensure!(
                    installed.editable_with(&r),
                    "Review changes to the manifest or migrations before updating"
                );
                let mut next = state.lock.clone();
                let target = next.installed.get_mut(id).unwrap();
                target.release = r.snapshot;
                next.revision += 1;
                self.publish_packages(&state, next)
            })();
            if let Err(e) = result {
                let message = format!("{e:#}").chars().take(4096).collect::<String>();
                let mut updated = (*state).clone();
                if updated.problems.get(id) == Some(&message) {continue;}
                updated.problems.insert(id.clone(), message);
                let error = updated.diagnostic();
                packages.set(updated);
                self.emit(
                    "packages.changed",
                    &json!({"revision":state.lock.revision,"error":error}),
                );
                self.emit_workflow_catalog();
                self.emit_mcp(None);
            }
        }
    }
}

fn eligible(lock: &Lock, id: &str, p: &Install) -> bool {
    p.editable && !p.pinned && p.stamp.is_some() && lock.enabled(id)
}
