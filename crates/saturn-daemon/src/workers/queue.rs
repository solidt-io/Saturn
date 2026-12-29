//! SQLite outbox. Only a live, owner-approved grant permits dispatch.
//! A committed claim is never automatically retried, even after a crash.
use super::{Core, Pool, R, Request};
use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;

pub(super) fn scope(c: &Core, pool: &Pool, machine: Option<&str>) -> R<String> {
    for (t, key) in &pool.targets {
        if machine.is_none_or(|m| m == t.machine) {
            anyhow::ensure!(
                c.relay.key(&t.machine)? == *key,
                "Machine identity changed. Review access first."
            );
        }
    }
    let targets: std::collections::BTreeMap<_, _> = pool
        .targets
        .iter()
        .filter(|(t, _)| machine.is_none_or(|m| m == t.machine))
        .map(|(t, key)| (&t.machine, (key, &t.project_id, &t.agent, &t.model)))
        .collect();
    anyhow::ensure!(!targets.is_empty(), "No matching approved workers");
    Ok(serde_json::to_string(&targets)?)
}

pub(super) fn manage(
    c: &Core,
    method: &str,
    pool: Option<&Pool>,
    a: Request,
    base: Option<String>,
    reserved_job: Option<&str>,
) -> R<Value> {
    let revision = pool.map(|p| p.revision.as_str()).unwrap_or("");
    match method {
        "workers.queue" | "workers.pending" => {
            let owner = method == "workers.queue";
            let db = c.store.conn();
            let mut query = db.prepare(
                "select job, created, machine, state, session, prompt, revision, scope, base_commit
                 from worker_queue where parent=?1 and state!='direct' and (?2 or revision=?3)
                 order by created, rowid",
            )?;
            let rows = query.query_map(params![a.parent,owner,revision], |r| {
                let mut state: String = r.get(3)?;
                if state == "pending" && r.get::<_,String>(6)? != revision {
                    state = "paused".into();
                }
                let mut item = json!({
                    "base": r.get::<_,Option<String>>(8)?,
                    "job": r.get::<_,String>(0)?,
                    "created": r.get::<_,i64>(1)?,
                    "machine": r.get::<_,Option<String>>(2)?,
                    "state": state,
                    "session": r.get::<_,Option<String>>(4)?
                });
                if owner {
                    item["prompt"] = json!(r.get::<_,String>(5)?);
                    if state == "paused" {
                        // Only the owner sees the old routing details. Do not return relay fingerprints.
                        type Saved = std::collections::BTreeMap<String, [String;4]>;
                        let saved: Saved = serde_json::from_str(&r.get::<_,String>(7)?).unwrap_or_default();
                        item["previous"] = json!(saved.into_iter().map(|(machine,[_,project,agent,model])| {
                            json!({"machine":machine,"projectId":project,"agent":agent,"model":model})
                        }).collect::<Vec<_>>());
                    }
                }
                Ok(item)
            })?.collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(json!(rows))
        }
        "workers.enqueue" => {
            let prompt = a.prompt.unwrap_or_default();
            anyhow::ensure!(
                !prompt.trim().is_empty() && prompt.len() <= 65536,
                "Provide a brief up to 64 KiB"
            );
            let scope = scope(
                c,
                pool.ok_or_else(|| anyhow::anyhow!("No worker access"))?,
                a.machine.as_deref(),
            )?;
            let job = reserved_job
                .map(str::to_owned)
                .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
            let changed = c.store.conn().execute("insert into worker_queue(job,parent,created,revision,prompt,machine,state,scope,base_commit)
                select ?1,?2,?3,?4,?5,?6,'pending',?7,?8 where (select count(*) from worker_queue where parent=?2 and state='pending') < 100",
                params![job,a.parent,crate::util::now(),revision,prompt,a.machine,scope,base])?;
            anyhow::ensure!(changed == 1, "Queue full (100 pending jobs per chat)");
            Ok(json!({"job":job,"base":base}))
        }
        "workers.dismiss" | "workers.cancel" => {
            let changed = c.store.conn().execute(
                "delete from worker_queue where job=?1 and parent=?2 and ((?3 and state in ('check','launched','direct')) or (not ?3 and state='pending'))",
                params![a.job, a.parent,method=="workers.dismiss"],
            )?;
            anyhow::ensure!(changed == 1, "Job missing or already launching");
            Ok(json!(true))
        }
        "workers.resume" => {
            let (machine,original):(Option<String>,String) = c.store.conn().query_row(
                "select machine,scope from worker_queue where job=?1 and parent=?2 and state='pending'",
                params![a.job,a.parent], |r|Ok((r.get(0)?,r.get(1)?)),
            )?;
            let current = scope(
                c,
                pool.ok_or_else(|| anyhow::anyhow!("Save worker access first"))?,
                machine.as_deref(),
            )?;
            anyhow::ensure!(
                current == original,
                "Restore the original machines, projects, agents and models before resuming"
            );
            c.store.conn().execute("update worker_queue set revision=?1 where job=?2 and parent=?3 and state='pending'",params![revision,a.job,a.parent])?;
            Ok(json!(true))
        }
        _ => anyhow::bail!("Unknown queue action"),
    }
}

pub(super) fn claim(c: &Core, parent: &str, job: &str, pool: &Pool, machine: &str) -> R<()> {
    // A selected target is enough for the owner to safely reconnect later.
    // Prompt text still disappears as soon as the claim becomes durable.
    let target = scope(c, pool, Some(machine))?;
    c.check_workflow_worker(parent, job)?;
    let n = c.store.conn().execute(
        "update worker_queue set state='launching',machine=?1,prompt='',scope=?5
         where parent=?2 and job=?3 and state='pending' and revision=?4",
        params![machine, parent, job, pool.revision, target],
    )?;
    anyhow::ensure!(n == 1, "Job no longer pending");
    Ok(())
}

/// Direct calls also need a durable claim before sending their first byte.
/// Successful direct launches stay out of the pending queue.
pub(super) fn claim_direct(
    c: &Core,
    parent: &str,
    pool: &Pool,
    machine: &str,
    base: Option<&str>,
    receipt: Option<&str>,
) -> R<String> {
    let dispatch = receipt
        .map(str::to_owned)
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let target = scope(c, pool, Some(machine))?;
    c.store.conn().execute(
        "insert into worker_queue(job,parent,created,revision,prompt,machine,state,scope,base_commit)
         values (?1,?2,?3,?4,'',?5,'launching',?6,?7)",
        params![dispatch,parent,crate::util::now(),pool.revision,machine,target,base])?;
    Ok(dispatch)
}

pub(super) fn finish(c: &Core, job: &str, session: Option<&str>, direct: bool) -> R<()> {
    c.store.conn().execute(
        "update worker_queue set state=?1, session=?2 where job=?3 and state='launching'",
        params![
            match session {
                None => "check",
                Some(_) if direct => "direct",
                Some(_) => "launched",
            },
            session,
            job
        ],
    )?;
    Ok(())
}

fn next(
    c: &Core,
    parent: &str,
    revision: &str,
    after: i64,
) -> R<Option<(i64, String, Option<String>, String, Option<String>)>> {
    Ok(c.store
        .conn()
        .query_row(
            "select rowid,job,machine,prompt,base_commit from worker_queue
         where parent=?1 and revision=?2 and state='pending' and rowid>?3 order by rowid limit 1",
            params![parent, revision, after],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .optional()?)
}

pub(crate) fn start_queue(core: &Arc<Core>) -> R<()> {
    core.store.conn().execute_batch(
        "create table if not exists worker_receipts (
            dispatch text primary key, fingerprint text not null, session text not null
        )",
    )?;
    core.store.conn().execute(
        "update worker_queue set state='check' where state='launching'",
        [],
    )?;
    let weak = Arc::downgrade(core);
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            let Some(c) = weak.upgrade() else { return };
            if c.is_closed() {
                return;
            }
            let grants: Vec<_> = c
                .workers
                .pools
                .lock()
                .await
                .iter()
                .filter(|(_, p)| !p.targets.is_empty())
                .map(|(parent, p)| (parent.clone(), p.revision.clone()))
                .collect();
            for (parent, revision) in grants {
                if !c.session(&parent).is_ok_and(|s| {
                    !s.archived && s.parent_id.is_none() && s.view == super::SessionView::Chat
                }) {
                    continue;
                }
                let mut after = 0;
                let mut blocked = std::collections::BTreeSet::new();
                while let Ok(Some((row, job, machine, prompt, base))) =
                    next(&c, &parent, &revision, after)
                {
                    after = row;
                    if blocked.contains(&(machine.clone(), base.clone())) {
                        continue;
                    }
                    if c.is_closed() {
                        return;
                    }
                    if c.workers
                        .launch_job(
                            &c,
                            &parent,
                            machine.as_deref(),
                            &revision,
                            &prompt,
                            base.as_deref(),
                            0,
                            super::Origin::Queue(&job),
                        )
                        .await
                        .is_err()
                    {
                        blocked.insert((machine, base));
                    }
                }
            }
        }
    });
    Ok(())
}
