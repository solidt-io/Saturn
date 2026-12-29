//! One row is both the run snapshot and the durable outbox. State transitions
//! use a compare-and-swap to claim an effect before leaving the process.
use super::model::{Request, Run, Status};
use crate::{
    core::{Core, R},
    util::now,
};
use anyhow::ensure;
use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};

const SCHEMA: &str = "
create table if not exists workflow_runs(
    run_id text primary key,
    parent text not null,
    request_id text,
    created integer not null,
    version integer not null,
    runnable integer not null,
    checkout text,
    snapshot text not null,
    unique(parent,request_id)
);
create table if not exists workflow_jobs (
    job text primary key,
    run_id text not null references workflow_runs(run_id)
);
create unique index if not exists workflow_owner on workflow_runs(checkout)
    where checkout is not null;
create index if not exists workflows_parent on workflow_runs(parent,created desc);
create index if not exists workflows_active on workflow_runs(runnable);
";

pub(super) fn open(core: &Core) -> R<Vec<String>> {
    let db = core.store.conn();
    db.execute_batch(SCHEMA)?;
    let mut statement =
        db.prepare("select run_id from workflow_runs where runnable=1 order by created")?;
    Ok(statement
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}

fn checkout(run: &Run) -> R<Option<String>> {
    if !run.status.runnable() && !matches!(run.status, Status::Paused | Status::Uncertain) {
        return Ok(None);
    }
    run.checkout
        .as_deref()
        .map(|dir| {
            let path = std::fs::canonicalize(dir)?;
            Ok(path.to_string_lossy().into_owned())
        })
        .transpose()
}

fn snapshot(run: &Run) -> R<String> {
    let json = serde_json::to_string(run)?;
    ensure!(
        json.len() <= 8 * 1024 * 1024,
        "Workflow snapshot exceeds 8 MiB"
    );
    Ok(json)
}

fn emit(core: &Core, run: &Run) {
    core.emit(
        "workflows.runChanged",
        &json!({
            "sessionId":run.request.session_id, "runId":run.run_id, "index":run.index,
            "status":run.status, "version":run.version,
        }),
    );
}

pub(super) fn get(core: &Core, id: &str) -> R<Run> {
    let saved: Option<String> = core
        .store
        .conn()
        .query_row(
            "select snapshot from workflow_runs where run_id=?1",
            [id],
            |r| r.get(0),
        )
        .optional()?;
    let run: Run =
        serde_json::from_str(&saved.ok_or_else(|| anyhow::anyhow!("Unknown workflow run"))?)?;
    ensure!(
        run.steps.len() == run.workflow.steps.len()
            && run.index <= run.steps.len()
            && (!run.status.runnable() || run.index < run.steps.len()),
        "Invalid workflow run state"
    );
    Ok(run)
}

pub(super) fn prior(core: &Core, request: &Request) -> R<Option<Run>> {
    let Some(key) = &request.request_id else {
        return Ok(None);
    };
    let saved: Option<String> = core
        .store
        .conn()
        .query_row(
            "select run_id from workflow_runs where parent=?1 and request_id=?2",
            params![request.session_id, key],
            |r| r.get(0),
        )
        .optional()?;
    let Some(id) = saved else { return Ok(None) };
    let run = get(core, &id)?;
    ensure!(
        run.matches_request(request),
        "Request ID already belongs to different workflow arguments"
    );
    Ok(Some(run))
}

pub(super) fn list(core: &Core, parent: &str) -> R<Value> {
    let db = core.store.conn();
    let mut statement = db.prepare(
        "select run_id,created,version,json_extract(snapshot,'$.id'),json_extract(snapshot,'$.status'),
            json_extract(snapshot,'$.index'),json_extract(snapshot,'$.updatedAt'),json_array_length(snapshot,'$.steps')
         from workflow_runs where parent=?1 order by created desc,rowid desc limit 100")?;
    let results = statement.query_map([parent], |r| Ok(json!({
        "runId":r.get::<_,String>(0)?, "createdAt":r.get::<_,i64>(1)?, "version":r.get::<_,u64>(2)?,
        "id":r.get::<_,String>(3)?, "status":r.get::<_,String>(4)?, "sessionId":parent,
        "index":r.get::<_,u64>(5)?, "updatedAt":r.get::<_,i64>(6)?, "total":r.get::<_,u64>(7)?,
    })))?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(Value::Array(results))
}

pub(super) fn submit(core: &Core, run: &Run) -> R<Option<Run>> {
    let path = checkout(run)?;
    let data = snapshot(run)?;
    let mut database = core.store.conn();
    let transaction = database.transaction()?;
    let changed = transaction.execute(
        "insert or ignore into workflow_runs (run_id,parent,request_id,created,version,runnable,checkout,snapshot)
         select ?1,?2,?3,?4,?5,1,?6,?7 where (select count(*) from workflow_runs where runnable=1)<32",
        params![run.run_id,run.request.session_id,run.request.request_id,run.created_at,run.version,path,data])?;
    if changed == 1 {
        for step in &run.steps {
            if matches!(step.target, super::model::Target::Worker { .. }) {
                transaction.execute(
                    "insert into workflow_jobs(job,run_id) values (?1,?2)",
                    params![step.dispatch_id, run.run_id],
                )?;
            }
        }
    }
    transaction.commit()?;
    drop(database);
    if changed == 0 {
        if let Some(existing) = prior(core, &run.request)? {
            return Ok(Some(existing));
        }
        anyhow::bail!("Another workflow owns this checkout or the daemon has 32 active runs");
    }
    emit(core, run);
    Ok(None)
}

pub(super) fn save(core: &Core, run: &mut Run) -> R<()> {
    let before = run.version;
    run.version += 1;
    run.updated_at = now();
    let data = snapshot(run)?;
    let path = checkout(run)?;
    let changed = core.store.conn().execute(
        "update workflow_runs set version=?1,runnable=?2,checkout=?3,snapshot=?4
            where run_id=?5 and version=?6",
        params![
            run.version,
            run.status.runnable(),
            path,
            data,
            run.run_id,
            before
        ],
    )?;
    ensure!(changed == 1, "Workflow state changed in another client");
    emit(core, run);
    Ok(())
}

pub(super) fn test_result(core: &Core, sid: &str, dispatch: &str) -> R<Option<(String, String)>> {
    Ok(core.store.conn().query_row(
        "select status, name || ' · ' || passed || ' passed, ' || failed || ' failed, ' || skipped || ' skipped'
         from test_runs where session_id=?1 and id=?2",
        [sid, dispatch], |r| Ok((r.get(0)?, r.get(1)?)),
    ).optional()?)
}

impl Core {
    /// Queue scheduling is separate from composing a workflow. Check permissions
    /// at claim time too, including a job delayed by capacity or loss of network.
    pub(crate) fn check_workflow_worker(&self, parent: &str, job: &str) -> R<()> {
        let linked: Option<String> = self
            .store
            .conn()
            .query_row(
                "select run_id from workflow_jobs where job=?1",
                [job],
                |r| r.get(0),
            )
            .optional()?;
        let Some(id) = linked else { return Ok(()) };
        let run = get(self, &id)?;
        ensure!(
            run.status.runnable()
                && run.request.session_id == parent
                && run.steps[run.index].dispatch_id == job,
            "This workflow is no longer active"
        );
        run.validate_next(self)?;
        Ok(())
    }
}

pub(super) fn current(core: &Core, run: &Run) -> R<bool> {
    Ok(core.store.conn().query_row(
        "select version=?1 from workflow_runs where run_id=?2",
        params![run.version, run.run_id],
        |r| r.get(0),
    )?)
}
