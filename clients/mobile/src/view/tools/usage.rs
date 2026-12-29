use super::*;
use std::sync::LazyLock;

static RATES: LazyLock<BTreeMap<String, [f64; 4]>> = LazyLock::new(|| {
    serde_json::from_str(include_str!(
        "../../../../../crates/saturn-base/src/codex_rates.json"
    ))
    .unwrap_or_default()
});

#[derive(Default)]
struct Usage {
    tokens: [u64; 4],
    turns: u64,
    cost: f64,
    estimated: bool,
    missing: u64,
    saved: f64,
    unknown: u64,
}
impl Usage {
    fn add(&mut self, row: &Value) {
        let count = row["turns"].as_u64().unwrap_or_default();
        let tokens = ["input", "output", "cacheRead", "cacheWrite"]
            .map(|k| row[k].as_u64().unwrap_or_default());
        for (sum, n) in self.tokens.iter_mut().zip(tokens) {
            *sum = sum.saturating_add(n);
        }
        self.turns = self.turns.saturating_add(count);
        let rates = if row["agent"] == "codex" {
            RATES.get(field(row, "model"))
        } else {
            None
        };
        if let Some(cost) = row["cost"].as_f64() {
            self.cost += cost;
            self.missing = self
                .missing
                .saturating_add(row["unpriced"].as_u64().unwrap_or_default());
        } else if let Some(rates) = rates {
            self.cost += tokens
                .into_iter()
                .zip(rates)
                .map(|(n, rate)| n as f64 * rate / 1e6)
                .sum::<f64>();
            self.estimated = true;
        } else {
            self.missing = self.missing.saturating_add(count);
        }
        if let Some(rates) = rates {
            self.saved += tokens[2] as f64 * (rates[0] - rates[2]) / 1e6;
        } else {
            self.unknown = self.unknown.saturating_add(tokens[2]);
        }
    }

    fn tile(&self, t: Ink, name: &str) -> El {
        let [input, output, reads, writes] = self.tokens;
        let processed = self.tokens.into_iter().fold(0u64, u64::saturating_add);
        let cost = if self.turns <= self.missing {
            "Price unavailable".to_string()
        } else {
            format!(
                "USD {:.3}{}",
                self.cost,
                if self.estimated { " estimated" } else { "" }
            )
        };
        let mut tile = card(t)
            .child(title(name, t))
            .child(hint(
                format!(
                    "{} {} · {processed} tokens · {cost}",
                    self.turns,
                    if self.turns == 1 { "record" } else { "records" }
                ),
                t,
            ))
            .child(muted(
                format!("Input {input} · Output {output}\nCache reads {reads} · writes {writes}"),
                t,
            ));
        if self.missing > 0 {
            tile = tile.child(line(
                format!(
                    "{} {} without a price.",
                    self.missing,
                    if self.missing == 1 {
                        "record"
                    } else {
                        "records"
                    }
                ),
                13.,
                t.amber,
            ));
        }
        if reads > 0 {
            let hit = 100. * reads as f64 / (input as f64 + reads as f64 + writes as f64);
            let savings = if self.unknown == reads {
                "Savings unavailable".into()
            } else {
                format!("Estimated savings USD {:.3}", self.saved)
            };
            tile = tile.child(muted(
                format!(
                    "Cache hit {hit:.1}% · {savings} · {} reads without a rate",
                    self.unknown
                ),
                t,
            ));
        }
        tile
    }
}

pub(super) fn report(s: &State, t: Ink, mut view: El) -> El {
    let mut period = choices("periods");
    for (days, label) in [
        (1, "Today"),
        (0, "24 h"),
        (7, "7 d"),
        (30, "30 d"),
        (90, "90 d"),
    ] {
        period = period.child(button(
            &format!("period-{days}"),
            label,
            t,
            s.tools.days == days,
            move |s, _| {
                s.tools.days = days;
                s.tools.change_filter("model", "");
                s.reload_tools(false);
            },
        ));
    }
    view = view.child(period);
    for plan in rows(&s.tools.detail["plans"]) {
        let mut tile = card(t).child(title(field(plan, "label"), t));
        if let Some(error) = plan["error"].as_str() {
            tile = tile.child(line(error, 14., t.amber));
        }
        let windows = rows(&plan["windows"]);
        if windows.is_empty() && plan["error"].as_str().is_none() {
            tile = tile.child(muted("No usage windows reported.", t));
        }
        let billing = match plan["overageEnabled"].as_bool() {
            Some(true) => Some(("Pay-as-you-go on · Extra usage may be billed", t.amber)),
            Some(false) => Some(("Pay-as-you-go off", t.muted)),
            None if plan["providerSnapshot"] == true && !windows.is_empty() => {
                Some(("Pay-as-you-go unknown", t.amber))
            }
            _ => None,
        };
        if let Some((note, color)) = billing {
            tile = tile.child(line(note, 14., color));
        }
        let now = chrono::Utc::now().timestamp_millis();
        for window in windows {
            let name = field(window, "label");
            if window["resetsAt"].as_i64().is_some_and(|at| at <= now) {
                tile = tile.child(line(format!("{name} · Window expired"), 14., t.amber));
                continue;
            }
            let Some(used) = window["used"]
                .as_f64()
                .filter(|n| n.is_finite() && *n >= 0.)
            else {
                tile = tile.child(line(format!("{name} · Usage unavailable"), 14., t.amber));
                continue;
            };
            let mut description = format!(
                "{name} · {:.0}% used · {:.0}% left",
                used.round(),
                (100. - used).max(0.).round()
            );
            let reset = date(&window["resetsAt"]);
            if !reset.is_empty() {
                description.push_str(&format!(" · Resets {reset}"));
            }
            tile = tile.child(line(
                description,
                14.,
                if used >= 85. { t.amber } else { t.muted },
            ));
        }
        view = view.child(tile);
    }
    if s.tools.detail.is_object() && rows(&s.tools.detail["plans"]).is_empty() {
        view = view.child(muted("No plan limits reported.", t));
    }
    let mut total = Usage::default();
    let mut models = BTreeMap::<(String, String), Usage>::new();
    for row in rows(&s.tools.data) {
        let key = (field(row, "agent").into(), field(row, "model").into());
        models.entry(key).or_default().add(row);
        total.add(row);
    }
    if models.is_empty() {
        if s.tools.data.is_array() {
            view = view.child(muted("No activity in this period.", t));
        }
        return view;
    }
    let choices = std::iter::once(("".into(), "All models".into()))
        .chain(
            models
                .keys()
                .map(|(agent, model)| (format!("{agent}\n{model}"), format!("{agent} · {model}"))),
        )
        .collect();
    view = view.child(filter(s, t, "model", choices));
    let selected = s.tools.filter("model");
    if selected.is_empty() {
        view = view.child(total.tile(t, "Total"));
    }
    for ((agent, model), usage) in models {
        if selected.is_empty() || selected == format!("{agent}\n{model}") {
            view = view.child(usage.tile(t, &format!("{agent} · {model}")));
        }
    }
    view.child(muted(
        "Estimates use Saturn’s bundled reference rates where the provider omitted a price.",
        t,
    ))
}
