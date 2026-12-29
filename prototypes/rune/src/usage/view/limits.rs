use super::*;
use saturn_base::meter::WindowState;

pub(super) fn limits(s: &State) -> El {
    let u = &s.usage;
    let t = &s.theme;
    let mut cards = group(t).radius(10.);
    let mut count = 0;
    for (i, (_, host)) in u.hosts().enumerate() {
        let text = if let Some(error) = &host.error {
            format!("{} · Plan limits unavailable · {error}", host.name)
        } else if host.report_pending {
            format!(
                "{} · {} plan limits…",
                host.name,
                if host.report.is_some() {
                    "Refreshing"
                } else {
                    "Loading"
                }
            )
        } else {
            continue;
        };
        let color = if host.error.is_some() {
            t.waiting
        } else {
            t.muted
        };
        cards = cards.child(
            line().child(
                label(&text, 12., 500., color)
                    .shrink()
                    .wrap_anywhere()
                    .key(format!("usage-report-status-{i}"))
                    .role("status")
                    .label(text),
            ),
        );
        count += 1;
    }
    if u.summary.reports.is_empty() && count == 0 {
        cards =
            cards.child(line().child(hint("No plan limits reported.", t).key("usage-no-plans")));
    }
    for (i, plan) in u.summary.reports.iter().enumerate() {
        if i + count > 0 {
            cards = cards.child(sep(t));
        }
        let mut source = String::new();
        if !plan.source.is_empty() {
            source.push_str(&plan.source);
        }
        if plan.fetched_at > 0 {
            if !source.is_empty() {
                source.push_str(" · ");
            }
            source.push_str(&data::local(plan.fetched_at).format("%H:%M").to_string());
        }
        let status = plan.status_at(u.now);
        let mut title = line()
            .key(format!("usage-plan-{i}"))
            .role("group")
            .label(format!("{} · {status}", plan.label))
            .child(label(&plan.label, 13., 600., t.text).shrink().wrap());
        if status != "available" && status != "empty" {
            title = title.child(
                label(status, 11., 600., t.waiting)
                    .px(7.)
                    .py(3.)
                    .radius(6.)
                    .fill(c(t.waiting).alpha(0.12)),
            );
        }
        cards = cards.child(
            title
                .child(spring())
                .child(label(source, 12., 400., t.dim).shrink().truncate()),
        );
        if let Some(error) = plan.error.as_ref().filter(|msg| !msg.trim().is_empty()) {
            cards = cards.child(
                line().child(
                    label(error, 12., 400., t.error)
                        .shrink()
                        .wrap_anywhere()
                        .key(format!("usage-plan-error-{i}"))
                        .label(error),
                ),
            );
        } else if plan.windows.is_empty() {
            cards =
                cards.child(line().child(
                    hint("No usage windows reported.", t).key(format!("usage-plan-empty-{i}")),
                ));
        }
        if let Some(note) = plan.billing_notice() {
            let warn = plan.overage_enabled != Some(false);
            cards = cards.child(
                line().child(
                    label(note, 12., 500., if warn { t.waiting } else { t.muted })
                        .key(format!("usage-overage-{i}"))
                        .label(note)
                        .shrink()
                        .wrap(),
                ),
            );
        }
        for (n, w) in plan.windows.iter().enumerate() {
            let key = format!("usage-window-{i}-{n}");
            cards = cards.child(sep(t));
            if let Some(remaining) = w.remaining_at(u.now) {
                cards = cards.child(meter(s, w).key(key).role("group").label(format!(
                    "{} · {} · {:.0}% used · {:.0}% left",
                    plan.label,
                    w.label,
                    w.used.round(),
                    remaining.round()
                )));
            } else {
                let status = if w.state_at(u.now) == WindowState::Expired {
                    "Window expired · Refresh for updated limits"
                } else {
                    "Usage unavailable"
                };
                cards = cards.child(
                    line()
                        .key(key)
                        .role("status")
                        .label(format!("{} · {} · {status}", plan.label, w.label))
                        .child(label(&w.label, 12., 400., t.text))
                        .child(spring())
                        .child(label(status, 12., 500., t.waiting).shrink().wrap()),
                );
            }
        }
    }
    col()
        .key("usage-limits")
        .w_full()
        .gap(14.)
        .pt(10.)
        .child(label("Plan limits", 13., 600., t.text))
        .child(cards)
}
