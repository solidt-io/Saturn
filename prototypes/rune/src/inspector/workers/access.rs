use super::*;

fn projects(s: &State, machine: &str) -> Vec<(String, String)> {
    s.projects
        .iter()
        .filter_map(|p| raw_id(s, machine, &p.id).map(|id| (id.to_owned(), p.name.clone())))
        .collect()
}

fn default_target(s: &State, name: &str) -> Option<Target> {
    let ui = &s.inspector.workers;
    let agent = ui.agents.get(name)?.first()?;
    let (project_id, _) = projects(s, name).into_iter().next()?;
    Some(Target {
        machine: name.into(),
        project_id,
        agent: agent.name.clone(),
        model: agent.models.first().cloned().unwrap_or_default(),
        limit: 4,
        followups: false,
        max_cpu: None,
        min_free_mib: 0,
    })
}

fn toggle(s: &mut State, name: &str) {
    if s.inspector.workers.writing || s.inspector.workers.saved.is_none() {
        return;
    }
    let next = default_target(s, name);
    let ui = &mut s.inspector.workers;
    ui.picker = None;
    if ui.target(name).is_some() {
        ui.draft.retain(|t| t.machine != name);
        if ui.destination.as_deref() == Some(name) {
            ui.destination = None;
        }
    } else if ui.available(name)
        && let Some(target) = next
    {
        ui.draft.push(target);
    }
}

fn choose(s: &mut State, name: &str, field: &str, value: &str) {
    let ui = &mut s.inspector.workers;
    if ui.writing {
        return;
    }
    let Some(target) = ui.draft.iter_mut().find(|t| t.machine == name) else {
        return;
    };
    match field {
        "project" => target.project_id = value.to_owned(),
        "agent" => {
            let Some(agent) = ui
                .agents
                .get(name)
                .and_then(|list| list.iter().find(|a| a.name == value))
            else {
                return;
            };
            target.agent = value.to_owned();
            target.model = agent.models.first().cloned().unwrap_or_default();
        }
        "model" => target.model = value.to_owned(),
        "limit" => {
            if let Ok(v @ 1..=32) = value.parse::<usize>() {
                target.limit = v;
            }
        }
        "cpu" => target.max_cpu = value.parse::<u8>().ok().filter(|v| *v != 0),
        "memory" => {
            if let Ok(v) = value.parse() {
                target.min_free_mib = v;
            }
        }
        "followups" => target.followups = !target.followups,
        _ => {}
    }
    ui.picker = None;
}

fn options(s: &State, target: &Target, field: &str) -> (String, Vec<(String, String)>) {
    let ui = &s.inspector.workers;
    let agents = ui
        .agents
        .get(&target.machine)
        .map_or(&[][..], Vec::as_slice);
    match field {
        "project" => (target.project_id.clone(), projects(s, &target.machine)),
        "agent" => (
            target.agent.clone(),
            agents
                .iter()
                .map(|a| (a.name.clone(), a.name.clone()))
                .collect(),
        ),
        "model" => {
            let models = agents
                .iter()
                .find(|a| a.name == target.agent)
                .into_iter()
                .flat_map(|a| a.models.iter());
            (
                target.model.clone(),
                std::iter::once(("".into(), "Default model".into()))
                    .chain(models.map(|m| (m.clone(), m.clone())))
                    .collect(),
            )
        }
        "limit" => (
            target.limit.to_string(),
            (1..=32).map(|n| (n.to_string(), n.to_string())).collect(),
        ),
        "cpu" => (
            target.max_cpu.unwrap_or_default().to_string(),
            [0, 50, 60, 70, 80, 85, 90, 95, 100]
                .into_iter()
                .map(|n| {
                    (
                        n.to_string(),
                        if n == 0 {
                            "No limit".into()
                        } else {
                            format!("{n}%")
                        },
                    )
                })
                .collect(),
        ),
        "memory" => (
            target.min_free_mib.to_string(),
            [0, 1, 2, 4, 8, 16, 32, 64]
                .into_iter()
                .map(|n| {
                    (
                        (n * 1024).to_string(),
                        if n == 0 {
                            "No minimum".into()
                        } else {
                            format!("{n} GiB")
                        },
                    )
                })
                .collect(),
        ),
        _ => (String::new(), vec![]),
    }
}

fn fields(
    s: &State,
    target: &Target,
    idx: usize,
    fields: [(&'static str, &'static str); 3],
    compact: bool,
) -> El {
    let ui = &s.inspector.workers;
    let t = &s.theme;
    let mut list = if compact { col() } else { row() }.w_full().gap(10.);
    let mut choices = None;
    for (field, title) in fields {
        let token = (target.machine.clone(), field);
        let selected = ui.picker.as_ref() == Some(&token);
        let (value, items) = options(s, target, field);
        let selected_name = items
            .iter()
            .find(|(id, _)| id == &value)
            .map_or(value.as_str(), |(_, name)| name.as_str());
        let control = view::selector(&format!("worker-{idx}-{field}"), selected_name, t, selected)
            .on_press(move |s: &mut State| {
                let ui = &mut s.inspector.workers;
                if !ui.writing {
                    ui.picker = (!selected).then(|| token.clone());
                }
            });
        let item = col()
            .min_w(0.)
            .gap(4.)
            .child(small(title, t))
            .child(control);
        list = list.child(if compact {
            item.w_full()
        } else {
            item.w(0.).grow(1.)
        });
        if selected {
            let mut menu = col()
                .key("worker-options")
                .role("listbox")
                .label(title)
                .max_h(165.)
                .gap(2.)
                .padding(6.)
                .fill(c(t.elevated))
                .radius(9.)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                });
            for (i, (id, name)) in items.into_iter().enumerate() {
                let machine = target.machine.clone();
                let mut option = row()
                    .key(format!("worker-choice-{i}"))
                    .role("option")
                    .label(name.clone())
                    .focusable(true)
                    .items_center()
                    .h(28.)
                    .gap(6.)
                    .px(8.)
                    .radius(6.)
                    .hover(c(t.hover))
                    .child(label(name, 12.5, 500., t.text).grow(1.).truncate());
                if value == id {
                    option = option.child(icon("check", 13., t.accent));
                }
                menu = menu
                    .child(option.on_press(move |s: &mut State| choose(s, &machine, field, &id)));
            }
            choices = Some(menu);
        }
    }
    let body = col().gap(4.).child(list);
    if let Some(menu) = choices {
        body.child(menu)
    } else {
        body
    }
}

impl Capacity {
    fn status(&self, t: &Target) -> (String, bool) {
        let slots = t.limit.saturating_sub(self.active);
        let reason = if slots == 0 {
            Some("Active chat limit reached")
        } else if let Some(limit) = t.max_cpu
            && self.cpu.is_none_or(|cpu| cpu >= limit as f64)
        {
            Some(if self.cpu.is_none() {
                "CPU unknown"
            } else {
                "CPU at or above limit"
            })
        } else if t.min_free_mib > 0 && self.free_mib.is_none_or(|free| free < t.min_free_mib) {
            Some(if self.free_mib.is_none() {
                "Memory unknown"
            } else {
                "Below memory minimum"
            })
        } else {
            None
        };
        if let Some(reason) = reason {
            (reason.into(), false)
        } else {
            (
                format!("{slots} open slot{}", if slots == 1 { "" } else { "s" }),
                true,
            )
        }
    }
}

fn capacity(t: &Appearance, target: &Target, load: &Capacity) -> El {
    let (status, ready) = load.status(target);
    let cpu = load
        .cpu
        .map_or("CPU unknown".into(), |cpu| format!("CPU {cpu:.0}%"));
    let free = load.free_mib.map_or("Memory unknown".into(), |n| {
        format!("{:.1} GiB free", n as f64 / 1024.)
    });
    row()
        .items_center()
        .gap(8.)
        .child(
            el().size(7., 7.)
                .radius(4.)
                .fill(c(if ready { t.idle } else { t.waiting })),
        )
        .child(label(status, 12., 550., t.text))
        .child(small(format!("{} active · {cpu} · {free}", load.active), t).shrink())
}

fn history(t: &Appearance, target: &Target, samples: Option<&Vec<Sample>>) -> El {
    let Some(rows) = samples else {
        return small("Loading resource history…", t);
    };
    if rows.is_empty() {
        return small("No measurements this hour.", t);
    }
    let mut body = col().gap(7.).padding(10.).fill(c(t.panel)).radius(8.);
    let period = |sample: &Sample| {
        chrono::DateTime::from_timestamp_millis(sample.at).map_or_else(String::new, |dt| {
            dt.with_timezone(&chrono::Local).format("%H:%M").to_string()
        })
    };
    body = body.child(small(
        format!(
            "Resource history · {} – {}",
            period(&rows[0]),
            period(&rows[rows.len() - 1])
        ),
        t,
    ));
    for (name, cpu) in [("CPU", true), ("Free memory", false)] {
        let mut bars = row().items_end().gap(1.).h(48.).min_w(0.).grow(1.);
        for sample in rows.iter().rev().take(96).rev() {
            let free = sample.mem_total.saturating_sub(sample.mem_used);
            let load = if cpu {
                sample.cpu / 100.
            } else {
                free as f64 / sample.mem_total.max(1) as f64
            };
            let blocked = if cpu {
                target.max_cpu.is_some_and(|max| sample.cpu >= max as f64)
            } else {
                free / 1_048_576 < target.min_free_mib
            };
            bars = bars.child(
                el().w(0.)
                    .grow(1.)
                    .h((load as f32 * 46.).clamp(1., 46.))
                    .fill(c(if blocked {
                        t.waiting
                    } else if cpu {
                        t.accent
                    } else {
                        t.working
                    })),
            );
        }
        body = body.child(
            row()
                .gap(8.)
                .items_center()
                .child(small(name, t).w(94.))
                .child(bars),
        );
    }
    body.child(small(
        "Amber bars mark measurements outside the selected limits.",
        t,
    ))
}

fn host(s: &State, name: &str, index: usize, compact: bool) -> El {
    let t = &s.theme;
    let ui = &s.inspector.workers;
    let target = ui.target(name);
    let enabled = target.is_some();
    let direct = s.machines.iter().any(|m| m.key == name && m.online);
    let status = if !ui.available(name) {
        "Offline"
    } else if !direct {
        "No desktop connection"
    } else if projects(s, name).is_empty() {
        "No projects"
    } else if !ui.agents.contains_key(name) {
        "Loading agents…"
    } else if ui.agents[name].is_empty() {
        "No chat agents"
    } else {
        "Online"
    };
    let name_owned = name.to_owned();
    let mut heading = row()
        .items_center()
        .gap(10.)
        .child(icon("laptop", 16., t.muted))
        .child(label(name, 14., 600., t.text).truncate().shrink())
        .child(small(status, t))
        .child(spring());
    if ui.saved.is_some() && (enabled || status == "Online") {
        heading = heading.child(
            button(
                format!("worker-{index}-access"),
                if enabled { "Remove" } else { "Allow" },
                t,
                !enabled,
            )
            .on_press(move |s: &mut State| toggle(s, &name_owned)),
        );
    }
    let mut card = panel(t).child(heading);
    let Some(target) = target else { return card };
    if !ui.available(name) || !direct {
        return card.child(small(
            format!(
                "{} · {} · {}",
                target.project_id, target.agent, target.model
            ),
            t,
        ));
    }
    card = card.child(fields(
        s,
        target,
        index,
        [
            ("project", "Project"),
            ("agent", "Agent"),
            ("model", "Model"),
        ],
        compact,
    ));
    card = card.child(fields(
        s,
        target,
        index,
        [
            ("limit", "Active chat limit"),
            ("cpu", "Start below CPU"),
            ("memory", "Minimum available memory"),
        ],
        compact,
    ));
    if let Some(load) = ui.capacity.get(name) {
        card = card.child(capacity(t, target, load));
    }
    let expanded = ui.showing_history.as_deref() == Some(name);
    let name_owned = name.to_owned();
    let title = if expanded {
        "Hide resource history"
    } else {
        "Show resource history"
    };
    card = card.child(row().child(
        button(format!("worker-{index}-history"), title, t, false).on_press(
            move |s: &mut State, tx: &mut Tx| {
                s.inspector.workers.showing_history = (!expanded).then(|| name_owned.clone());
                refresh(s, tx);
            },
        ),
    ));
    if expanded {
        card = card.child(history(t, target, ui.history.get(name)));
    }
    let name_owned = name.to_owned();
    card.child(
        view::check(
            format!("worker-{index}-followups"),
            "Allow this chat to send follow-ups to idle workers on this machine",
            t,
            target.followups,
        )
        .on_press(move |s: &mut State| choose(s, &name_owned, "followups", "")),
    )
}

pub(super) fn render(s: &State, compact: bool) -> El {
    let ui = &s.inspector.workers;
    let t = &s.theme;
    let mut body=col().gap(12.).w_full()
        .child(small("Choose machines signed into your own accounts. This chat may send prompts and read replies. Workers run in Ask mode in separate worktrees. Local edits stay here.",t));
    if ui.hosts.is_empty() {
        body = body.child(panel(t).child(small(
            if ui.saved.is_none() {
                "Checking worker access…"
            } else {
                "Enable Saturn Hub and add your personal machines in Settings → Environments."
            },
            t,
        )));
    }
    for (i, h) in ui.hosts.iter().enumerate() {
        body = body.child(host(s, &h.name, i, compact));
    }
    for (i, target) in ui.draft.iter().enumerate() {
        if !ui.hosts.iter().any(|h| h.name == target.machine) {
            body = body.child(host(s, &target.machine, i + ui.hosts.len(), compact));
        }
    }
    body=body.child(small("Limits include active chats and pending approvals. Machines wait if a required measurement is missing. Grants expire when the Hub restarts. Saving pauses queued jobs and leaves running sessions alone.",t));
    body.child(queue::direct(s))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn threshold_logic_matches_the_scheduler_at_the_boundaries() {
        let mut t = Target {
            machine: "host".into(),
            project_id: "p".into(),
            agent: "a".into(),
            model: String::new(),
            limit: 2,
            followups: false,
            max_cpu: Some(80),
            min_free_mib: 1024,
        };
        let mut c = Capacity {
            active: 1,
            cpu: Some(79.9),
            free_mib: Some(1024),
        };
        assert!(c.status(&t).1);
        c.cpu = Some(80.);
        assert!(!c.status(&t).1);
        c.cpu = None;
        assert!(!c.status(&t).1);
        t.max_cpu = None;
        assert!(c.status(&t).1);
        c.free_mib = None;
        assert!(!c.status(&t).1);
        t.min_free_mib = 0;
        assert!(c.status(&t).1);
        c.active = 2;
        assert!(!c.status(&t).1);
    }
}
