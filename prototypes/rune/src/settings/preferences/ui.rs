use super::*;
use controls::{choice, group, link, pill, section};
use saturn_base::protocol::{ChatDriver, PluginKind};

fn row_label(t: &Appearance, title: &str, hint: &str) -> El {
    col()
        .w(0.)
        .min_w(0.)
        .grow(1.)
        .gap(4.)
        .child(label(title, 13., 550., t.text).wrap())
        .child(label(hint, 12., 400., t.muted).wrap())
}

fn toggle(s: &State, key: &'static str, title: &str) -> El {
    let t = &s.theme;
    let on = s.flag(key);
    let dot = el()
        .size(16., 16.)
        .radius(8.)
        .fill(c(if on { 0xffffff } else { t.muted }));
    let mut button = row()
        .key(format!("settings-{key}"))
        .label(format!("{title} · {}", if on { "On" } else { "Off" }))
        .role("switch")
        .focusable(true)
        .center_y()
        .w(38.)
        .h(22.)
        .radius(11.)
        .px(3.)
        .fill(c(if on { t.ink } else { t.button }))
        .border(1., c(if on { t.ink } else { t.border }))
        .on_press(move |s: &mut State, tx: &mut Tx| patch(s, key, json!(!s.flag(key)), tx));
    if on {
        button = button.child(spring());
    }
    button.child(dot)
}

fn sounds(s: &State) -> El {
    let t = &s.theme;
    let mut panel = group(t).child(label("Sounds", 14., 600., t.text));
    for (cue, key, title, hint) in [
        (
            sounds::Cue::Input,
            "sound_input",
            "When an agent needs you",
            "An approval or question is waiting.",
        ),
        (
            sounds::Cue::Done,
            "sound_done",
            "When an agent is done",
            "Skip the session you are viewing.",
        ),
    ] {
        panel = panel.child(
            row()
                .w_full()
                .gap(10.)
                .center_y()
                .child(row_label(t, title, hint))
                .child(
                    pill(t, &format!("settings-play-{key}"), "Play", false)
                        .on_press(move |s: &mut State, _: &mut Tx| sounds::play(s, cue, true)),
                )
                .child(toggle(s, key, title)),
        );
    }
    panel
}

fn themes(s: &State) -> El {
    let t = &s.theme;
    let mut options = row().w_full().gap(6.).flex_wrap();
    let state = s.settings.plugins.installed.as_ref();
    let selected = state.and_then(|state| state.theme.as_deref());
    let mut add = |id: &str, title: &str, disabled: bool| {
        let active = selected.unwrap_or_default() == id;
        let key = if id.is_empty() { "default" } else { id };
        let item = pill(t, &format!("settings-theme-{key}"), title, active);
        let id = id.to_owned();
        options = std::mem::replace(&mut options, row()).child(if disabled || active {
            item.inert()
        } else {
            item.on_press(move |s: &mut State, tx: &mut Tx| plugins::select_theme(s, &id, tx))
        });
    };
    add("", "Saturn", false);
    if let Some(state) = state {
        for entry in &state.plugins {
            if entry.kind == PluginKind::Theme {
                add(&entry.id, &entry.name, entry.error.is_some());
            }
        }
    }
    group(t)
        .child(label("Theme", 14., 600., t.text))
        .child(options)
        .child(link(t, "Plugins and themes", "cube", "plugins"))
        .child(link(t, "Edit layout", "pencil", "settings:layout"))
        .child(link(
            t,
            "Keyboard shortcuts",
            "keyboard",
            "settings:keyboard",
        ))
}

fn machine(s: &State) -> El {
    let t = &s.theme;
    let mut panel = group(t).child(label("This machine", 14., 600., t.text));
    for (i, key) in ["Name", "Saturn", "Editor", "Home"].iter().enumerate() {
        let value = &s.settings.preferences.facts[i];
        let value = if value.is_empty() { "—" } else { value };
        panel = panel.child(
            row()
                .key(format!("settings-machine-{i}"))
                .label(format!("{key} · {value}"))
                .w_full()
                .center_y()
                .gap(12.)
                .child(label(*key, 13., 500., t.muted).w(66.))
                .child(
                    label(value, 13., 450., t.text)
                        .min_w(0.)
                        .grow(1.)
                        .wrap_anywhere(),
                ),
        );
    }
    panel
        .child(
            label(
                "More settings live in config.toml. The daemon reads your changes automatically.",
                12.,
                400.,
                t.muted,
            )
            .wrap(),
        )
        .child(link(t, "Machines", "laptop", "machines"))
        .child(link(t, "Updates", "update", "updates"))
}

pub(in crate::settings) fn general(s: &State) -> El {
    let t = &s.theme;
    let detail = if s.sample {
        "Sample · Settings stay in this window"
    } else {
        "Choose the system appearance or a fixed color scheme."
    };
    let order = s.preference("sidebar_order");
    let mut buttons = row().w_full().gap(7.).flex_wrap();
    for (key, title) in [("project", "By project"), ("status", "By status")] {
        buttons = buttons.child(
            pill(
                t,
                &format!("settings-sidebar_order-{key}"),
                title,
                key == order,
            )
            .on_press(move |s: &mut State, tx: &mut Tx| {
                crate::sidebar::use_order(s);
                patch(s, "sidebar_order", json!(key), tx);
            }),
        );
    }
    col()
        .w_full()
        .gap(12.)
        .child(choice(
            s,
            "appearance",
            "Appearance",
            detail,
            &[("system", "System"), ("light", "Light"), ("dark", "Dark")],
        ))
        .child(themes(s))
        .child(
            group(t)
                .child(section(
                    t,
                    "Sidebar",
                    if order == "status" {
                        "Show waiting sessions first, then active ones."
                    } else {
                        "Group sessions by project."
                    },
                ))
                .child(buttons)
                .child(crate::sidebar::row_settings(s)),
        )
        .child(sounds(s))
        .child(machine(s))
        .child(
            group(t)
                .child(link(t, "Thread preferences", "chat", "settings:thread"))
                .child(link(t, "Running terminals", "terminal", "terminals"))
                .child(link(t, "Agent and machine usage", "usage", "usage")),
        )
}

fn terminal(a: &AgentDef) -> bool {
    a.chat != Some(ChatDriver::Provider) && !a.run.trim().is_empty()
}

fn installed(s: &State) -> impl Iterator<Item = &AgentDef> {
    s.settings
        .agent_defs
        .iter()
        .filter(|a| a.installed != Some(false) && (a.chat.is_some() || terminal(a)))
}

fn use_agent(a: &AgentDef, current: &str) -> Value {
    let view = if a.chat.is_none() {
        "terminal"
    } else if !terminal(a) {
        "chat"
    } else {
        current
    };
    let model = a.models.first().map_or("", String::as_str);
    json!({"default_agent":a.name,"default_model":model,"default_view":view})
}

fn fixed(s: &mut State, tx: &mut Tx) {
    let mut update = json!({"new_session":"fixed"});
    if !installed(s).any(|a| a.name == s.preference("default_agent")) {
        let Some(a) = installed(s).next() else {
            s.settings.error = Some("Install an agent to set a fixed default.".into());
            return;
        };
        update = use_agent(a, s.preference("default_view"));
        update["new_session"] = "fixed".into();
    }
    set(s, update, tx)
}

fn picker(s: &State, key: &'static str, title: &str, items: Vec<String>) -> El {
    let t = &s.theme;
    let prefs = &s.settings.preferences;
    let current = s.preference(key);
    let caption = if current.is_empty() {
        "Agent default"
    } else {
        current
    };
    let open = prefs.picker == Some(key);
    let mut line = col().w_full().gap(6.).child(
        row()
            .w_full()
            .center_y()
            .gap(8.)
            .child(label(title, 13., 550., t.text).w(60.))
            .child(
                row()
                    .key(format!("settings-select-{key}"))
                    .label(format!("{title} · {caption}"))
                    .role("button")
                    .focusable(true)
                    .h(34.)
                    .center_y()
                    .px(9.)
                    .w(0.)
                    .min_w(0.)
                    .grow(1.)
                    .gap(5.)
                    .radius(7.)
                    .fill(c(t.panel))
                    .border(1., c(if open { t.ink } else { t.border }))
                    .hover(c(t.hover))
                    .child(
                        label(caption, 13., 500., t.text)
                            .min_w(0.)
                            .grow(1.)
                            .truncate(),
                    )
                    .child(icon("chev-d", 12., t.muted))
                    .on_press(move |s: &mut State, tx: &mut Tx| {
                        let p = &mut s.settings.preferences;
                        p.picker = (!open).then_some(key);
                        p.query.clear();
                        if !open {
                            tx.focus_when_shown("settings-default-search", false);
                        }
                    }),
            ),
    );
    if !open {
        return line;
    }
    let query = prefs.query.text.trim().to_lowercase();
    line = line.child(
        text_input(&prefs.query, TextStyle::new(13., 400.))
            .key("settings-default-search")
            .single_line()
            .h(35.)
            .w_full()
            .px(9.)
            .color(c(t.text))
            .placeholder("Filter choices", c(t.dim))
            .fill(c(t.side))
            .radius(7.)
            .on_edit(|s: &mut State| &mut s.settings.preferences.query),
    );
    let mut list = col()
        .w_full()
        .max_h(190.)
        .gap(3.)
        .scroll(ScrollSpec::default());
    let mut shown = 0;
    for (index, value) in items
        .into_iter()
        .enumerate()
        .filter(|(_, name)| name.to_lowercase().contains(&query))
        .take(80)
    {
        shown += 1;
        list = list.child(
            pill(
                t,
                &format!("settings-{key}-{index}"),
                if value.is_empty() {
                    "Agent default"
                } else {
                    &value
                },
                value == current,
            )
            .on_press(move |s: &mut State, tx: &mut Tx| {
                if s.settings.preferences.picker != Some(key) {
                    return;
                }
                let change = if key == "default_agent" {
                    let Some(a) = installed(s).find(|a| a.name == value) else {
                        return;
                    };
                    use_agent(a, s.preference("default_view"))
                } else {
                    json!({"default_model":value})
                };
                enter(s);
                set(s, change, tx);
            }),
        );
    }
    if shown == 0 {
        list = list.child(label("No matches", 13., 400., t.muted));
    }
    line.child(list)
}

pub(in crate::settings) fn thread(s: &State) -> El {
    let t = &s.theme;
    let fixed_mode = s.preference("new_session") == "fixed";
    let mut options = group(t)
        .child(section(
            t,
            "New threads",
            "Choose a fixed agent or remember the last selection on this machine.",
        ))
        .child(
            row()
                .w_full()
                .gap(6.)
                .flex_wrap()
                .child(
                    pill(t, "settings-new_session-last", "Last used", !fixed_mode).on_press(
                        |s: &mut State, tx: &mut Tx| {
                            enter(s);
                            patch(s, "new_session", json!("last"), tx)
                        },
                    ),
                )
                .child(pill(t, "settings-new_session-fixed", "Fixed", fixed_mode).on_press(fixed)),
        );
    if fixed_mode {
        options = options.child(picker(
            s,
            "default_agent",
            "Agent",
            installed(s).map(|a| a.name.clone()).collect(),
        ));
        if let Some(agent) = installed(s).find(|a| a.name == s.preference("default_agent")) {
            if !agent.models.is_empty() {
                let models = std::iter::once(String::new())
                    .chain(agent.models.iter().cloned())
                    .collect();
                options = options.child(picker(s, "default_model", "Model", models));
            }
            if agent.chat.is_some() && terminal(agent) {
                options = options.child(choice(
                    s,
                    "default_view",
                    "Default view",
                    "Side chats always open as chat.",
                    &[("chat", "Chat"), ("terminal", "Terminal")],
                ));
            }
        } else if !s.settings.loading {
            options = options.child(
                label(
                    "This default is unavailable. Select an installed agent.",
                    12.,
                    450.,
                    t.waiting,
                )
                .wrap(),
            );
        }
    }
    col()
        .w_full()
        .gap(10.)
        .child(options)
        .child(
            group(t).child(
                row()
                    .w_full()
                    .center_y()
                    .gap(10.)
                    .child(row_label(
                        t,
                        "Ask before archiving",
                        "Confirm before archiving a running session.",
                    ))
                    .child(toggle(s, "confirm_archive", "Ask before archiving")),
            ),
        )
        .child(crate::sidebar::row_settings(s))
}
