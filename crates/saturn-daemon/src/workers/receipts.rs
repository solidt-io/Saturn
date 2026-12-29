//! Recover queue entries without repeating a launch. Match the exact previously
//! approved machine identity, project, driver and model before any remote lookup.
use super::{Core, R, Request, Workers, queue};
use anyhow::ensure;
use rusqlite::params;
use saturn_base::protocol::{SessionView, Task};

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Receipt {
    id: String,
    project_id: String,
    agent: Option<String>,
    model: Option<String>,
}
use serde_json::{Value, json};
use std::time::Duration;

impl Workers {
    pub(crate) async fn enqueue_workflow(
        &self,
        c: &Core,
        parent: &str,
        job: &str,
        prompt: String,
        machine: Option<String>,
        base: Option<String>,
    ) -> R<()> {
        let session = c.session(parent)?;
        ensure!(
            session.parent_id.is_none() && session.view == SessionView::Chat && !session.archived,
            "Select an active root chat"
        );
        let pools = self.pools.lock().await;
        let request: Request =
            serde_json::from_value(json!({"parent":parent,"prompt":prompt,"machine":machine}))?;
        queue::manage(
            c,
            "workers.enqueue",
            pools.get(parent),
            request,
            base,
            Some(job),
        )?;
        Ok(())
    }

    pub(super) async fn reconcile(&self, c: &Core, parent: &str, job: &str) -> R<Value> {
        let (machine, saved, known): (String, String, Option<String>) = c.store.conn().query_row(
            "select machine,scope,session from worker_queue where parent=?1 and job=?2
             and state in ('check','launched','direct')",
            [parent, job],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        let pools = self.pools.lock().await;
        let pool = pools
            .get(parent)
            .ok_or_else(|| anyhow::anyhow!("Restore the original worker access first"))?;
        ensure!(
            queue::scope(c, pool, Some(&machine))? == saved,
            "Restore the original worker target first"
        );
        let revision = pool.revision.clone();
        let (target, key) = pool
            .targets
            .iter()
            .find(|(t, _)| t.machine == machine)
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("Unknown worker target"))?;
        let client = c.relay.worker(&machine, &key)?;
        drop(pools);
        let id = if let Some(id) = known {
            id
        } else {
            let session = tokio::time::timeout(
                Duration::from_secs(10),
                client.call_as::<Receipt>("workers.lookup", json!({"dispatchId":job})),
            )
            .await??;
            ensure!(
                session.project_id == target.project_id
                    && session.agent.as_deref() == Some(&target.agent)
                    && session.model.as_deref().unwrap_or_default() == target.model,
                "Worker receipt mismatch"
            );
            session.id
        };
        let mut pools = self.pools.lock().await;
        let pool = pools
            .get_mut(parent)
            .filter(|pool| pool.revision == revision)
            .ok_or_else(|| anyhow::anyhow!("Access changed while reconciling"))?;
        ensure!(
            queue::scope(c, pool, Some(&machine))? == saved,
            "Worker identity changed"
        );
        let changed = c.store.conn().execute(
            "update worker_queue set state=case when state='direct' then 'direct' else 'launched' end,
             session=?1,revision=?2 where parent=?3 and job=?4 and state in ('check','launched','direct') and scope=?5",
            params![id, revision, parent, job, saved],
        )?;
        ensure!(changed == 1, "The worker job was removed");
        pool.jobs
            .insert(job.into(), (machine.clone(), key, id.clone()));
        Ok(json!({"job":job,"machine":machine,"session":id}))
    }

    pub(crate) async fn workflow_result(
        &self,
        c: &Core,
        parent: &str,
        job: &str,
    ) -> R<Option<Task>> {
        let (state, revision): (String, String) = c.store.conn().query_row(
            "select state,revision from worker_queue where parent=?1 and job=?2",
            [parent, job],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let pools = self.pools.lock().await;
        let pool = pools
            .get(parent)
            .ok_or_else(|| anyhow::anyhow!("Worker access revoked"))?;
        if state == "pending" {
            ensure!(
                pool.revision == revision,
                "Resume this job in the worker queue first"
            );
            return Ok(None);
        }
        if state == "launching" {
            return Ok(None);
        }
        let needs_lookup = state == "check" || !pool.jobs.contains_key(job);
        drop(pools);
        if needs_lookup {
            self.reconcile(c, parent, job).await?;
        }
        let reply = self
            .handle(c, "workers.result", json!({"parent":parent,"job":job}))
            .await?;
        Ok(Some(serde_json::from_value(reply["task"].clone())?))
    }
}
