//! Provider budgets are account limits. Keep these out of token context and
//! never use usage.changed for another machine, even if it runs the same agent.
use super::*;
use crate::style::{c, icon, label};
use rune_ui::{El, row};
use saturn_base::{
    meter::WindowState,
    protocol::{ChatDriver, PlanUsage, SessionView},
};

#[derive(Default)]
pub(super) struct Budget {
    machine: String,
    provider: String,
    report: Option<PlanUsage>,
    online: bool,
    pending: bool,
    next: f64,
    request: u64,
}

fn owner(s: &State) -> Option<(&str, &str)> {
    let chat = s.active().filter(|chat| {
        chat.driver == Some(ChatDriver::Provider) && chat.view == SessionView::Chat
    })?;
    Some((s.machine(&chat.id), chat.agent.as_deref()?))
}

impl Budget {
    fn accepts(&self, machine: &str, provider: &str) -> bool {
        self.machine == machine && self.provider == provider
    }

    fn set(&mut self, usage: Option<&Report>) {
        self.report = usage
            .and_then(|report| report.plans.iter().find(|p| p.provider == self.provider))
            .cloned();
        self.pending = false;
    }

    fn summary(&self, now: i64) -> (String, bool) {
        if !self.online {
            return ("Plan limits unavailable while offline".into(), false);
        }
        let Some(plan) = &self.report else {
            return (
                if self.pending {
                    "Loading plan limits…"
                } else {
                    "No plan limits reported"
                }
                .into(),
                false,
            );
        };
        let mut parts = Vec::new();
        let mut warning = plan.error.is_some();
        for window in &plan.windows {
            let name = match window.label.as_str() {
                "month" => "Monthly",
                "week" => "Weekly",
                s => s,
            };
            parts.push(match window.state_at(now) {
                WindowState::Current => {
                    warning |= window.used >= 85.;
                    format!("{name} {:.0}% used", window.used.round())
                }
                WindowState::Expired => format!("{name} expired"),
                WindowState::Unavailable => format!("{name} unavailable"),
            });
        }
        if plan.error.is_some() {
            parts.push("Some limits unavailable".into());
        }
        if parts.is_empty() {
            parts.push("No plan limits reported".into());
        }
        if let Some(billing) = plan.billing_notice() {
            warning |= plan.overage_enabled != Some(false);
            parts.push(billing.into());
        }
        (parts.join("   ·   "), warning)
    }
}

pub(super) fn changed(s: &mut State, machine: &str, usage: &Report) {
    let budget = &mut s.usage.budget;
    if budget.machine == machine && budget.online && !budget.provider.is_empty() {
        // A live announcement supersedes any pending cached-only read.
        budget.request = budget.request.wrapping_add(1);
        budget.set(Some(usage));
    }
}

pub(super) fn tick(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    let Some((machine, provider)) = owner(s).filter(|_| s.page.is_empty() && !s.sample) else {
        if !s.usage.budget.provider.is_empty() {
            s.usage.budget = Budget {
                request: s.usage.budget.request.wrapping_add(1),
                ..Default::default()
            };
        }
        return false;
    };
    let online = s.machines.iter().any(|m| m.key == machine && m.online);
    let same = s.usage.budget.accepts(machine, provider) && s.usage.budget.online == online;
    if same && (!online || s.usage.budget.pending || s.usage.budget.next > now) {
        if online && s.usage.budget.next > now {
            tx.wake_at(s.usage.budget.next);
        }
        return false;
    }
    let machine = machine.to_owned();
    let provider = provider.to_owned();
    let budget = &mut s.usage.budget;
    if !same {
        budget.report = None;
    }
    budget.online = online;
    budget.machine = machine.clone();
    budget.provider = provider.clone();
    budget.request = budget.request.wrapping_add(1);
    budget.pending = online;
    if !online {
        return true;
    }
    let ticket = budget.request;
    budget.next = now + 60.;
    tx.wake_at(budget.next);
    let host = machine.clone();
    s.request(
        &machine,
        "usage.get",
        json!({"cachedOnly":true}),
        move |s, result, _| {
            let budget = &mut s.usage.budget;
            if ticket != budget.request || !budget.accepts(&host, &provider) {
                return;
            }
            let report = result
                .ok()
                .and_then(|v| serde_json::from_value::<Report>(v).ok());
            budget.set(report.as_ref());
        },
    );
    true
}

pub(crate) fn composer(s: &State) -> Option<El> {
    let (machine, provider) = owner(s)?;
    let t = &s.theme;
    let budget = &s.usage.budget;
    let (summary, warning) = if budget.accepts(machine, provider) {
        budget.summary(Local::now().timestamp_millis())
    } else {
        ("Loading plan limits…".into(), false)
    };
    let color = if warning { t.waiting } else { t.muted };
    let text = format!("{summary} · Open usage");
    Some(
        row()
            .key("chat-budget")
            .role("button")
            .label(text)
            .focusable(true)
            .w_full()
            .min_w(0.)
            .center_y()
            .gap(6.)
            .py(3.)
            .radius(6.)
            .hover(c(t.hover))
            .child(icon("usage", 14., color))
            .child(
                label(summary, t.small_font, 500., color)
                    .grow(1.)
                    .min_w(0.)
                    .shrink()
                    .wrap_anywhere(),
            )
            .child(icon("chev-r", 11., t.muted))
            .on_press(|s: &mut State, tx: &mut Tx| {
                let Some((machine, provider)) = owner(s) else {
                    return;
                };
                let (machine, provider) = (machine.to_owned(), provider.to_owned());
                let u = &mut s.usage;
                u.scope = Some(machine);
                u.agent = Some(provider);
                u.model = None;
                u.session = None;
                u.tab = Tab::Agents;
                s.dispatch("usage", tx);
                tx.scroll_into_view("usage-limits");
            }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn weekly_monthly_and_explicit_billing_state_survive_context_changes() {
        let mut budget = Budget {
            online: true,
            ..Default::default()
        };
        budget.report = Some(
            serde_json::from_value(json!({
                "provider":"mistral-vibe","label":"Mistral Vibe","source":"fixture","fetchedAt":0,
                "overageEnabled":true,"providerSnapshot":true,
                "windows":[{"label":"month","used":20.5},{"label":"week","used":85,"resetsAt":20}]
            }))
            .unwrap(),
        );
        let (caption, warn) = budget.summary(10);
        assert!(
            warn && caption.contains("Monthly 21% used")
                && caption.contains("Weekly 85% used")
                && caption.contains("may be billed")
        );
        budget.report.as_mut().unwrap().overage_enabled = Some(false);
        let (caption, warn) = budget.summary(20);
        assert!(
            !warn && caption.contains("Weekly expired") && caption.contains("Pay-as-you-go off")
        );
        budget.report.as_mut().unwrap().overage_enabled = None;
        assert!(budget.summary(20).0.contains("Pay-as-you-go unknown"));
        budget.set(None);
        assert!(!budget.summary(20).0.contains("Pay-as-you-go"));
    }
}
