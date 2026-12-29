use super::*;
use saturn_rune::actions::{Handler, Request};

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Invoke {
    id: String,
    command: String,
    revision: Option<u64>,
    workspace: Option<String>,
    session_id: Option<String>,
    #[serde(default)]
    args: Value,
}

impl Core {
    pub(crate) async fn run_package(self: Arc<Self>, params: Value) -> Result<Value> {
        self.invoke_package(params, false, None).await
    }

    pub(crate) async fn invoke_package(
        self: Arc<Self>,
        params: Value,
        readonly: bool,
        caller: Option<AgentCheck>,
    ) -> Result<Value> {
        let invoke: Invoke = serde_json::from_value(params)?;
        let state = self.packages.current();
        ensure!(
            invoke.revision.is_none_or(|r| state.lock.revision == r),
            "Package commands changed. Refresh first."
        );
        let generation = &state.generation;
        let provider = generation
            .active
            .iter()
            .find(|p| p.id() == invoke.id)
            .context("Package is disabled or not installed")?;
        let commands = generation
            .commands
            .get(&invoke.id)
            .context("This package has no published commands")?;
        let session = invoke
            .session_id
            .as_deref()
            .map(|sid| self.session(sid))
            .transpose()?;
        ensure!(
            session.as_ref().is_none_or(|s| !s.archived),
            "Session is archived"
        );
        let project = session
            .as_ref()
            .map(|s| s.project_id.clone())
            .or(invoke.workspace.clone());
        if let Some(pid) = &project {
            ensure!(
                invoke.workspace.as_ref().is_none_or(|w| pid == w),
                "Session belongs to another workspace"
            );
            self.project(pid)?;
        }
        let summary = if provider.release.manifest.can("sessions.read") {
            session.as_ref().map(|s|json!({"id":s.id,"title":s.title,"agent":s.agent,"branch":s.branch,"model":s.model}))
        } else {
            None
        };
        let ctx = json!({"args":invoke.args,"session":summary,"workspace":project});
        let _slot = self
            .packages
            .capacity
            .clone()
            .try_acquire_owned()
            .context("Package command queue is full")?;
        let generation = generation.clone();
        let host: Handler = Arc::new(move |request| {
            let core = self.clone();
            let id = invoke.id.clone();
            let selected = project.clone();
            let expected = generation.clone();
            let sid = invoke.session_id.clone();
            let caller = caller.clone();
            Box::pin(async move {
                match request {
                    Request::Transaction {
                        database,
                        statements,
                    } => {
                        if let Some(check) = &caller {
                            check(&core, None)?;
                        }
                        let statements = serde_json::from_value::<
                            Vec<saturn_plugin_store::Statement>,
                        >(statements)?;
                        let notify=core.clone();
                        let source=json!({"id":id,"workspace":selected,"database":database});
                        let handle = tokio::task::spawn_blocking(move || {
                            core.packages.active_database(
                                &expected,
                                &id,
                                selected.as_deref(),
                                &database,
                            )
                        })
                        .await??;
                        if readonly {return Ok(json!(handle.read(statements).await?));}
                        let result=handle.run(statements).await?;
                        // Other windows subscribe to database invalidations. Only the
                        // package's read-only selector can turn this into rows.
                        if result.iter().any(|out|out.changes!=0) {notify.emit("storage.changed",&source);}
                        Ok(json!(result))
                    }
                    Request::Invoke { action, args } => {
                        ensure!(!readonly,"Read-only view selectors cannot invoke actions");
                        if let Some(check) = &caller {
                            check(&core, Some((&action, &args)))?;
                        }
                        let current = core.packages.current();
                        ensure!(
                            Arc::ptr_eq(&current.generation, &expected),
                            "Package was reloaded or disabled"
                        );
                        let provider = expected
                            .active
                            .iter()
                            .find(|p| p.id() == id)
                            .context("Package disabled")?;
                        let m = &provider.release.manifest;
                        match action.as_str() {
                            "tests.run" => {
                                ensure!(m.can("tests.run"), "No tests.run grant");
                                let id =
                                    sid.as_deref().context("Choose a session to run a test")?;
                                let session = core.session(id)?;
                                ensure!(
                                    !session.archived
                                        && selected.as_ref() == Some(&session.project_id),
                                    "Session changed"
                                );
                                let run = core.run_tests(
                                    id,
                                    args["name"].as_str().context("Expected a test name")?,
                                )?;
                                Ok(json!({"runId":run.id,"name":run.name}))
                            }
                            _ => core.invoke_provider(provider, &action, args).await,
                        }
                    }
                }
            })
        });
        commands.run(&invoke.command, ctx, host).await
    }
}
