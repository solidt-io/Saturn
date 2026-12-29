//! An owner grants one Hub chat access to specific personal worktrees.
//! Grants expire at shutdown. MCP cannot grant access or supply a project id.
mod queue;
mod receipts;
use crate::core::{Core, R};
use saturn_base::protocol::{ChatStatus, Session, SessionView, Task};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::time::Duration;

#[derive(Deserialize, Serialize)]
struct WorkerResult {
    #[serde(flatten)]
    task: Task,
    #[serde(skip_serializing_if = "Option::is_none")]
    checkout: Option<Checkout>,
}

#[derive(Deserialize, Serialize)]
pub(crate) struct Checkout {
    commit: String,
    dirty: bool,
}

// Report only the revision and whether changes remain. Paths, filenames and
// source text stay on the worker. A slow or absent checkout cannot hide a reply.
pub(crate) async fn checkout(cwd: &str) -> Option<Checkout> {
    let mut command = tokio::process::Command::new("git");
    command.current_dir(cwd).kill_on_drop(true).args([
        "--no-optional-locks",
        "status",
        "--porcelain=v2",
        "--branch",
        "--no-ahead-behind",
        "--untracked-files=normal",
        "-z",
    ]);
    let out = tokio::time::timeout(Duration::from_secs(3), command.output())
        .await
        .ok()?
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let mut lines = out.stdout.split(|b| *b == 0);
    let hash = lines.next()?.strip_prefix(b"# branch.oid ")?;
    if !matches!(hash.len(), 40 | 64) || !hash.iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    Some(Checkout {
        commit: String::from_utf8(hash.to_vec()).ok()?,
        dirty: lines.any(|line| !line.is_empty() && !line.starts_with(b"# ")),
    })
}

#[derive(Default)]
pub struct Workers {
    pools: tokio::sync::Mutex<BTreeMap<String, Pool>>,
    // Keep launch ordering independent of the permissions lock. Revocation and
    // result reads must stay responsive while a remote worktree is created.
    launch: tokio::sync::Mutex<()>,
}
#[derive(Default)]
struct Pool {
    revision: String,
    targets: Vec<(Target, String)>,
    jobs: BTreeMap<String, (String, String, String)>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Target {
    machine: String,
    project_id: String,
    agent: String,
    model: String,
    #[serde(default = "default_limit")]
    limit: usize,
    #[serde(default)]
    followups: bool,
    #[serde(default)]
    max_cpu: Option<u8>,
    #[serde(default, rename = "minFreeMiB")]
    min_free_mib: u64,
}
#[derive(Default, Deserialize)]
struct Capacity {
    active: usize,
    #[serde(default, rename = "dispatchReceipts")]
    receipts: bool,
    available: Option<bool>,
    cpu: Option<f64>,
    #[serde(rename = "freeMiB")]
    free_mib: Option<u64>,
}
impl Capacity {
    fn accepts(&self, t: &Target) -> bool {
        self.active < t.limit
            && t.max_cpu
                .is_none_or(|max| self.cpu.is_some_and(|cpu| cpu < max as f64))
            && (t.min_free_mib == 0 || self.free_mib.is_some_and(|free| free >= t.min_free_mib))
    }
    // A coarse tie-breaker avoids oscillation when two machines have similar load.
    fn pressure(&self) -> u8 {
        let cpu = self.cpu.unwrap_or(50.) as u8 / 20;
        let memory = match self.free_mib {
            Some(0..=1023) => 4,
            Some(1024..=4095) => 2,
            Some(_) => 0,
            None => 1,
        };
        cpu + memory
    }
}
fn default_limit() -> usize {
    4
}

#[derive(Deserialize)]
struct Request {
    parent: String,
    targets: Option<Vec<Target>>,
    prompt: Option<String>,
    machine: Option<String>,
    job: Option<String>,
    wait: Option<u32>,
    #[serde(rename = "sameCommit")]
    same_commit: Option<bool>,
}

#[derive(Clone, Copy)]
enum Origin<'a> {
    Owner,
    Queue(&'a str),
    Agent(&'a str, &'a crate::packages::AgentCheck),
}

impl<'a> Origin<'a> {
    fn check(self, c: &Core) -> R<()> {
        if let Self::Agent(_, check) = self {
            check(c, None)?;
        }
        Ok(())
    }

    fn reserved(self) -> Option<&'a str> {
        if let Self::Agent(id, _) = self {
            Some(id)
        } else {
            None
        }
    }
}

impl Workers {
    pub async fn revoke(&self, parent: &str) {
        self.pools.lock().await.remove(parent);
    }
    pub async fn clear(&self) {
        self.pools.lock().await.clear();
    }

    pub async fn handle(&self, c: &Core, method: &str, params: Value) -> R<Value> {
        self.handle_from(c, method, params, Origin::Owner).await
    }

    pub(crate) async fn handle_agent(
        &self,
        c: &Core,
        method: &str,
        params: Value,
        receipt: &str,
        check: &crate::packages::AgentCheck,
    ) -> R<Value> {
        anyhow::ensure!(
            matches!(method, "workers.start" | "workers.enqueue" | "workers.send"),
            "Not an agent worker operation"
        );
        self.handle_from(c, method, params, Origin::Agent(receipt, check))
            .await
    }

    async fn handle_from(
        &self,
        c: &Core,
        method: &str,
        params: Value,
        origin: Origin<'_>,
    ) -> R<Value> {
        let a: Request = serde_json::from_value(params)?;
        let parent = c.session(&a.parent)?;
        anyhow::ensure!(
            !parent.archived && parent.view == SessionView::Chat && parent.parent_id.is_none(),
            "Select an active root chat"
        );
        let base = if matches!(method, "workers.start" | "workers.enqueue")
            && a.same_commit == Some(true)
        {
            Some(saturn_base::git::git(
                &parent.cwd,
                &["rev-parse", "--verify", "HEAD^{commit}"],
            )?)
        } else {
            None
        };
        if method == "workers.reconcile" {
            return self
                .reconcile(c, &a.parent, a.job.as_deref().unwrap_or_default())
                .await;
        }
        let mut pools = self.pools.lock().await;
        if matches!(
            method,
            "workers.queue"
                | "workers.pending"
                | "workers.enqueue"
                | "workers.resume"
                | "workers.dismiss"
                | "workers.cancel"
        ) {
            origin.check(c)?;
            return queue::manage(c, method, pools.get(&a.parent), a, base, origin.reserved());
        }
        if method == "workers.configure" {
            let list = a
                .targets
                .ok_or_else(|| anyhow::anyhow!("Choose worker machines"))?;
            let mut targets = Vec::new();
            for t in list {
                anyhow::ensure!(
                    (1..=32).contains(&t.limit),
                    "Choose a chat limit between 1 and 32"
                );
                anyhow::ensure!(
                    !targets
                        .iter()
                        .any(|(x, _): &(Target, String)| x.machine == t.machine),
                    "Select each machine once"
                );
                anyhow::ensure!(
                    t.max_cpu.is_none_or(|v| (1..=100).contains(&v))
                        && t.min_free_mib <= 16_777_216,
                    "Invalid worker resource limits"
                );
                let key = c.relay.key(&t.machine)?;
                targets.push((t, key));
            }
            let pool = pools.entry(a.parent).or_default();
            pool.jobs.retain(|_, (m, key, _)| {
                targets.iter().any(|(t, k)| {
                    m == &t.machine
                        && k == key
                        && pool.targets.iter().any(|(old, _)| {
                            old.machine == *m
                                && old.project_id == t.project_id
                                && old.agent == t.agent
                                && old.model == t.model
                        })
                })
            });
            pool.revision = crate::util::id();
            pool.targets = targets;
            return Ok(json!(true));
        }
        let pool = pools.get_mut(&a.parent);
        if method == "workers.jobs" {
            let Some(pool) = pool else {
                return Ok(json!([]));
            };
            let jobs = pool
                .jobs
                .iter()
                .filter_map(|(job, (machine, key, session))| {
                    (c.relay.key(machine).ok().as_ref() == Some(key))
                        .then(|| json!({"job":job,"machine":machine,"session":session}))
                })
                .collect::<Vec<_>>();
            return Ok(json!(jobs));
        }
        if method == "workers.list" {
            let Some(pool) = pool else {
                return Ok(json!([]));
            };
            return Ok(json!(
                pool.targets
                    .iter()
                    .filter(|(t, key)| c.relay.key(&t.machine).ok().as_ref() == Some(key))
                    .map(|(t, _)| t)
                    .collect::<Vec<_>>()
            ));
        }
        let pool = pool.ok_or_else(|| anyhow::anyhow!("No workers enabled for this chat"))?;
        if method == "workers.send" {
            let job = a.job.unwrap_or_default();
            let text = a.prompt.unwrap_or_default();
            anyhow::ensure!(
                !text.trim().is_empty() && text.len() <= 65_536,
                "Write a follow-up of at most 64 KiB"
            );
            let revision = pool.revision.clone();
            drop(pools);
            let _slot = self.launch.lock().await;
            let pools = self.pools.lock().await;
            let grant = pools
                .get(&a.parent)
                .filter(|p| p.revision == revision)
                .ok_or_else(|| anyhow::anyhow!("Worker access changed"))?;
            let (machine, key, id) = grant
                .jobs
                .get(&job)
                .ok_or_else(|| anyhow::anyhow!("Unknown worker job"))?;
            let (t, _) = grant
                .targets
                .iter()
                .find(|(t, k)| t.machine == *machine && k == key && t.followups)
                .ok_or_else(|| anyhow::anyhow!("Follow-ups disabled for this worker"))?;
            let client = c.relay.worker(machine, key)?;
            let request = json!({"id":id,"target":t,"text":text});
            drop(pools);
            origin.check(c)?;
            return tokio::time::timeout(
                Duration::from_secs(10),
                client.call("workers.receive", request),
            )
            .await
            .map_err(|_| {
                anyhow::anyhow!("Delivery uncertain. Check the session before retrying.")
            })?;
        }
        if method == "workers.result" {
            let job = a.job.unwrap_or_default();
            let (machine, key, id) = pool
                .jobs
                .get(&job)
                .ok_or_else(|| anyhow::anyhow!("Unknown worker job"))?
                .clone();
            anyhow::ensure!(
                pool.targets
                    .iter()
                    .any(|(t, k)| t.machine == machine && *k == key),
                "Worker access revoked"
            );
            let client = c.relay.worker(&machine, &key)?;
            drop(pools);
            let wait = a.wait.unwrap_or(0).min(60);
            let task = tokio::time::timeout(
                Duration::from_secs(wait as u64 + 10),
                client.call_as::<WorkerResult>(
                    "tasks.get",
                    json!({"id":id,"wait":wait,"checkout":true}),
                ),
            )
            .await??;
            let guard = self.pools.lock().await;
            anyhow::ensure!(
                guard
                    .get(&a.parent)
                    .and_then(|pool| pool.jobs.get(&job))
                    .is_some_and(|(_, k, sid)| k == &key && sid == &id),
                "Access revoked while waiting"
            );
            return Ok(json!({"machine":machine,"job":job,"task":task}));
        }
        anyhow::ensure!(method == "workers.start", "Unknown worker action");
        let prompt = a.prompt.unwrap_or_default();
        anyhow::ensure!(!prompt.trim().is_empty(), "Write a task brief");
        let revision = pool.revision.clone();
        drop(pools);
        self.launch_job(
            c,
            &a.parent,
            a.machine.as_deref(),
            &revision,
            &prompt,
            base.as_deref(),
            a.wait.unwrap_or(0).min(60),
            origin,
        )
        .await
    }

    async fn launch_job(
        &self,
        c: &Core,
        parent: &str,
        machine: Option<&str>,
        revision: &str,
        prompt: &str,
        base: Option<&str>,
        wait: u32,
        origin: Origin<'_>,
    ) -> R<Value> {
        if let Some(hash) = base {
            anyhow::ensure!(
                matches!(hash.len(), 40 | 64) && hash.bytes().all(|b| b.is_ascii_hexdigit()),
                "Invalid Git commit"
            );
        }
        let deadline = tokio::time::Instant::now() + Duration::from_secs(wait.into());
        let (_launch, t, key, receipts) = loop {
            origin.check(c)?;
            let launch = if wait == 0 {
                self.launch.lock().await
            } else {
                tokio::time::timeout_at(deadline, self.launch.lock())
                    .await
                    .map_err(|_| anyhow::anyhow!("Timed out waiting for worker capacity"))?
            };
            let pools = self.pools.lock().await;
            let pool = pools
                .get(parent)
                .filter(|p| p.revision == revision)
                .ok_or_else(|| anyhow::anyhow!("Worker access changed while waiting"))?;
            let probes = pool
                .targets
                .iter()
                .filter_map(|(t, key)| {
                    if machine.is_some_and(|m| m != t.machine) {
                        return None;
                    }
                    let client = c.relay.worker(&t.machine, key).ok()?;
                    let assigned = pool
                        .jobs
                        .values()
                        .filter(|(m, _, _)| *m == t.machine)
                        .count();
                    let (t, key) = (t.clone(), key.clone());
                    Some(async move {
                        let load = tokio::time::timeout(Duration::from_secs(3), async {
                            match client
                                .call_as::<Capacity>(
                                    "workers.capacity",
                                    json!({"base":base,"projectId":t.project_id}),
                                )
                                .await
                            {
                                Ok(load) => Some(load),
                                Err(_) => {
                                    // Older daemons only report chat activity.
                                    let active = client
                                        .call_as::<Vec<ChatStatus>>("chat.statuses", json!({}))
                                        .await
                                        .ok()?
                                        .len();
                                    Some(Capacity {
                                        active,
                                        ..Default::default()
                                    })
                                }
                            }
                        })
                        .await
                        .ok()??;
                        Some((load, assigned, t, key))
                    })
                })
                .collect::<Vec<_>>();
            drop(pools);
            let replies = futures_util::future::join_all(probes).await;
            let mut online = replies.into_iter().flatten().peekable();
            anyhow::ensure!(online.peek().is_some(), "No approved worker is online");
            let mut online = online
                .filter(|(load, _, _, _)| base.is_none() || load.available == Some(true))
                .peekable();
            anyhow::ensure!(
                online.peek().is_some(),
                "No online worker has the requested commit. Sync the repositories first."
            );
            // Compare utilization as fractions so differently sized machines can share work.
            let selected = online.filter(|(load, _, t, _)| load.accepts(t)).min_by(
                |(a, n, x, _), (b, m, y, _)| {
                    (a.active * y.limit)
                        .cmp(&(b.active * x.limit))
                        .then_with(|| a.pressure().cmp(&b.pressure()))
                        .then_with(|| (n * y.limit).cmp(&(m * x.limit)))
                },
            );
            if let Some((load, _, t, key)) = selected {
                anyhow::ensure!(
                    wait == 0 || tokio::time::Instant::now() <= deadline,
                    "Timed out waiting for worker capacity"
                );
                break (launch, t, key, load.receipts);
            }
            // Only wait before dispatch. Never replay a launch whose outcome is unknown.
            drop(launch);
            let now = tokio::time::Instant::now();
            anyhow::ensure!(
                now < deadline,
                "All selected workers are at capacity. Wait for a job to finish before starting another."
            );
            tokio::time::sleep_until(deadline.min(now + Duration::from_millis(500))).await;
        };
        let pools = self.pools.lock().await;
        anyhow::ensure!(
            pools.get(parent).is_some_and(|p| p.revision == revision),
            "Worker access changed during selection"
        );
        let client = c.relay.worker(&t.machine, &key)?;
        anyhow::ensure!(!c.is_closed(), "Hub shutting down");
        origin.check(c)?;
        let job = match origin {
            Origin::Queue(job) => {
                queue::claim(c, parent, job, &pools[parent], &t.machine)?;
                job.to_string()
            }
            _ => queue::claim_direct(
                c,
                parent,
                &pools[parent],
                &t.machine,
                base,
                origin.reserved(),
            )?,
        };
        drop(pools);
        let mut request = json!({
            "projectId": t.project_id, "agent": t.agent, "model": t.model,
            "prompt": prompt, "view": "chat", "access": "ask", "worktree": true,"base":base
        });
        let method = if receipts {
            request["dispatchId"] = json!(job);
            "workers.dispatch"
        } else {
            // Older peers can launch once. Never retry a failed dispatch on
            // another protocol after the request may have been accepted.
            "compose.start"
        };
        let reply = tokio::time::timeout(
            Duration::from_secs(90),
            client.call_as::<Session>(method, request),
        )
        .await
        .map_err(|_| anyhow::anyhow!("Launch uncertain. Check {} before retrying.", t.machine))
        .and_then(|r| r);
        queue::finish(
            c,
            &job,
            reply.as_ref().ok().map(|s| s.id.as_str()),
            !matches!(origin, Origin::Queue(_)),
        )?;
        let result =
            reply.map_err(|e| anyhow::anyhow!("{e}. Inspect worker job {job} before retrying."))?;
        let mut pools = self.pools.lock().await;
        let pool = pools
            .get_mut(parent)
            .filter(|p| p.revision == revision)
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "Access changed during launch. Check the remote session before retrying."
                )
            })?;
        pool.jobs.insert(
            job.clone(),
            (t.machine.clone(), key.clone(), result.id.clone()),
        );
        Ok(
            json!({"job":job,"machine":t.machine,"session":result.id,"branch":result.branch,"base":base}),
        )
    }
}

// Only the Hub issues this request. It is not exposed as an MCP tool or
// through the mobile relay. Recheck permissions and capacity at the source.
pub async fn receive(c: &Core, params: Value) -> R<Value> {
    #[derive(Deserialize)]
    struct Followup {
        id: String,
        target: Target,
        text: String,
    }
    let Followup { id, target, text } = serde_json::from_value(params)?;
    anyhow::ensure!(
        target.followups
            && (1..=32).contains(&target.limit)
            && !text.trim().is_empty()
            && text.len() <= 65_536,
        "Invalid worker follow-up"
    );
    let (cpu, free_mib) = saturn_forge::usage::worker_resources();
    c.send_worker_followup(
        &id,
        &target.project_id,
        &target.agent,
        &target.model,
        &text,
        |active| {
            Capacity {
                active,
                receipts: false,
                available: None,
                cpu,
                free_mib,
            }
            .accepts(&target)
        },
    )
    .await?;
    Ok(json!(true))
}

pub(crate) use queue::start_queue;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn thresholds_apply_only_when_configured() {
        let mut target: Target =
            serde_json::from_value(json!({"machine":"box","projectId":"p","agent":"a","model":""}))
                .unwrap();
        let mut load = Capacity::default();
        assert!(load.accepts(&target));
        target.max_cpu = Some(80);
        assert!(!load.accepts(&target));
        load.cpu = Some(80.);
        assert!(!load.accepts(&target));
        load.cpu = Some(79.);
        assert!(load.accepts(&target));
        target.min_free_mib = 4096;
        assert!(!load.accepts(&target));
        load.free_mib = Some(4095);
        assert!(!load.accepts(&target));
        load.free_mib = Some(4096);
        assert!(load.accepts(&target));
        load.active = target.limit;
        assert!(!load.accepts(&target));
    }
}
