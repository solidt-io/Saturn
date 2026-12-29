//! Single dispatch, then observe by the reserved ID. No retry path is allowed
//! to infer that a missing acknowledgement means the command never started.
use super::{
    evidence, ledger,
    model::{Run, Status, Target},
};
use crate::core::{Core, R, StartInput};
use anyhow::{bail, ensure};
use saturn_base::protocol::{Session, SessionKind, Task, TaskStatus};
use std::time::Duration;

pub(super) fn schedule(core: &Core, run: Run, recovered: bool) {
    let owner = core.me();
    tokio::spawn(async move {
        let mut run = run;
        let mut recovering = recovered;
        loop {
            let Some(core) = owner.upgrade() else { return };
            if core.is_closed()
                || !run.status.runnable()
                || !ledger::current(&core, &run).unwrap_or(false)
            {
                return;
            }
            if let Err(e) = tick(&core, &mut run, recovering).await {
                // In particular, a cancellation from another client wins a
                // compare-and-swap. Never retry a failed claim.
                if ledger::get(&core, &run.run_id).is_ok_and(|saved| saved.status.runnable()) {
                    eprintln!("saturnd: workflow {} stopped: {e}", run.run_id);
                }
                return;
            }
            recovering = false;
            drop(core);
            if matches!(run.status, Status::Running | Status::Waiting) {
                let remote = matches!(run.steps[run.index].target, Target::Worker { .. });
                tokio::time::sleep(if remote {
                    Duration::from_secs(1)
                } else {
                    Duration::from_millis(150)
                })
                .await;
            }
        }
    });
}

async fn tick(core: &Core, run: &mut Run, recovering: bool) -> R<()> {
    if run.status == Status::Queued {
        if let Err(e) = run.validate_next(core) {
            run.transition(Status::Paused, Some(e.to_string()));
            return ledger::save(core, run);
        }
        run.transition(Status::Dispatching, None);
        ledger::save(core, run)?;
        if let Err(e) = dispatch(core, run).await {
            run.transition(Status::Failed, Some(e.to_string()));
        }
        return ledger::save(core, run);
    }

    let current = run.status;
    match observe(core, run).await {
        Ok(Observation::Running)
            if recovering && !matches!(run.steps[run.index].target, Target::Worker { .. }) =>
        {
            run.transition(Status::Uncertain,Some(
                "The daemon restarted before a terminal result was saved. Inspect the dispatch ID. No step was repeated.".into()));
        }
        Ok(Observation::Running) => run.transition(Status::Running, None),
        Ok(Observation::Waiting) => run.transition(Status::Waiting, None),
        Ok(Observation::Finished(result)) => match capture(run, true).await {
            Ok(()) => run.finish_step(result, false),
            Err(e) => run.transition(Status::Failed, Some(e.to_string())),
        },
        Ok(Observation::Failed(reason))
            if run.workflow.steps[run.index]
                .options
                .get("on_failure")
                .is_some_and(|v| v == "continue") =>
        {
            match capture(run, true).await {
                Ok(()) => run.finish_step(reason, false),
                Err(e) => run.transition(Status::Failed, Some(e.to_string())),
            }
        }
        Ok(Observation::Failed(reason)) => run.transition(Status::Failed, Some(reason)),
        Err(e) => run.transition(Status::Uncertain, Some(e.to_string())),
    }
    if run.status != current {
        ledger::save(core, run)?;
    }
    Ok(())
}

async fn capture(run: &mut Run, after: bool) -> R<()> {
    let step = &run.workflow.steps[run.index];
    let Some(base) = &run.base else { return Ok(()) };
    if step.output == "workerReport" || (!after && step.output == "change") {
        return Ok(());
    }
    let dir = run
        .checkout
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("Missing checkout"))?;
    let current = evidence::capture(dir, base).await?;
    if let Some(old) = &run.evidence {
        old.verify(&current)?;
    }
    run.steps[run.index].evidence = Some(current.digest.clone());
    run.evidence = Some(current);
    Ok(())
}

async fn dispatch(core: &Core, run: &mut Run) -> R<()> {
    if run.checkout.is_none() {
        let daemon = core.arc();
        let project = core.project(&run.project_id)?;
        let repo = run.repo.clone();
        let base = run.base.clone();
        let prompt = run.request.prompt.clone();
        let dir = tokio::task::spawn_blocking(move || {
            daemon.fresh_worktree(&project, Some(&repo), base.as_deref(), &prompt)
        })
        .await??;
        if let Some(patch) = &run.evidence {
            evidence::apply(&dir, patch).await?;
        }
        run.checkout = Some(dir);
        ledger::save(core, run)?;
    }
    let id = run.steps[run.index].dispatch_id.clone();
    let target = run.steps[run.index].target.clone();
    if let Target::Skip { reason } = target {
        run.finish_step(reason, true);
        return Ok(());
    }
    capture(run, false).await?;
    // Check once more after any slow worktree or diff operation. Save the
    // evidence and verify that another client did not cancel in the meantime.
    ledger::save(core, run)?;
    let parent = match run.validate_next(core) {
        Ok(s) => s,
        Err(e) => {
            run.transition(Status::Paused, Some(e.to_string()));
            return Ok(());
        }
    };
    let cwd = run
        .checkout
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("Missing checkout"))?
        .clone();
    match target {
        Target::Agent {
            agent,
            model,
            access,
            ..
        } => {
            ensure!(
                core.store.session(&id).is_none(),
                "Agent dispatch ID is already in use"
            );
            let text = run.prompt();
            let input = StartInput {
                id: Some(id),
                repo: Some(parent.repo),
                cwd: Some(cwd),
                parent_id: Some(parent.id),
                kind: Some(SessionKind::Agent),
                title: format!("{} · {}", run.workflow.label, run.steps[run.index].id),
                agent: Some(agent),
                model,
                access: Some(access),
                prompt: Some(text.clone()),
                ..Default::default()
            };
            core.start_chat(
                &core.project(&parent.project_id)?,
                input,
                saturn_chat::driver::Prompt {
                    plan: false,
                    text,
                    images: vec![],
                },
            )?;
        }
        Target::Test { suite, fingerprint } => {
            let def = run.test(core, &suite, &fingerprint)?;
            ensure!(
                ledger::test_result(core, &parent.id, &id)?.is_none(),
                "Test dispatch ID is already in use"
            );
            core.start_test(Session { cwd, ..parent }, def, id)?;
        }
        Target::Worker {
            machine,
            same_commit,
        } => {
            let base = if same_commit {
                Some(
                    run.base
                        .clone()
                        .ok_or_else(|| anyhow::anyhow!("No Git commit available"))?,
                )
            } else {
                None
            };
            core.workers
                .enqueue_workflow(core, &parent.id, &id, run.prompt(), machine, base)
                .await?;
        }
        Target::Skip { .. } => unreachable!(),
    }
    run.transition(Status::Running, None);
    Ok(())
}

enum Observation {
    Running,
    Waiting,
    Finished(String),
    Failed(String),
}

fn task(task: Task) -> Observation {
    match task.status {
        TaskStatus::Running => Observation::Running,
        TaskStatus::Waiting => Observation::Waiting,
        TaskStatus::Done => Observation::Finished(task.result.unwrap_or_else(|| "Complete".into())),
        TaskStatus::Failed | TaskStatus::Stopped => Observation::Failed(
            task.result
                .unwrap_or_else(|| "Agent was stopped".into())
                .chars()
                .take(4096)
                .collect(),
        ),
    }
}

async fn observe(core: &Core, run: &Run) -> R<Observation> {
    let current = &run.steps[run.index];
    let parent = &run.request.session_id;
    let id = &current.dispatch_id;
    match &current.target {
        Target::Agent {
            agent,
            model,
            access,
            ..
        } => {
            let session = core.session(id)?;
            ensure!(
                session.parent_id.as_ref() == Some(parent)
                    && session.project_id == run.project_id
                    && session.agent.as_ref() == Some(agent)
                    && &session.model == model
                    && &session.access == access
                    && run.checkout.as_ref() == Some(&session.cwd),
                "The delegated session changed"
            );
            Ok(task(core.task(&session)))
        }
        Target::Test { .. } => match ledger::test_result(core, parent, id)? {
            Some((state, _)) if state == "running" => Ok(Observation::Running),
            Some((state, result)) if state == "passed" => Ok(Observation::Finished(result)),
            Some((state, result)) => Ok(Observation::Failed(format!("{state}: {result}"))),
            None => bail!("The test launch could not be confirmed"),
        },
        Target::Worker { .. } => {
            let result = core.workers.workflow_result(core, parent, id).await?;
            Ok(result.map(task).unwrap_or(Observation::Running))
        }
        Target::Skip { reason } => Ok(Observation::Finished(reason.clone())),
    }
}
