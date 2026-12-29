use super::*;
use saturn_base::protocol::{AgentUpdate, Build, InstallMethod, UpdateJobState};

const CHANNELS: [(&str, &str); 3] = [
    ("nightly", "Nightly"),
    ("stable", "Stable"),
    ("main", "main"),
];

fn channel_key(text: &str) -> String {
    let trimmed = text.trim();
    let lower = trimmed.to_ascii_lowercase();
    if let Some(number) = lower
        .strip_prefix("pr")
        .map(|v| v.trim_start_matches([':', ' ']))
        .or_else(|| lower.strip_prefix('#'))
        && !number.is_empty()
        && number.bytes().all(|c| c.is_ascii_digit())
    {
        return format!("pr:{number}");
    }
    if CHANNELS.iter().any(|(key, _)| *key == trimmed) || trimmed.starts_with("branch:") {
        trimmed.into()
    } else {
        format!("branch:{trimmed}")
    }
}
fn channel_name(key: &str) -> String {
    if let Some(id) = key.strip_prefix("pr:") {
        return format!("PR #{id}");
    }
    if let Some(branch) = key.strip_prefix("branch:") {
        return branch.into();
    }
    CHANNELS
        .iter()
        .find(|(k, _)| *k == key)
        .map_or(key, |(_, title)| title)
        .into()
}
fn short(id: &str) -> String {
    id.chars().take(9).collect()
}
fn ago(t: i64) -> String {
    let seconds = chrono::Local::now().timestamp().saturating_sub(t).max(0);
    match seconds {
        0..60 => "just now".into(),
        60..3600 => format!("{}m ago", seconds / 60),
        3600..86400 => format!("{}h ago", seconds / 3600),
        _ => format!("{}d ago", seconds / 86400),
    }
}
fn build(current: Option<&Build>) -> String {
    let Some(b) = current else {
        return "not an installed build".into();
    };
    let mut label = short(&b.commit);
    if b.dirty {
        label.push_str(" (modified)");
    }
    if let Some(t) = b.time {
        label.push_str(&format!(" · {}", ago(t)));
    }
    label
}

#[derive(Clone, PartialEq, Debug)]
enum Target {
    Saturn {
        channel: String,
        commit: String,
    },
    Previous {
        commit: String,
    },
    Agent {
        name: String,
        version: Option<String>,
        command: Option<String>,
    },
}

#[derive(Clone)]
pub(super) struct Confirmation {
    machine: String,
    host: String,
    target: Target,
}

impl Target {
    fn valid(&self, u: &UpdateStatus) -> bool {
        if u.checking || running(u) {
            return false;
        }
        match self {
            Self::Saturn { channel, commit } => {
                u.available
                    && &u.channel == channel
                    && u.latest.as_ref().is_some_and(|b| &b.commit == commit)
            }
            Self::Previous { commit } => u.previous.as_ref().is_some_and(|b| &b.commit == commit),
            Self::Agent {
                name,
                version,
                command,
            } => u.agents.iter().any(|a| {
                &a.name == name
                    && &a.latest == version
                    && &a.command == command
                    && a.available
                    && !a.updating
                    && matches!(a.method, InstallMethod::SelfUpdate | InstallMethod::Npm)
            }),
        }
    }
}

fn running(u: &UpdateStatus) -> bool {
    u.job
        .as_ref()
        .is_some_and(|j| j.state == UpdateJobState::Running)
}

fn sample() -> UpdateStatus {
    let now = chrono::Local::now().timestamp();
    let build = |name: &str, days: i64| Build {
        commit: name.into(),
        channel: Some("nightly".into()),
        time: Some(now - days * 86400),
        dirty: false,
    };
    UpdateStatus {
        channel: "nightly".into(),
        repo: "sample".into(),
        current: Some(build("sample-02", 1)),
        latest: Some(build("sample-03", 0)),
        previous: Some(build("sample-01", 2)),
        checked: Some(now),
        available: true,
        checking: false,
        job: None,
        log: vec![],
        error: None,
        changes: vec![saturn_base::protocol::Change {
            commit: "sample-03".into(),
            subject: "Improve the editor and workspace".into(),
            time: now,
        }],
        agents: vec![AgentUpdate {
            name: "codex".into(),
            path: String::new(),
            available: false,
            current: Some("sample".into()),
            method: InstallMethod::Other,
            latest: None,
            command: None,
            updating: false,
            error: None,
        }],
    }
}

pub(super) fn load(s: &mut State, check: bool) {
    let hosts = s
        .environments
        .hosts
        .iter()
        .filter(|h| h.online)
        .map(|h| h.key.clone())
        .collect::<Vec<_>>();
    for machine in hosts {
        status(s, &machine, "update.status", json!({"check":check}));
    }
}

pub(super) fn load_machine(s: &mut State, machine: &str, check: bool) {
    status(s, machine, "update.status", json!({"check":check}));
}

pub(super) fn disconnected(s: &mut State, machine: &str) {
    let ui = &mut s.environments;
    ui.update_busy.remove(machine);
    if ui.confirm.as_ref().is_some_and(|c| c.machine == machine) {
        ui.confirm = None;
    }
}

fn status(s: &mut State, machine: &str, method: &'static str, params: Value) {
    let ui = &mut s.environments;
    ui.errors.remove(machine);
    if s.sample {
        let u = ui.statuses.entry(machine.to_owned()).or_insert_with(sample);
        if let Some(channel) = params["channel"].as_str() {
            u.channel = channel.to_owned();
        }
        u.checked = Some(chrono::Local::now().timestamp());
        return;
    }
    if !ui.update_busy.insert(machine.to_owned()) {
        return;
    }
    let key = machine.to_owned();
    request(s, machine, method, params, move |s, result, _| {
        let ui = &mut s.environments;
        ui.update_busy.remove(&key);
        match result.and_then(|v| serde_json::from_value(v).map_err(|e| e.to_string())) {
            Ok(status) => {
                ui.statuses.insert(key, status);
            }
            Err(error) => {
                ui.errors.insert(key, error);
            }
        }
    });
}

fn confirm(s: &mut State, tx: &mut Tx) {
    let Some(action) = s.environments.confirm.take() else {
        return;
    };
    tx.focus_when_shown("environments-dialog", false);
    let key = &action.machine;
    if !s
        .environments
        .statuses
        .get(key)
        .is_some_and(|u| action.target.valid(u))
        || s.environments.update_busy.contains(key)
    {
        s.environments.errors.insert(
            key.clone(),
            "The available update changed. Check again before installing.".into(),
        );
        return;
    }
    if s.sample {
        s.environments.errors.insert(
            key.clone(),
            "Updates are disabled in the sample workspace.".into(),
        );
        return;
    }
    // This is the only path that can request installation. Reading status,
    // checking a channel and receiving events never trigger these calls.
    match action.target {
        Target::Saturn { channel, .. } => status(s, key, "update.run", json!({"channel":channel})),
        Target::Previous { .. } => status(s, key, "update.rollback", json!({})),
        Target::Agent { name, .. } => status(s, key, "update.agent", json!({"name":name})),
    }
}

pub(super) fn confirmation(s: &State, ask: &Confirmation) -> El {
    let t = &s.theme;
    let host = &ask.host;
    let (heading, body, ok) = match &ask.target {
        Target::Saturn { channel, commit } => (
            format!("Update Saturn on {host}?"),
            format!(
                "Installs {} ({}) and restarts saturnd there. Terminals and chats come back after the restart.",
                channel_name(channel),
                short(commit)
            ),
            "Update",
        ),
        Target::Previous { commit } => (
            format!("Go back to the previous Saturn on {host}?"),
            format!(
                "Installs {} again and restarts saturnd there.",
                short(commit)
            ),
            "Go back",
        ),
        Target::Agent {
            name,
            version,
            command,
        } => (
            format!("Update {name} on {host}?"),
            format!(
                "Installs {} on {host}. {}",
                version.as_deref().unwrap_or("the latest version"),
                command.as_deref().unwrap_or_default()
            ),
            "Update",
        ),
    };
    col()
        .w_full()
        .gap(12.)
        .child(label(heading, 15., 650., t.text).wrap())
        .child(label(body, 13., 400., t.muted).wrap())
        .child(
            row()
                .w_full()
                .gap(8.)
                .child(spring())
                .child(pill("updates-cancel", "Cancel", t, false, false).on_press(dismiss))
                .child(pill("updates-confirm", ok, t, true, false).on_press(confirm)),
        )
}

fn action(s: &State, h: &Host, target: Target, key: String, title: &str, primary: bool) -> El {
    let btn = pill(key, title, &s.theme, primary, true);
    if s.environments.update_busy.contains(&h.key)
        || !s
            .environments
            .statuses
            .get(&h.key)
            .is_some_and(|u| target.valid(u))
    {
        return btn.opacity(0.55).focusable(false);
    }
    let ask = Confirmation {
        machine: h.key.clone(),
        host: h.name.clone(),
        target,
    };
    btn.on_press(move |s: &mut State, tx: &mut Tx| {
        s.environments.confirm = Some(ask.clone());
        tx.focus_when_shown("updates-cancel", false);
    })
}

fn choose(s: &mut State, machine: &str, channel: &str) {
    s.environments.channel_input = None;
    s.environments.picker = None;
    status(s, machine, "update.status", json!({"channel":channel}));
}

fn channel(s: &State, h: &Host, index: usize, u: &UpdateStatus) -> El {
    let t = &s.theme;
    let key = h.key.clone();
    if let Some((id, input)) = &s.environments.channel_input
        && id == &key
    {
        return field(
            t,
            "updates-custom",
            "Branch or PR",
            input,
            "branch or pr 12",
        )
        .w(140.)
        .on_edit_opt(|s: &mut State| {
            s.environments
                .channel_input
                .as_mut()
                .map(|(_, input)| input)
        })
        .on_submit(move |s: &mut State, _| {
            let Some((_, input)) = &s.environments.channel_input else {
                return;
            };
            if !input.text.trim().is_empty() {
                let channel = channel_key(&input.text);
                choose(s, &key, &channel);
            }
        });
    }
    let button = button(format!("updates-channel-{index}"), "Channel", t)
        .w(140.)
        .px(8.)
        .fill(c(t.background))
        .border(1., c(t.border))
        .child(
            label(channel_name(&u.channel), 12., 400., t.text)
                .shrink()
                .truncate(),
        )
        .child(spring())
        .child(icon("updown", 12., t.muted));
    if running(u) || s.environments.update_busy.contains(&key) {
        return button.focusable(false).opacity(0.55);
    }
    button.on_press(move |s: &mut State| {
        let ui = &mut s.environments;
        ui.channel_input = None;
        ui.picker = (ui.picker.as_ref() != Some(&key)).then(|| key.clone());
    })
}

fn options(t: &Appearance, h: &Host) -> El {
    let mut row = row().w_full().gap(6.).flex_wrap();
    for (id, title) in CHANNELS {
        let key = h.key.clone();
        row = row.child(
            pill(format!("updates-select-{id}"), title, t, false, true)
                .on_press(move |s: &mut State| choose(s, &key, id)),
        );
    }
    let key = h.key.clone();
    row.child(
        pill("updates-select-other", "Branch or PR…", t, false, true).on_press(
            move |s: &mut State, tx: &mut Tx| {
                s.environments.picker = None;
                s.environments.channel_input = Some((key.clone(), TextEdit::default()));
                tx.focus_when_shown("updates-custom", false);
            },
        ),
    )
}

fn agent(s: &State, h: &Host, index: usize, a: &AgentUpdate) -> El {
    let t = &s.theme;
    let mut version = a.current.clone().unwrap_or_else(|| "?".into());
    if let Some(latest) = a.latest.as_deref().filter(|_| a.available) {
        version.push_str(&format!(" → {latest}"));
    }
    let mut line = row()
        .w_full()
        .gap(8.)
        .center_y()
        .flex_wrap()
        .child(label(&a.name, 12.5, 500., t.text).w(80.).truncate())
        .child(mono(version, 11.5, t.text));
    if let Some(error) = &a.error {
        line = line.child(label(error, 12., 400., t.error).wrap());
    }
    line = line.child(spring());
    if a.available && matches!(a.method, InstallMethod::SelfUpdate | InstallMethod::Npm) {
        let target = Target::Agent {
            name: a.name.clone(),
            version: a.latest.clone(),
            command: a.command.clone(),
        };
        line.child(action(
            s,
            h,
            target,
            format!("updates-agent-{index}-{}", a.name),
            if a.updating { "Updating…" } else { "Update" },
            false,
        ))
    } else {
        let status = match (a.available, a.method) {
            (false, _) if a.current.is_some() => "Up to date",
            (false, _) => "",
            (_, InstallMethod::Nix) => "From Nix · update your Nix config",
            _ => "This installation is managed elsewhere",
        };
        line.child(label(status, 12., 400., t.muted).wrap())
    }
}

fn machine(s: &State, h: &Host, index: usize) -> El {
    let t = &s.theme;
    let ui = &s.environments;
    let mut panel = col()
        .w_full()
        .gap(6.)
        .padding(10.)
        .px(12.)
        .radius(8.)
        .fill(c(t.elevated));
    let mut head = row()
        .w_full()
        .center_y()
        .gap(8.)
        .flex_wrap()
        .child(machines::machine_icon(s, h))
        .child(label(&h.name, 13., 500., t.text));
    let Some(u) = ui.statuses.get(&h.key) else {
        panel = panel.child(head);
        if !ui.errors.contains_key(&h.key) {
            panel = panel.child(label("Checking…", 12., 400., t.muted));
        }
        return panel;
    };
    head = head
        .child(
            label(build(u.current.as_ref()), 12., 400., t.muted)
                .shrink()
                .truncate(),
        )
        .child(spring())
        .child(channel(s, h, index, u));
    panel = panel.child(head);
    if ui.picker.as_ref() == Some(&h.key) {
        panel = panel.child(options(t, h).key("updates-channel-choices"));
    }
    let mut details = None;
    if let Some(job) = &u.job {
        match job.state {
            UpdateJobState::Running => {
                panel = panel.child(label(
                    if job.rollback {
                        "Going back…"
                    } else {
                        "Updating…"
                    },
                    12.5,
                    400.,
                    t.text,
                ));
                if let Some(last) = u.log.last() {
                    panel = panel.child(mono(last, 11.5, t.muted).wrap());
                }
            }
            UpdateJobState::Failed => {
                let reason = job.error.as_deref().unwrap_or("Unknown error");
                panel = panel
                    .child(label(format!("Update failed · {reason}"), 12., 400., t.error).wrap());
                details = Some(("Log", u.log.join("\n")));
            }
            UpdateJobState::Installed if !job.restarted => {
                panel = panel.child(
                    label(
                        format!("Installed. Restart saturnd on {} to switch.", h.name),
                        12.5,
                        400.,
                        t.text,
                    )
                    .wrap(),
                );
            }
            _ => {}
        }
    }
    if !running(u) {
        if let Some(message) = &u.error {
            panel = panel.child(label(message, 12., 400., t.error).wrap());
        } else if let Some(latest) = &u.latest {
            let status = if u.available {
                let count = u.changes.len();
                let extra = if count == 0 {
                    String::new()
                } else {
                    if details.is_none() {
                        details = Some((
                            "What's new",
                            u.changes
                                .iter()
                                .map(|change| {
                                    format!("{}  {}", short(&change.commit), change.subject)
                                })
                                .collect::<Vec<_>>()
                                .join("\n"),
                        ));
                    }
                    format!(
                        ", {count} {} newer",
                        if count == 1 { "change" } else { "changes" }
                    )
                };
                format!(
                    "{} has {}{extra}.",
                    channel_name(&u.channel),
                    short(&latest.commit)
                )
            } else if u.current.is_some() {
                "Saturn is up to date.".into()
            } else {
                "This saturnd runs from a checkout. There is nothing to update.".into()
            };
            panel = panel.child(label(status, 12.5, 400., t.text).wrap());
        }
        if let Some((title, text)) = details {
            let key = h.key.clone();
            let expanded = ui.expanded.contains(&key);
            panel = panel.child(
                button(format!("updates-details-{index}"), title, t)
                    .h(20.)
                    .child(icon(
                        if expanded { "chev-d" } else { "chev-r" },
                        12.,
                        t.muted,
                    ))
                    .child(label(title, 12., 400., t.muted))
                    .child(spring())
                    .on_press(move |s: &mut State| {
                        if !s.environments.expanded.remove(&key) {
                            s.environments.expanded.insert(key.clone());
                        }
                    }),
            );
            if expanded {
                panel = panel.child(
                    col()
                        .key("updates-log")
                        .w_full()
                        .max_h(200.)
                        .scroll(ScrollSpec {
                            stick_bottom: false,
                        })
                        .child(mono(text, 11., t.muted).wrap().selectable(true)),
                );
            }
        }
        if u.available || u.previous.is_some() {
            let mut actions = row().w_full().flex_wrap().gap(6.);
            if let Some(latest) = u.latest.as_ref().filter(|_| u.available) {
                let target = Target::Saturn {
                    channel: u.channel.clone(),
                    commit: latest.commit.clone(),
                };
                actions = actions.child(action(
                    s,
                    h,
                    target,
                    format!("updates-install-{index}"),
                    "Update Saturn",
                    true,
                ));
            }
            if let Some(previous) = &u.previous {
                let target = Target::Previous {
                    commit: previous.commit.clone(),
                };
                let label = format!("Go back to {}", short(&previous.commit));
                actions = actions.child(action(
                    s,
                    h,
                    target,
                    format!("updates-rollback-{index}"),
                    &label,
                    false,
                ));
            }
            panel = panel.child(actions);
        }
    }
    if !u.agents.is_empty() {
        let mut agents = col()
            .w_full()
            .gap(4.)
            .mt(4.)
            .pt(6.)
            .border_sides([1., 0., 0., 0.], c(t.divider));
        for a in &u.agents {
            agents = agents.child(agent(s, h, index, a));
        }
        panel = panel.child(agents);
    }
    if let Some(checked) = u.checked {
        panel = panel.child(label(
            format!("Checked {}", ago(checked)),
            12.,
            400.,
            t.muted,
        ));
    }
    panel
}

pub(super) fn view(s: &State) -> El {
    let t = &s.theme;
    let ui = &s.environments;
    let mut body = col()
        .w_full()
        .gap(12.)
        .child(title("Updates", t))
        .child(intro(
            "Nothing updates by itself. Saturn checks each machine's channel once an hour.",
            t,
        ));
    if s.sample {
        body = body.child(label(
            "Sample versions · installation disabled",
            12.,
            400.,
            t.dim,
        ));
    }
    for (i, h) in ui.hosts.iter().filter(|h| h.online).enumerate() {
        body = body.child(machine(s, h, i).key(format!("updates-machine-{i}")));
    }
    let checking = !ui.update_busy.is_empty()
        || ui
            .hosts
            .iter()
            .filter(|h| h.online)
            .any(|h| ui.statuses.get(&h.key).is_some_and(|u| u.checking));
    let check = if checking {
        pill("updates-check", "Checking…", t, false, false)
            .focusable(false)
            .opacity(0.55)
    } else {
        pill("updates-check", "Check now", t, false, false).on_press(|s: &mut State| load(s, true))
    };
    body.child(
        row()
            .w_full()
            .center_y()
            .gap(8.)
            .child(spring())
            .child(check)
            .child(done(t)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn channels_preserve_branch_names_and_reject_stale_confirmations() {
        assert_eq!(channel_key("#23"), "pr:23");
        assert_eq!(channel_key("PR 23"), "pr:23");
        assert_eq!(channel_key("Foo/Bar"), "branch:Foo/Bar");
        assert_eq!(channel_key("main"), "main");
        let mut status = sample();
        let target = Target::Saturn {
            channel: status.channel.clone(),
            commit: status.latest.as_ref().unwrap().commit.clone(),
        };
        assert!(target.valid(&status));
        status.latest.as_mut().unwrap().commit = "different".into();
        assert!(!target.valid(&status));
    }

    #[test]
    fn demo_blocks_installation_even_after_confirmation() {
        let mut s = State::from_options(crate::Options {
            bundled: true,
            ..Default::default()
        });
        let mut tx = Tx::default();
        s.drain(&mut tx);
        let seq = s.sequence;
        open(&mut s, "updates", &mut tx);
        let u = &s.environments.statuses[""];
        let target = Target::Saturn {
            channel: u.channel.clone(),
            commit: u.latest.as_ref().unwrap().commit.clone(),
        };
        s.environments.confirm = Some(Confirmation {
            machine: "".into(),
            host: "thor".into(),
            target,
        });
        confirm(&mut s, &mut tx);
        assert!(s.environments.errors[""].contains("disabled"));
        assert_eq!(s.sequence, seq);
    }

    #[test]
    fn disconnect_clears_pending_confirmation_and_busy_state() {
        let mut s = State::from_options(crate::Options {
            bundled: true,
            ..Default::default()
        });
        let mut tx = Tx::default();
        s.drain(&mut tx);
        open(&mut s, "updates", &mut tx);
        let u = &s.environments.statuses[""];
        let target = Target::Saturn {
            channel: u.channel.clone(),
            commit: u.latest.as_ref().unwrap().commit.clone(),
        };
        s.environments.update_busy.insert("".into());
        s.environments.confirm = Some(Confirmation {
            machine: "".into(),
            host: "local".into(),
            target,
        });
        disconnected(&mut s, "");
        assert!(s.environments.confirm.is_none());
        assert!(!s.environments.update_busy.contains(""));
    }
}
