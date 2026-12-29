//! Public owner RPC for the headless workflow service.
mod dispatch;
mod evidence;
mod ledger;
mod model;
mod runner;

use super::{Core, R, ok, p};
use anyhow::ensure;
use model::{Request, Status};
use saturn_rune::workflows::{Source, Workflow};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct RunId {
    run_id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Owner {
    session_id: String,
}

fn catalog_revision(catalog: &[Workflow]) -> R<u64> {
    // Stay exactly representable even in older JSON clients.
    let bytes = Sha256::digest(serde_json::to_vec(catalog)?);
    let mut id = [0; 8];
    id[2..].copy_from_slice(&bytes[..6]);
    Ok(u64::from_be_bytes(id))
}

impl Core {
    pub(crate) fn start_workflows(&self) {
        let ids = match ledger::open(self) {
            Ok(ids) => ids,
            Err(e) => {
                eprintln!("saturnd: workflow history unavailable: {e}");
                return;
            }
        };
        for id in ids {
            match ledger::get(self, &id) {
                Ok(run) => runner::schedule(self, run, true),
                Err(e) => eprintln!("saturnd: cannot read workflow {id}: {e}"),
            }
        }
    }

    pub(crate) fn emit_workflow_catalog(&self) {
        let (_, catalog, error) = self.workflow_catalog();
        if let Ok(revision) = catalog_revision(&catalog) {
            self.emit(
                "workflows.changed",
                &json!({"revision":revision,"error":error}),
            );
        }
    }

    pub(crate) fn preview_workflow_upgrade(before: &[Workflow], after: &[Workflow]) -> R<Value> {
        let ids = before
            .iter()
            .chain(after)
            .map(|w| w.id.as_str())
            .collect::<std::collections::BTreeSet<_>>();
        let names = |flow: Option<&Workflow>| {
            flow.into_iter()
                .flat_map(|w| &w.steps)
                .map(|s| s.id.clone())
                .collect::<Vec<_>>()
        };
        let mut changes = vec![];
        for id in ids {
            let from = before.iter().find(|f| f.id == id);
            let to = after.iter().find(|f| f.id == id);
            if from != to {
                changes.push(json!({"id":id,"before":names(from),"after":names(to)}));
            }
        }
        Ok(
            json!({"revision":catalog_revision(after)?, "workflows":after, "error":null, "changes":changes}),
        )
    }

    pub(super) async fn handle_workflows(&self, method: &str, params: Value) -> R<Value> {
        match method {
            "workers.dispatch" | "workers.lookup" => dispatch::remote(self, method, params),
            "workflows.list" | "workflows.reload" => {
                ensure!(
                    params.is_null() || params == json!({}),
                    "Unexpected workflow arguments"
                );
                if method == "workflows.reload" {
                    self.refresh_workflow_packages().await?;
                }
                let (_, catalog, error) = self.workflow_catalog();
                Ok(
                    json!({"revision":catalog_revision(&catalog)?,"workflows":catalog,"error":error}),
                )
            }
            "workflows.preview" | "workflows.run" => {
                let request: Request = p(params)?;
                if method == "workflows.run"
                    && let Some(existing) = ledger::prior(self, &request)?
                {
                    return ok(existing);
                }
                let (sources, catalog, _) = self.workflow_catalog();
                let revision = catalog_revision(&catalog)?;
                let workflow = catalog
                    .into_iter()
                    .find(|f| f.id == request.id)
                    .ok_or_else(|| anyhow::anyhow!("Unknown workflow {}", request.id))?;
                let run = self
                    .prepare_workflow(request, revision, workflow, sources)
                    .await?;
                if method == "workflows.preview" {
                    let mut value = ok(run)?;
                    // Preview allocates no durable effect or dispatch ID.
                    value.as_object_mut().unwrap().remove("runId");
                    value["status"] = json!("preview");
                    for step in value["steps"].as_array_mut().unwrap() {
                        step.as_object_mut().unwrap().remove("dispatchId");
                    }
                    return Ok(value);
                }
                ensure!(
                    catalog_revision(&self.workflow_catalog().1)? == revision,
                    "Workflow catalog changed during preparation"
                );
                if let Some(existing) = ledger::submit(self, &run)? {
                    return ok(existing);
                }
                let result = ok(&run)?;
                runner::schedule(self, run, false);
                Ok(result)
            }
            "workflows.runs" => {
                let Owner { session_id } = p(params)?;
                ledger::list(self, &session_id)
            }
            "workflows.get" | "workflows.cancel" | "workflows.resume" => {
                let RunId { run_id } = p(params)?;
                let mut run = ledger::get(self, &run_id)?;
                if method == "workflows.cancel"
                    && (run.status.runnable()
                        || matches!(run.status, Status::Paused | Status::Uncertain))
                {
                    // A chat already handed off to Rust keeps its approvals.
                    // Stopping the child requires its own explicit command.
                    run.transition(Status::Cancelled, None);
                    ledger::save(self, &mut run)?;
                    if let Some(step) = run.steps.get(run.index)
                        && matches!(step.target, model::Target::Worker { .. })
                    {
                        self.store.conn().execute("delete from worker_queue where job=?1 and parent=?2 and state='pending'",
                            [&step.dispatch_id, &run.request.session_id])?;
                    }
                } else if method == "workflows.resume" {
                    let status = match run.status {
                        Status::Paused => {
                            run.validate_next(self)?;
                            Status::Queued
                        }
                        // A missing acknowledgement permits observation only.
                        Status::Uncertain => Status::Running,
                        _ => anyhow::bail!("Only paused or uncertain workflows can resume"),
                    };
                    run.transition(status, None);
                    ledger::save(self, &mut run)?;
                    let result = ok(&run)?;
                    runner::schedule(self, run, false);
                    return Ok(result);
                }
                ok(run)
            }
            _ => anyhow::bail!("Unknown workflow method"),
        }
    }

    async fn prepare_workflow(
        &self,
        request: Request,
        revision: u64,
        workflow: Workflow,
        sources: Vec<Source>,
    ) -> R<model::Run> {
        let core = self.arc();
        let mut run = tokio::task::spawn_blocking(move || {
            model::Run::prepare(&core, request, revision, workflow, &sources)
        })
        .await??;
        if run.selection.is_some()
            && let Some(base) = &run.base
        {
            let patch = evidence::capture(&run.parent_cwd, base).await?;
            run.preview = model::digest(&(&run.preview, &patch.digest, &patch.head))?;
            run.evidence = Some(patch);
        }
        ensure!(
            run.request
                .preview_id
                .as_ref()
                .is_none_or(|expected| *expected == run.preview),
            "Workflow inputs or targets changed. Preview the current context first"
        );
        Ok(run)
    }
}
