//! Individual provider totals and the source of each amount. Never invent
//! per-token charges when an API only returned a subtotal.
use super::*;

fn precise(value: f64) -> String {
    if value > 0. && value < 0.000001 {
        return "<$0.000001".into();
    }
    let mut value = format!("${value:.6}");
    while value.ends_with('0') && value.len() - value.find('.').unwrap_or(0) > 3 {
        value.pop();
    }
    value
}

pub(super) fn records(n: u64) -> String {
    format!("{n} {}", if n == 1 { "record" } else { "records" })
}

fn summary(total: &data::Totals) -> String {
    let [input, output, read, write] = total.tokens;
    let cost = total
        .priced()
        .map(precise)
        .unwrap_or_else(|| "Unavailable".into());
    format!(
        "{cost} · {} · Input {input} · Output {output} · Cache read {read} · Cache write {write} · {} unpriced",
        records(total.turns),
        total.unpriced
    )
}

fn amounts(t: &Appearance, name: &str, total: &data::Totals, key: &str, head: bool) -> El {
    let details = summary(total);
    let mut item = col()
        .key(key.to_owned())
        .label(format!("{name} · {details}"))
        .role("group")
        .w_full()
        .gap(6.)
        .padding(12.);
    item = item.child(
        row()
            .w_full()
            .center_y()
            .gap(8.)
            .child(
                label(name, 13., 600., t.text)
                    .grow(1.)
                    .shrink()
                    .min_w(0.)
                    .wrap_anywhere(),
            )
            .child(label(
                total
                    .priced()
                    .map(precise)
                    .unwrap_or_else(|| "No price".into()),
                14.,
                600.,
                if head { t.accent } else { t.text },
            )),
    );
    let mut detail = row().w_full().flex_wrap().gap(12.);
    for ((name, count), estimate) in KINDS.into_iter().zip(total.tokens).zip(total.estimated) {
        let cost = if total.estimated_records > 0 {
            format!(" · {}", precise(estimate))
        } else {
            String::new()
        };
        detail = detail.child(
            col()
                .grow(1.)
                .min_w(145.)
                .gap(3.)
                .child(label(name, 12., 500., t.muted))
                .child(
                    label(format!("{count}{cost}"), 13., 500., t.text)
                        .selectable(true)
                        .wrap(),
                ),
        );
    }
    item = item.child(detail);
    let mut notes = Vec::new();
    if total.reported_records > 0 {
        notes.push(format!(
            "Provider reported {} across {}",
            precise(total.reported),
            records(total.reported_records)
        ));
    }
    if total.estimated_records > 0 {
        notes.push(format!(
            "Estimated {} across {}",
            precise(total.estimated.iter().sum()),
            records(total.estimated_records)
        ));
    }
    if total.custom_records > 0 {
        notes.push(format!("Custom rates on {}", records(total.custom_records)));
    }
    if total.unpriced > 0 {
        notes.push(format!(
            "Excluded {} without a price",
            records(total.unpriced)
        ));
    }
    if !notes.is_empty() {
        let text = notes.join(" · ");
        item = item.child(
            label(
                &text,
                12.,
                400.,
                if total.unpriced > 0 {
                    t.waiting
                } else {
                    t.muted
                },
            )
            .key(format!("{key}-source"))
            .label(text)
            .wrap(),
        );
    }
    item
}

pub(super) fn breakdown(s: &State) -> El {
    let u = &s.usage;
    let t = &s.theme;
    let mut card = group(t).child(
        button("usage-breakdown", "Cost breakdown", t)
            .w_full()
            .h(42.)
            .px(14.)
            .gap(8.)
            .child(icon(
                if u.breakdown { "chev-d" } else { "chev-r" },
                12.,
                t.muted,
            ))
            .child(label("Cost breakdown", 13., 600., t.text))
            .child(spring())
            .child(
                label(
                    format!(
                        "{} {} · {} {}",
                        u.summary.providers.len(),
                        if u.summary.providers.len() == 1 {
                            "provider"
                        } else {
                            "providers"
                        },
                        u.summary.models.len(),
                        if u.summary.models.len() == 1 {
                            "model"
                        } else {
                            "models"
                        }
                    ),
                    12.,
                    400.,
                    t.muted,
                )
                .shrink()
                .truncate(),
            )
            .on_press(|s: &mut State| s.usage.breakdown = !s.usage.breakdown),
    );
    if !u.breakdown {
        return card;
    }
    card=card.child(line().child(hint("Token counts include all records. Amounts beside each count cover rate estimates only. Reported costs remain separate because providers may supply a single total.",t).shrink()));
    for (p, (agent, total)) in u.summary.providers.iter().enumerate() {
        card = card.child(sep(t)).child(amounts(
            t,
            agent,
            total,
            &format!("usage-provider-cost-{p}"),
            true,
        ));
        for (i, (model, cost)) in u
            .summary
            .models
            .iter()
            .enumerate()
            .filter(|(_, (model, _))| &model.0 == agent)
        {
            card = card.child(
                amounts(
                    t,
                    &model.title(),
                    cost,
                    &format!("usage-model-cost-{i}"),
                    false,
                )
                .fill(c(t.background).alpha(0.35))
                .pl(28.),
            );
        }
    }
    card
}

pub(super) fn total_label(total: &data::Totals) -> String {
    summary(total)
}
