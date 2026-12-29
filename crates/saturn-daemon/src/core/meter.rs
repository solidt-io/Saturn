//! Keep provider snapshots independent from probes. A stream update must not
//! become part of the next cached probe, especially after a login change.
use super::*;

const LIVE_TTL: i64 = 300_000;
const CACHE_TTL: i64 = 60_000;

impl Mutable {
    fn provider_snapshot(
        &mut self,
        provider: &str,
        label: String,
        windows: Vec<UsageWindow>,
        overage_enabled: Option<bool>,
        at: i64,
    ) {
        if windows.is_empty() && overage_enabled.is_none() {
            self.provider_limits.remove(provider);
            return;
        }
        self.provider_limits.insert(
            provider.to_owned(),
            PlanUsage {
                provider: provider.into(),
                provider_snapshot: true,
                label,
                account_key: None,
                source: "Last provider update".into(),
                windows,
                overage_enabled,
                error: None,
                fetched_at: at,
            },
        );
    }

    fn overlay_limits(&mut self, usage: &mut Usage, at: i64) {
        self.live_limits.retain(|_, (w, t)| {
            at.saturating_sub(*t) < LIVE_TTL && w.resets_at.is_none_or(|reset| reset > at)
        });
        for ((provider, label), (window, seen)) in &self.live_limits {
            let plan = if let Some(index) = usage.plans.iter().position(|p| p.provider == *provider)
            {
                &mut usage.plans[index]
            } else {
                usage.plans.push(PlanUsage {
                    account_key: None,
                    provider_snapshot: false,
                    overage_enabled: None,
                    provider: provider.clone(),
                    label: provider.clone(),
                    source: "Last CLI update".into(),
                    windows: Vec::new(),
                    error: None,
                    fetched_at: *seen,
                });
                usage.plans.last_mut().unwrap()
            };
            if let Some(old) = plan.windows.iter_mut().find(|w| w.label == *label) {
                *old = window.clone();
            } else {
                plan.windows.push(window.clone());
            }
            plan.error = None;
            plan.source = "Last CLI update".into();
            plan.fetched_at = plan.fetched_at.max(*seen);
        }
        self.provider_limits
            .retain(|_, plan| at.saturating_sub(plan.fetched_at) < LIVE_TTL);
        for snapshot in self.provider_limits.values() {
            if let Some(plan) = usage
                .plans
                .iter_mut()
                .find(|p| p.provider == snapshot.provider)
            {
                *plan = snapshot.clone();
            } else {
                usage.plans.push(snapshot.clone());
            }
        }
    }

    fn cached(&mut self, at: i64) -> Option<Usage> {
        let (raw, polled) = self.usage.as_ref()?;
        if at.saturating_sub(*polled) >= CACHE_TTL {
            return None;
        }
        let mut usage = raw.clone();
        self.overlay_limits(&mut usage, at);
        Some(usage)
    }
}

impl Core {
    pub(crate) fn update_limits(&self, provider: &str, windows: Vec<UsageWindow>) {
        if windows.is_empty() {
            return;
        }
        {
            let mut state = self.m();
            let at = now();
            for window in windows {
                state
                    .live_limits
                    .insert((provider.into(), window.label.clone()), (window, at));
            }
        }
        self.emit("usage.changed", &self.cached_usage());
    }

    pub(crate) fn provider_limits(
        &self,
        provider: &str,
        label: String,
        windows: Vec<UsageWindow>,
        overage_enabled: Option<bool>,
    ) {
        self.m()
            .provider_snapshot(provider, label, windows, overage_enabled, now());
        self.emit("usage.changed", &self.cached_usage());
    }

    fn machine_sample(&self) -> MachineStats {
        let live: Vec<Session> = self
            .store
            .sessions(false)
            .into_iter()
            .filter(|s| s.status != SessionStatus::Exited)
            .collect();
        let agents = live.iter().filter(|s| s.kind == SessionKind::Agent).count() as u32;
        saturn_forge::usage::machine(&self.config().machine, agents, live.len() as u32)
    }

    /// The composer may subscribe before anyone has opened Usage. Reading
    /// already reported limits never launches CLIs or contacts account APIs.
    pub(crate) fn cached_usage(&self) -> Usage {
        if let Some(cached) = self.m().cached(now()) {
            return cached;
        }
        let mut usage = Usage {
            plans: Vec::new(),
            machine: self.machine_sample(),
        };
        self.m().overlay_limits(&mut usage, now());
        usage
    }

    pub async fn usage(&self, refresh: bool) -> Usage {
        let _poll = self.usage_poll.lock().await;
        let mut m = self.machine_sample();
        let sample = m.clone();
        let data = self.paths.data.clone();
        let chat = self.chat.clone();
        let pty = self.pty.clone();
        m.pressure = tokio::task::spawn_blocking(move || {
            crate::pressure::sample(&sample, &data, || {
                let mut roots = chat.running_pids();
                roots.extend(
                    pty.ids()
                        .into_iter()
                        .filter_map(|id| Some((id.clone(), pty.pid(&id)?))),
                );
                roots
            })
        })
        .await
        .unwrap_or_default();
        if !refresh && let Some(mut cached) = self.m().cached(now()) {
            cached.machine = m;
            return cached;
        }
        let started = now();
        let homes: Vec<(String, String)> = self
            .config()
            .agents
            .into_iter()
            .filter_map(|a| Some((a.name, a.home?)))
            .collect();
        let plans = saturn_forge::usage::plans(&homes).await;
        let mut u = Usage { plans, machine: m };
        let mut state = self.m();
        // Keep newer stream updates and fill in missing windows after a failed poll.
        state.live_limits.retain(|(id, label), (_, at)| {
            *at >= started
                || !u
                    .plans
                    .iter()
                    .any(|p| p.provider == *id && p.windows.iter().any(|w| w.label == *label))
        });
        let at = now();
        state.usage = Some((u.clone(), at));
        state.overlay_limits(&mut u, at);
        drop(state);
        self.emit("usage.changed", &u);
        u
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn window(name: &str, n: f64) -> UsageWindow {
        UsageWindow {
            label: name.into(),
            used: n,
            resets_at: None,
        }
    }

    fn sample() -> Usage {
        serde_json::from_value(serde_json::json!({"plans":[],"machine":{
            "name":"demo","platform":"test","cpu":1.0,"memUsed":1,"memTotal":2,
            "load":[0.,0.,0.],"agents":0,"sessions":0,"uptime":0.
        }}))
        .unwrap()
    }

    #[test]
    fn new_subscription_replaces_all_windows_and_clear_erases_billing_state() {
        let mut state = Mutable::default();
        let at = 1_000_000;
        state.usage = Some((sample(), at));
        let provider = "mistral-vibe";
        state.provider_snapshot(
            provider,
            "Vibe".into(),
            vec![window("month", 63.), window("week", 26.)],
            Some(true),
            at,
        );
        let report = state.cached(at).unwrap();
        assert_eq!(report.plans[0].windows.len(), 2);
        assert_eq!(report.plans[0].overage_enabled, Some(true));
        state.provider_snapshot(
            provider,
            "Vibe".into(),
            vec![window("month", 64.)],
            Some(false),
            at + 1,
        );
        let report = state.cached(at + 1).unwrap();
        assert_eq!(report.plans[0].windows, vec![window("month", 64.)]);
        assert_eq!(report.plans[0].overage_enabled, Some(false));
        state.provider_snapshot(provider, "Vibe".into(), vec![], None, at + 2);
        assert!(state.cached(at + 2).unwrap().plans.is_empty());
        assert!(state.usage.as_ref().unwrap().0.plans.is_empty());
    }

    #[test]
    fn elapsed_stream_windows_and_expired_snapshots_leave_no_stale_poll_or_charge_claim() {
        let mut state = Mutable::default();
        let at = 1_000_000;
        state.usage = Some((sample(), at));
        let row = UsageWindow {
            resets_at: Some(at + 2),
            ..window("5h", 97.)
        };
        state
            .live_limits
            .insert(("codex".into(), "5h".into()), (row, at));
        state.provider_snapshot("demo", "Example".into(), vec![], Some(true), at);
        assert_eq!(state.cached(at).unwrap().plans.len(), 2);
        let report = state.cached(at + 2).unwrap();
        assert_eq!(report.plans.len(), 1);
        assert_eq!(report.plans[0].overage_enabled, Some(true));
        assert!(state.cached(at + CACHE_TTL).is_none());
        let mut cold = sample();
        state.overlay_limits(&mut cold, at + LIVE_TTL);
        assert!(cold.plans.is_empty());
    }
}
