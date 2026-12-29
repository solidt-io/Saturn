//! Select provider data from the authenticated catalog. Opaque IDs are
//! passed back to the same daemon. Labels are display text only.
use super::*;
use crate::agents::{self, Agent};

pub(super) fn refresh(s: &State, t: Ink) -> El {
    button(
        "agent-refresh",
        if s.refreshing_agents() {
            "Refreshing…"
        } else {
            "Refresh agents and models"
        },
        t,
        false,
        |s, _| s.refresh_agents(),
    )
}

fn provider_note(a: Agent<'_>, t: Ink) -> El {
    let availability = if a.available() {
        "Available"
    } else {
        "Unavailable"
    };
    let suffix = if a.label() != a.id {
        format!(" · {}", a.id)
    } else {
        String::new()
    };
    let description = match a.message() {
        Some(message) => format!("{availability}{suffix} · {message}"),
        None => format!("{availability}{suffix}"),
    };
    line(
        description,
        13.,
        if a.available() { t.muted } else { t.amber },
    )
}

pub(super) fn editor(s: &State, machine: &MachineState, t: Ink, mut form: El) -> El {
    form = form.child(label("Chat agent", 14., 600., t.muted));
    for agent in agents::catalog(machine) {
        let id = agent.id.to_owned();
        if agent.provider() {
            let item = col()
                .min_w(0.)
                .grow(1.)
                .gap(4.)
                .child(line(agent.label(), 16., t.text))
                .child(provider_note(agent, t));
            if agent.available() {
                form = form.child(
                    press(format!("agent-{id}"), agent.label(), t, move |s, _| {
                        s.choose_agent(&id)
                    })
                    .padding(12.)
                    .w_full()
                    .fill(if s.new.agent == agent.id {
                        t.accent.alpha(0.25)
                    } else {
                        t.panel
                    })
                    .child(item),
                );
            } else {
                form = form.child(
                    col()
                        .key(format!("disabled-{id}"))
                        .radius(12.)
                        .padding(12.)
                        .w_full()
                        .fill(t.panel)
                        .child(item),
                );
            }
        } else if agent.available() {
            form = form.child(button(
                &format!("agent-{id}"),
                agent.label(),
                t,
                s.new.agent == agent.id,
                move |s, _| s.choose_agent(&id),
            ));
        }
    }
    form = form.child(refresh(s, t));
    let Some(agent) = s.selected_agent().filter(|a| a.available()) else {
        return form;
    };
    let model = s.new.model.text.trim();
    if agent.models().next().is_some() {
        form = form.child(button(
            "model-browse",
            if s.new.browse {
                "Close models"
            } else {
                "Choose model"
            },
            t,
            false,
            |s, tx| {
                tx.blur();
                s.new.browse ^= true;
                s.new.model_limit = 12;
            },
        ));
        if s.new.browse {
            let filter = text_input(&s.new.filter, TextStyle::new(16., 400.))
                .key("model-search")
                .label("Filter models")
                .single_line()
                .placeholder("Filter by name or model ID", t.muted)
                .color(t.text)
                .padding(10.)
                .fill(t.raised)
                .radius(11.)
                .h(46.)
                .on_edit(|s: &mut State| &mut s.new.filter);
            let mut list = col()
                .key("model-list")
                .gap(6.)
                .padding(9.)
                .w_full()
                .fill(t.panel)
                .radius(14.)
                .child(filter);
            let text = s.new.filter.text.trim().to_lowercase();
            let mut count = 0;
            for (index, id) in agent.models().enumerate() {
                let name = agent.title(id);
                if !name.to_lowercase().contains(&text) {
                    continue;
                }
                if count >= s.new.model_limit {
                    list = list.child(button("more-models", "More models", t, false, |s, _| {
                        s.new.model_limit += 24
                    }));
                    break;
                }
                count += 1;
                let id = id.to_owned();
                let selected = id == model;
                list = list.child(
                    press(format!("model-{index}"), &name, t, move |s, tx| {
                        tx.blur();
                        s.choose_model(&id);
                    })
                    .padding(11.)
                    .w_full()
                    .fill(if selected {
                        t.accent.alpha(0.22)
                    } else {
                        t.raised
                    })
                    .child(line(&name, 14., t.text)),
                );
            }
            if count == 0 {
                list = list.child(line(
                    "No matches. You can enter a model ID below.",
                    14.,
                    t.muted,
                ));
            }
            form = form.child(list);
        }
        if !model.is_empty() {
            form = form.child(line(agent.title(model), 14., t.accent).key("model-current"));
        }
    }
    let mut levels = agent.levels(model).peekable();
    if levels.peek().is_some() {
        let selected = s.effort().unwrap_or_default();
        let mut row = row().key("reasoning-levels").scroll_x().w_full().gap(6.);
        for level in std::iter::once("").chain(levels) {
            let key = level.to_owned();
            let label = if level.is_empty() { "Default" } else { level };
            row = row.child(button(
                &format!("effort-{label}"),
                label,
                t,
                selected == level,
                move |s, _| {
                    s.new.effort = (!key.is_empty())
                        .then(|| (s.new.model.text.trim().to_owned(), key.clone()));
                },
            ));
        }
        form = form
            .child(label("Reasoning", 14., 600., t.muted).key("reasoning-title"))
            .child(row);
    }
    form
}
