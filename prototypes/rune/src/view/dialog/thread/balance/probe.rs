//! Use the same capacity thresholds and pressure bands as the worker scheduler.
//! Incomplete or slow replies rule out that one candidate. A confirmation
//! probes only the reviewed machine, with no fallback if its load changes.
use super::*;
use std::cmp::Ordering;
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_secs(4);
const CPU_WINDOW: Duration = Duration::from_millis(1100);

#[derive(Clone, Copy, serde::Deserialize)]
pub(super) struct Load {
    pub active: u32,
    pub cpu: Option<f64>,
    #[serde(rename = "freeMiB")]
    pub free_mib: Option<u64>,
}

impl Load {
    fn accepts(self, policy: Policy) -> bool {
        self.active < u32::from(policy.limit)
            && self.cpu.is_none_or(|value| (0.0..=100.0).contains(&value))
            && (policy.max_cpu == 0 || self.cpu.is_some_and(|v| v < f64::from(policy.max_cpu)))
            && (policy.min_gib == 0
                || self
                    .free_mib
                    .is_some_and(|m| m >= 1024 * u64::from(policy.min_gib)))
    }

    fn pressure(self) -> u8 {
        let memory = match self.free_mib {
            Some(0..=1023) => 4,
            Some(1024..=4095) => 2,
            Some(_) => 0,
            None => 1,
        };
        (self.cpu.unwrap_or(50.) as u8 / 20) + memory
    }
}

struct Rank {
    load: Load,
    limit: u8,
    assignments: u32,
}

impl Rank {
    fn compare(&self, other: &Self) -> Ordering {
        let ratio = |n: u32, m: u32| {
            (u64::from(n) * u64::from(other.limit)).cmp(&(u64::from(m) * u64::from(self.limit)))
        };
        ratio(self.load.active, other.load.active)
            .then_with(|| self.load.pressure().cmp(&other.load.pressure()))
            .then_with(|| ratio(self.assignments, other.assignments))
    }
}

struct Probe {
    route: Route,
    branch: bool,
    agent: Option<AgentDef>,
    load: Option<Load>,
    retry: Option<Instant>,
    failed: bool,
}

impl Probe {
    fn done(&self) -> bool {
        self.failed || (self.branch && self.agent.is_some() && self.load.is_some())
    }
}

pub(super) struct Batch {
    ticket: u64,
    deadline: Instant,
    ctx: Context,
    probes: Vec<Probe>,
    expected: Option<Approved>,
}

impl Batch {
    pub(super) fn status(&self) -> String {
        if let Some(chosen) = &self.expected {
            format!("Rechecking {} before launch…", chosen.route.machine)
        } else {
            format!(
                "Checking compatible machines… {} of {}",
                self.probes.iter().filter(|p| p.done()).count(),
                self.probes.len()
            )
        }
    }

    fn apply(&mut self, ix: usize, op: &str, data: Value, tx: &mut Tx) -> Option<()> {
        let probe = &mut self.probes[ix];
        match op {
            "projects.branches" => {
                let branches = data["branches"].as_array()?;
                if data.get("default").is_none()
                    || !branches.iter().any(|b| b.as_str() == Some(&self.ctx.base))
                {
                    return None;
                }
                probe.branch = true;
            }
            "agents.list" => {
                let rows = serde_json::from_value::<Vec<AgentDef>>(data).ok()?;
                let mut matching = rows.into_iter().filter(|a| a.name == self.ctx.agent.name);
                probe.agent = Some(matching.next()?);
                if matching.next().is_some() {
                    return None;
                }
            }
            "workers.capacity" => {
                let load = serde_json::from_value::<Load>(data).ok()?;
                if load.cpu.is_none() && probe.route.policy.max_cpu > 0 && probe.retry.is_none() {
                    probe.retry = Some(Instant::now() + CPU_WINDOW);
                    tx.wake_after(CPU_WINDOW);
                } else if load.accepts(probe.route.policy) {
                    probe.load = Some(load);
                } else {
                    return None;
                }
            }
            _ => return None,
        }
        Some(())
    }
}

fn query(s: &mut State, index: usize, op: &'static str, params: Value) {
    let Some(batch) = &s.ui.dialog.choice.balance.pending else {
        return;
    };
    let host = batch.probes[index].route.host.clone();
    let ticket = batch.ticket;
    s.request(&host, op, params, move |s, result, tx| {
        let Some(batch) = &mut s.ui.dialog.choice.balance.pending else {
            return;
        };
        if batch.ticket != ticket || batch.probes[index].failed {
            return;
        }
        if Instant::now() >= batch.deadline
            || result
                .ok()
                .and_then(|v| batch.apply(index, op, v, tx))
                .is_none()
        {
            batch.probes[index].failed = true;
        }
        tx.request_poll();
    });
}

pub(super) fn start(
    s: &mut State,
    ctx: Context,
    routes: Vec<Route>,
    expected: Option<Approved>,
    tx: &mut Tx,
) {
    let ticket = s.sequence.wrapping_add(1);
    let probes = routes
        .iter()
        .map(|route| Probe {
            route: route.clone(),
            branch: false,
            agent: None,
            load: None,
            retry: None,
            failed: false,
        })
        .collect();
    s.ui.dialog.choice.balance.pending = Some(Batch {
        ticket,
        ctx,
        probes,
        expected,
        deadline: Instant::now() + TIMEOUT,
    });
    for (i, route) in routes.into_iter().enumerate() {
        query(s, i, "agents.list", json!({}));
        query(
            s,
            i,
            "projects.branches",
            json!({"id":route.id,"repo":route.repo}),
        );
        query(s, i, "workers.capacity", json!({}));
    }
    tx.focus_when_shown("placement-back", false);
    tx.wake_after(TIMEOUT);
    tx.request_poll();
}

pub(super) fn tick(s: &mut State, tx: &mut Tx) -> bool {
    let Some(batch) = &s.ui.dialog.choice.balance.pending else {
        return false;
    };
    if !batch.ctx.valid(s) {
        fail(s, "The draft changed. Review placement again.", tx);
        return true;
    }
    let now = Instant::now();
    if now < batch.deadline && !batch.probes.iter().all(Probe::done) {
        let candidates = candidates(s);
        let batch = s.ui.dialog.choice.balance.pending.as_mut().unwrap();
        let mut retries = Vec::new();
        for (i, p) in batch.probes.iter_mut().enumerate() {
            if p.done() {
                continue;
            }
            if !candidates.contains(&p.route) {
                p.failed = true;
                continue;
            }
            if let Some(at) = p.retry {
                if now >= at {
                    // A second sampler may still report CPU unknown. In that case
                    // the host cannot satisfy a configured ceiling.
                    p.retry = Some(batch.deadline);
                    retries.push(i);
                } else {
                    tx.wake_after(at - now);
                }
            }
        }
        if !batch.probes.iter().all(Probe::done) {
            tx.wake_after(batch.deadline - now);
            for ix in retries {
                query(s, ix, "workers.capacity", json!({}));
            }
            return false;
        }
    }
    let Batch {
        ctx,
        expected,
        probes,
        ..
    } = s.ui.dialog.choice.balance.pending.take().unwrap();
    let current = candidates(s);
    let available = probes.into_iter().filter_map(|p| {
        if p.failed || !p.branch || !current.contains(&p.route) {
            return None;
        }
        let agent = p.agent?;
        if !ctx.allows(&s.ui.dialog, &agent) {
            return None;
        }
        Some(Approved {
            route: p.route,
            agent,
            load: p.load?,
        })
    });
    let rank = |a: &Approved| Rank {
        load: a.load,
        limit: a.route.policy.limit,
        assignments: placement::assignments(s, &a.route.key),
    };
    let chosen = available.min_by(|a, b| rank(a).compare(&rank(b)));
    if let Some(before) = expected {
        if let Some(approved) =
            chosen.filter(|next| next.route == before.route && next.agent == before.agent)
        {
            launch(s, ctx, approved, tx);
        } else {
            fail(
                s,
                "The reviewed destination changed or is at capacity. No chat was launched. Check the branch, model and limits before trying again.",
                tx,
            );
        }
    } else if let Some(approved) = chosen {
        s.ui.dialog.choice.balance.review = Some((ctx, approved));
        tx.focus_when_shown("placement-back", false);
    } else {
        fail(
            s,
            "No compatible machine has capacity. Check the agent, model, base branch and machine limits, or choose Manual.",
            tx,
        );
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn thresholds_and_missing_samples_match_machine_limits() {
        let mut load = Load {
            active: 3,
            cpu: None,
            free_mib: None,
        };
        let mut policy = Policy::default();
        assert!(load.accepts(policy));
        policy.max_cpu = 80;
        assert!(!load.accepts(policy));
        load.cpu = Some(80.);
        assert!(!load.accepts(policy));
        load.cpu = Some(79.9);
        assert!(load.accepts(policy));
        policy.min_gib = 2;
        assert!(!load.accepts(policy));
        load.free_mib = Some(2047);
        assert!(!load.accepts(policy));
        load.free_mib = Some(2048);
        assert!(load.accepts(policy));
        load.active = 4;
        assert!(!load.accepts(policy));
    }

    #[test]
    fn prioritize_relative_occupancy_then_pressure_then_balanced_assignments() {
        let rank = |active, limit, cpu, free_mib, assignments| Rank {
            load: Load {
                active,
                cpu: Some(cpu),
                free_mib: Some(free_mib),
            },
            limit,
            assignments,
        };
        let a = rank(2, 8, 90., 512, 5);
        let b = rank(1, 2, 10., 8192, 0);
        let c = rank(1, 4, 0., 8192, 5);
        let d = rank(1, 4, 11., 8192, 1);
        assert!(a.compare(&b).is_lt());
        assert!(c.compare(&a).is_lt());
        assert!(d.compare(&c).is_lt());
        assert_eq!(rank(2, 8, 1., 8192, 2).compare(&d), Ordering::Equal);
    }
}
