//! Shared accounting for CLI reports and the native desktop. Keep observed
//! amounts intact. Only a price table can split an estimate by token type.
use crate::protocol::{PlanUsage, Spend, UsageWindow};
use std::collections::BTreeMap;
use std::sync::LazyLock;

pub type Rates = [f64; 4];

pub fn valid(rates: Rates) -> bool {
    rates.iter().all(|v| (0.0..=1_000_000.).contains(v))
}

pub fn reference(agent: &str, model: &str) -> Option<Rates> {
    static RATES: LazyLock<BTreeMap<String, Rates>> = LazyLock::new(|| {
        serde_json::from_str(include_str!("codex_rates.json")).expect("bundled model prices")
    });
    if agent == "codex" {
        RATES.get(model).copied()
    } else {
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowState {
    Current,
    Expired,
    Unavailable,
}

impl UsageWindow {
    pub fn state_at(&self, now: i64) -> WindowState {
        if self.label.trim().is_empty() || !self.used.is_finite() || self.used < 0. {
            WindowState::Unavailable
        } else if self.resets_at.is_some_and(|at| at <= now) {
            WindowState::Expired
        } else {
            WindowState::Current
        }
    }

    pub fn remaining_at(&self, now: i64) -> Option<f64> {
        (self.state_at(now) == WindowState::Current).then_some((100. - self.used).max(0.))
    }
}

impl PlanUsage {
    pub fn billing_notice(&self) -> Option<&'static str> {
        match self.overage_enabled {
            Some(true) => Some("Pay-as-you-go on · Extra usage may be billed"),
            Some(false) => Some("Pay-as-you-go off"),
            None if self.provider_snapshot && !self.windows.is_empty() => {
                Some("Pay-as-you-go unknown")
            }
            None => None,
        }
    }

    /// A valid window can coexist with a warning from another source.
    pub fn status_at(&self, now: i64) -> &'static str {
        let current = self
            .windows
            .iter()
            .filter(|w| w.state_at(now) == WindowState::Current)
            .count();
        let problem = self.error.as_deref().is_some_and(|e| !e.trim().is_empty());
        if current > 0 {
            if current < self.windows.len() || problem {
                "partial"
            } else {
                "available"
            }
        } else if problem
            || self
                .windows
                .iter()
                .any(|w| w.state_at(now) == WindowState::Unavailable)
        {
            "unavailable"
        } else if self.windows.is_empty() {
            "empty"
        } else {
            "expired"
        }
    }
}

#[derive(Default, Debug)]
pub struct Totals {
    /// Input, output, cache reads and cache writes, respectively.
    pub tokens: [u64; 4],
    pub turns: u64,
    pub cost: f64,
    pub unpriced: u64,
    pub savings: f64,
    pub missing: u64,
    pub reported: f64,
    pub reported_records: u64,
    pub estimated: [f64; 4],
    pub estimated_records: u64,
    pub custom_records: u64,
}

fn sum(values: impl IntoIterator<Item = u64>) -> u64 {
    values.into_iter().fold(0, u64::saturating_add)
}

impl Totals {
    pub fn processed(&self) -> u64 {
        sum(self.tokens)
    }
    pub fn fresh(&self) -> u64 {
        let [i, o, _, w] = self.tokens;
        sum([i, o, w])
    }
    pub fn hit(&self) -> Option<f64> {
        let [i, _, r, w] = self.tokens;
        let input = i as f64 + r as f64 + w as f64;
        (input > 0.).then(|| 100. * r as f64 / input)
    }
    pub fn saved(&self) -> Option<f64> {
        (self.missing == 0 || self.missing < self.tokens[2]).then_some(self.savings)
    }

    pub fn priced(&self) -> Option<f64> {
        (self.reported_records > 0 || self.estimated_records > 0).then_some(self.cost)
    }

    /// The sum of priced records is a subtotal whenever unpriced > 0.
    /// Returns this row's contribution for corresponding chart buckets.
    pub fn add(&mut self, row: &Spend, custom: Option<Rates>) -> Option<f64> {
        let tokens = [row.input, row.output, row.cache_read, row.cache_write];
        for (sum, n) in self.tokens.iter_mut().zip(tokens) {
            *sum = sum.saturating_add(n);
        }
        let count = u64::from(row.turns);
        self.turns = self.turns.saturating_add(count);
        let custom = custom.filter(|r| valid(*r));
        let rates = custom.or_else(|| reference(&row.agent, &row.model));
        if let Some([input, _, cache, _]) = rates {
            self.savings += row.cache_read as f64 * (input - cache) / 1_000_000.;
        } else {
            self.missing = self.missing.saturating_add(row.cache_read);
        }
        let cost = if custom.is_none()
            && let Some(cost) = row.cost.filter(|c| c.is_finite() && *c >= 0.)
        {
            let absent = count.min(u64::from(row.unpriced));
            self.unpriced = self.unpriced.saturating_add(absent);
            self.reported_records = self.reported_records.saturating_add(count - absent);
            self.reported += cost;
            cost
        } else if let Some(rates) = rates {
            self.estimated_records = self.estimated_records.saturating_add(count);
            if custom.is_some() {
                self.custom_records = self.custom_records.saturating_add(count);
            }
            let mut subtotal = 0.;
            for ((part, n), rate) in self.estimated.iter_mut().zip(tokens).zip(rates) {
                let amount = n as f64 * rate / 1_000_000.;
                *part += amount;
                subtotal += amount;
            }
            subtotal
        } else {
            self.unpriced = self.unpriced.saturating_add(count);
            return None;
        };
        self.cost += cost;
        Some(cost)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn current_windows_are_distinct_from_expired_missing_and_partial_reports() {
        let mut plan:PlanUsage=serde_json::from_value(serde_json::json!({"provider":"demo","label":"Example","source":"fixture","fetchedAt":0,"windows":[]})).unwrap();
        assert_eq!(plan.overage_enabled, None);
        assert_eq!(plan.status_at(2), "empty");
        plan.error = Some("Credentials expired".into());
        assert_eq!(plan.status_at(2), "unavailable");
        plan.windows.push(UsageWindow {
            label: "week".into(),
            used: 87.,
            resets_at: Some(3),
        });
        assert_eq!(plan.status_at(2), "partial");
        assert_eq!(plan.windows[0].remaining_at(2), Some(13.));
        plan.error = None;
        assert_eq!(plan.status_at(2), "available");
        assert_eq!(plan.status_at(3), "expired");
        assert_eq!(plan.windows[0].remaining_at(3), None);
        plan.windows[0].used = 121.;
        assert_eq!(plan.windows[0].remaining_at(2), Some(0.));
        plan.windows[0].used = f64::NAN;
        assert_eq!(plan.status_at(2), "unavailable");
    }

    #[test]
    fn reported_subtotal_is_never_priced_twice_or_assigned_to_token_categories() {
        let mut sum = Totals::default();
        let mut row = Spend {
            agent: "codex".into(),
            model: "gpt-6.3-astra".into(),
            session_id: None,
            hour: 0,
            turns: 2,
            input: 1_000_000,
            output: 1_000_000,
            cache_read: 1_000_000,
            cache_write: 1_000_000,
            cost: Some(3.),
            unpriced: 1,
        };
        assert_eq!(sum.add(&row, None), Some(3.));
        assert_eq!(sum.reported, 3.);
        assert_eq!(sum.estimated, [0.; 4]);
        assert_eq!(sum.unpriced, 1);
        assert_eq!(sum.add(&row, Some([2., 4., 1., 3.])), Some(10.));
        assert_eq!(sum.custom_records, 2);
        row.cost = None;
        sum.add(&row, None);
        assert_eq!(sum.estimated, [10., 44., 1.4, 13.]);
        assert_eq!(sum.reported_records, 1);
        assert_eq!(sum.estimated_records, 4);
        assert_eq!(sum.priced(), Some(71.4));
        row.agent = "other".into();
        assert_eq!(sum.add(&row, None), None);
        assert_eq!(sum.unpriced, 3);
        assert_eq!(sum.missing, 1_000_000);
        assert_eq!(sum.priced(), Some(71.4));
        let mut unknown = Totals::default();
        unknown.add(&row, None);
        assert_eq!(unknown.priced(), None);
        assert_eq!(unknown.saved(), None);
    }
}
