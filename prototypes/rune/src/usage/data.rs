//! Same hour buckets, model rates and cache accounting as the desktop client.
use super::*;
use chrono::{DateTime, Days, TimeZone};
use saturn_base::meter::reference;
pub(super) use saturn_base::meter::{Rates, Totals, valid};
use saturn_base::protocol::PlanUsage;
use std::collections::BTreeSet;

#[derive(Default, Copy, Clone, PartialEq, Debug)]
pub(super) enum Period {
    Today,
    Hours,
    #[default]
    Week,
    Month,
    Quarter,
}

pub(super) fn local(t: i64) -> DateTime<Local> {
    Local
        .timestamp_millis_opt(t)
        .single()
        .unwrap_or(DateTime::UNIX_EPOCH.into())
}

impl Period {
    pub fn hourly(self) -> bool {
        matches!(self, Self::Today | Self::Hours)
    }
    pub fn start(self, now: i64) -> i64 {
        if self == Self::Hours {
            return (now.div_euclid(HOUR) - 23) * HOUR;
        }
        let days = match self {
            Self::Week => 7,
            Self::Month => 30,
            Self::Quarter => 90,
            _ => 1,
        };
        let date = local(now).date_naive() - Days::new(days - 1);
        // Some time zones skip midnight at a DST transition.
        (0..24)
            .find_map(|h| {
                date.and_hms_opt(h, 0, 0)?
                    .and_local_timezone(Local)
                    .earliest()
            })
            .map_or(now, |dt| dt.timestamp_millis())
    }

    fn index(self, start: i64, t: i64) -> Option<usize> {
        if t < start {
            return None;
        }
        let idx = if self.hourly() {
            (t - start) / HOUR
        } else {
            (local(t).date_naive() - local(start).date_naive()).num_days()
        };
        usize::try_from(idx).ok()
    }

    pub fn bucket(self, start: i64, index: usize) -> DateTime<Local> {
        if self.hourly() {
            local(start + index as i64 * HOUR)
        } else {
            local(start)
                .checked_add_days(Days::new(index as u64))
                .unwrap_or_else(|| local(start + index as i64 * DAY))
        }
    }
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(super) struct Model(pub String, pub String);
impl Model {
    pub fn title(&self) -> String {
        format!("{} · {}", self.0, self.1)
    }
    pub fn inputs(&self, prices: &BTreeMap<Self, Rates>) -> [TextEdit; 4] {
        let rates = prices
            .get(self)
            .copied()
            .or_else(|| reference(&self.0, &self.1));
        std::array::from_fn(|i| TextEdit::new(rates.map(|r| r[i].to_string()).unwrap_or_default()))
    }
}

#[derive(Default)]
pub(super) struct Summary {
    pub agents: BTreeSet<String>,
    pub sessions: BTreeSet<SessionKey>,
    pub choices: BTreeSet<Model>,
    pub providers: BTreeMap<String, Totals>,
    pub models: BTreeMap<Model, Totals>,
    pub reports: Vec<PlanUsage>,
    pub total: Totals,
    pub buckets: Vec<(u64, f64)>,
    pub costs_missing: BTreeSet<usize>,
}

impl Summary {
    pub(super) fn compute(u: &Usage) -> Self {
        let mut summary = Self::default();
        if u.tab != Tab::Agents {
            return summary;
        }
        let start = u.period.start(u.now);
        summary.buckets.resize(
            u.period.index(start, u.now).unwrap_or_default() + 1,
            (0, 0.),
        );
        let mut plans: BTreeMap<(Option<String>, String), (PlanUsage, Vec<String>)> =
            BTreeMap::new();
        let scoped = |provider: &str| u.agent.as_deref().is_none_or(|a| a == provider);
        for (key, host) in u.hosts() {
            if let Some(report) = &host.report {
                for plan in &report.plans {
                    summary.agents.insert(plan.provider.clone());
                    if !scoped(&plan.provider) {
                        continue;
                    }
                    // Only verified account keys can identify the same plan on
                    // two machines. Equal quotas alone are not evidence.
                    let group = match plan.account_key.as_ref() {
                        Some(account) if !account.is_empty() && plan.error.is_none() => {
                            (None, account.clone())
                        }
                        _ => (Some(key.clone()), plan.provider.clone()),
                    };
                    let (latest, hosts) =
                        plans.entry(group).or_insert_with(|| (plan.clone(), vec![]));
                    if latest.fetched_at < plan.fetched_at {
                        *latest = plan.clone();
                    }
                    if !hosts.contains(&host.name) {
                        hosts.push(host.name.clone());
                    }
                }
            }
            for row in &host.spend {
                if row.hour < start || row.hour > u.now {
                    continue;
                }
                summary.agents.insert(row.agent.clone());
                if !scoped(&row.agent) {
                    continue;
                }
                if let Some(id) = &row.session_id {
                    summary.sessions.insert((key.clone(), id.clone()));
                }
                if let Some((machine, id)) = &u.session
                    && (key != machine || row.session_id.as_ref() != Some(id))
                {
                    continue;
                }
                let model = Model(row.agent.clone(), row.model.clone());
                summary.choices.insert(model.clone());
                if u.model.as_ref().is_some_and(|m| m != &model) {
                    continue;
                }
                let custom = u.prices.get(&model).copied();
                let cost = summary.total.add(row, custom);
                summary
                    .providers
                    .entry(row.agent.clone())
                    .or_default()
                    .add(row, custom);
                summary.models.entry(model).or_default().add(row, custom);
                if let Some(i) = u.period.index(start, row.hour)
                    && let Some(bucket) = summary.buckets.get_mut(i)
                {
                    let before = bucket.0;
                    bucket.0 = [row.input, row.output, row.cache_read, row.cache_write]
                        .into_iter()
                        .fold(before, u64::saturating_add);
                    if let Some(cost) = cost {
                        bucket.1 += cost;
                        summary.costs_missing.remove(&i);
                    } else if before == 0 {
                        summary.costs_missing.insert(i);
                    }
                }
            }
        }
        let multiple = u.hosts().count() > 1;
        summary.reports = plans
            .into_values()
            .map(|(mut p, hosts)| {
                if multiple {
                    p.source = format!("{} · {}", hosts.join(", "), p.source);
                }
                p
            })
            .collect();
        summary
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn usage() -> Usage {
        let now = Local
            .with_ymd_and_hms(2026, 12, 25, 11, 45, 0)
            .single()
            .unwrap()
            .timestamp_millis();
        let hosts = sample::hosts(now, Period::Week.start(now), now - DAY);
        Usage {
            now,
            hosts,
            ..Default::default()
        }
    }

    #[test]
    fn hourly_range_includes_current_utc_hour_daily_ranges_start_on_local_dates() {
        let u = usage();
        assert_eq!(
            Period::Hours.start(u.now),
            u.now.div_euclid(HOUR) * HOUR - 23 * HOUR
        );
        for (period, count) in [
            (Period::Today, 1),
            (Period::Week, 7),
            (Period::Month, 30),
            (Period::Quarter, 90),
        ] {
            let from = period.start(u.now);
            assert_eq!(local(from).format("%H:%M:%S").to_string(), "00:00:00");
            assert_eq!(
                local(u.now).date_naive() - Days::new(count - 1),
                local(from).date_naive()
            );
        }
    }

    #[test]
    fn plans_dedupe_only_verified_accounts_and_quotas_follow_selected_providers() {
        let mut u = usage();
        u.rebuild();
        assert_eq!(u.summary.reports.len(), 1);
        assert!(u.summary.reports[0].source.contains("sample-runner"));
        let plan = &mut u
            .hosts
            .get_mut("sample-runner")
            .unwrap()
            .report
            .as_mut()
            .unwrap()
            .plans[0];
        plan.error = Some("Credentials expired".into());
        u.rebuild();
        assert_eq!(u.summary.reports.len(), 2);
        u.agent = Some("claude".into());
        u.rebuild();
        assert!(u.summary.reports.is_empty());
        assert_eq!(u.summary.models.len(), 1);
        u.scope = Some("".into());
        u.rebuild();
        assert!(u.summary.models.is_empty());
    }

    #[test]
    fn costs_prefer_overrides_then_reported_values_then_reference_rates() {
        let mut u = usage();
        let model = Model("codex".into(), "gpt-6.3-astra".into());
        u.hosts.remove("sample-runner");
        let row = Spend {
            session_id: None,
            agent: model.0.clone(),
            model: model.1.clone(),
            hour: u.now - HOUR,
            turns: 2,
            input: 1_000_000,
            output: 0,
            cache_read: 1_000_000,
            cache_write: 0,
            cost: Some(5.),
            unpriced: 1,
        };
        u.hosts.get_mut("").unwrap().spend = vec![row];
        u.rebuild();
        assert_eq!(u.summary.total.cost, 5.);
        assert_eq!(u.summary.total.unpriced, 1);
        assert_eq!(u.summary.total.hit(), Some(50.));
        assert_eq!(u.summary.total.saved(), Some(7.6));
        u.hosts.get_mut("").unwrap().spend[0].cost = None;
        u.rebuild();
        assert_eq!(u.summary.total.cost, 8.4);
        assert_eq!(u.summary.total.unpriced, 0);
        u.prices.insert(model, [12., 0., 3., 1.]);
        u.rebuild();
        assert_eq!(u.summary.total.cost, 15.);
        assert_eq!(u.summary.total.saved(), Some(9.));
        assert_eq!(
            u.summary.buckets.iter().map(|b| b.0).sum::<u64>(),
            2_000_000
        );
        assert!(!valid([0., f64::NAN, 0., 0.]));
        assert!(!valid([-1., 0., 0., 0.]));
    }
}
