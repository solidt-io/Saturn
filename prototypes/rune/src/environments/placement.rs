//! Per-window limits for new chats. Routing is an explicit choice on a project.
//! A host policy never grants permission to run on another endpoint.
use super::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const CPU: [u8; 9] = [0, 50, 60, 70, 80, 85, 90, 95, 100];
const GIB: [u32; 8] = [0, 1, 2, 4, 8, 16, 32, 64];

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Mode {
    #[default]
    Manual,
    Online,
    Always,
}

impl Mode {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Manual => "Manual",
            Self::Online => "Automatic",
            Self::Always => "Always on only",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Preferences {
    machines: BTreeMap<String, Policy>,
    projects: BTreeMap<String, Mode>,
}

impl Preferences {
    pub(crate) fn empty(&self) -> bool {
        self.machines.is_empty() && self.projects.is_empty()
    }

    pub(crate) fn valid(&self) -> bool {
        self.machines.len() <= 128
            && self.projects.len() <= 512
            && self
                .machines
                .keys()
                .chain(self.projects.keys())
                .all(|k| k.len() == 64 && k.bytes().all(|c| c.is_ascii_hexdigit()))
            && self.machines.values().all(Policy::valid)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Policy {
    pub enabled: bool,
    pub always: bool,
    pub limit: u8,
    pub max_cpu: u8,
    pub min_gib: u32,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            enabled: true,
            always: false,
            limit: 4,
            max_cpu: 0,
            min_gib: 0,
        }
    }
}

impl Policy {
    fn valid(&self) -> bool {
        (1..=32).contains(&self.limit) && CPU.contains(&self.max_cpu) && GIB.contains(&self.min_gib)
    }

    pub(crate) fn eligible(&self, mode: Mode) -> bool {
        self.enabled
            && match mode {
                Mode::Always => self.always,
                Mode::Online => true,
                Mode::Manual => false,
            }
    }
}

pub(crate) fn machine_key(s: &State, host: &str) -> Option<String> {
    let tag = format!("automatic-chats:{host}");
    if s.sample {
        return Some(saturn_rune::package::digest(tag.as_bytes()));
    }
    s.client.as_ref()?.draft_key(host, tag.as_bytes())
}

pub(crate) fn policy(s: &State, key: &str) -> Policy {
    s.sidebar
        .placement()
        .machines
        .get(key)
        .copied()
        .unwrap_or_default()
}

pub(crate) fn preference(s: &State, key: &str) -> Mode {
    s.sidebar
        .placement()
        .projects
        .get(key)
        .copied()
        .unwrap_or_default()
}

pub(crate) fn remember(s: &mut State, key: &str, mode: Mode) {
    if preference(s, key) == mode {
        return;
    }
    let projects = &mut s.sidebar.update_placement().projects;
    if mode == Mode::Manual {
        projects.remove(key);
    } else if projects.len() < 512 || projects.contains_key(key) {
        projects.insert(key.into(), mode);
    } else {
        s.error =
            Some("The project placement list is full. Switch an unused project to Manual.".into());
    }
}

pub(crate) fn record(s: &mut State, key: &str) {
    let counts = &mut s.environments.assignments;
    if counts.len() < 128 || counts.contains_key(key) {
        let n = counts.entry(key.into()).or_default();
        *n = n.saturating_add(1);
    }
}

pub(crate) fn assignments(s: &State, key: &str) -> u32 {
    s.environments.assignments.get(key).copied().unwrap_or(0)
}

fn update(s: &mut State, key: &str, edit: impl FnOnce(&mut Policy)) {
    if s.environments.placement_editor.as_deref() != Some(key)
        || !s
            .environments
            .hosts
            .iter()
            .any(|h| machine_key(s, &h.key).as_deref() == Some(key))
    {
        return;
    }
    let mut next = policy(s, key);
    edit(&mut next);
    let policies = &mut s.sidebar.update_placement().machines;
    if next == Policy::default() {
        policies.remove(key);
    } else if next.valid() && (policies.len() < 128 || policies.contains_key(key)) {
        policies.insert(key.into(), next);
    } else {
        s.error = Some("Could not save this machine's automatic chat limits.".into());
    }
}

fn action(
    t: &Appearance,
    id: String,
    title: &str,
    selected: bool,
    key: &str,
    edit: impl Fn(&mut Policy) + 'static,
) -> El {
    let key = key.to_owned();
    button(id, title, t)
        .px(8.)
        .h(26.)
        .radius(6.)
        .fill(c(if selected { t.selected } else { t.panel }))
        .hover(c(t.hover))
        .child(label(
            title,
            12.,
            500.,
            if selected { t.accent } else { t.text },
        ))
        .on_press(move |s: &mut State| update(s, &key, &edit))
}

pub(super) fn toggle(s: &State, h: &Host, i: usize) -> Option<El> {
    let t = &s.theme;
    let key = machine_key(s, &h.key)?;
    let expanded = s.environments.placement_editor.as_ref() == Some(&key);
    Some(
        button(
            format!("machines-autochat-{i}"),
            &format!("Chat placement on {}", h.name),
            t,
        )
        .size(26., 26.)
        .radius(6.)
        .fill(c(if expanded { t.selected } else { t.panel }))
        .hover(c(t.hover))
        .child(icon("cpu", 15., if expanded { t.accent } else { t.muted }))
        .on_press(move |s: &mut State| {
            s.environments.placement_editor = (!expanded).then(|| key.clone());
            s.environments.editing = None;
        }),
    )
}

fn values(
    t: &Appearance,
    id: &str,
    label_text: &str,
    choices: &[u32],
    selected: u32,
    suffix: &str,
    key: &str,
    edit: fn(&mut Policy, u32),
) -> El {
    let mut options = row()
        .center_y()
        .gap(4.)
        .child(label(label_text, 12., 500., t.muted).w(79.));
    for &value in choices {
        let text = if value == 0 {
            "Any".to_owned()
        } else {
            format!("{value}{suffix}")
        };
        options = options.child(action(
            t,
            format!("placement-{id}-{value}"),
            &text,
            selected == value,
            key,
            move |p| edit(p, value),
        ));
    }
    options
}

pub(super) fn editor(s: &State, h: &Host) -> Option<El> {
    let key = machine_key(s, &h.key)?;
    if s.environments.placement_editor.as_ref() != Some(&key) {
        return None;
    }
    let t = &s.theme;
    let p = policy(s, &key);
    let mut body = col()
        .key("placement-settings")
        .w_full()
        .gap(9.)
        .px(12.)
        .pb(14.)
        .child(
            row()
                .w_full()
                .center_y()
                .gap(6.)
                .child(action(
                    t,
                    "placement-enabled".into(),
                    if p.enabled {
                        "Auto chats on"
                    } else {
                        "Auto chats off"
                    },
                    p.enabled,
                    &key,
                    |p| p.enabled = !p.enabled,
                ))
                .child(action(
                    t,
                    "placement-always".into(),
                    if p.always {
                        "Always on  ✓"
                    } else {
                        "Always on"
                    },
                    p.always,
                    &key,
                    |p| p.always = !p.always,
                ))
                .child(spring())
                .child(action(
                    t,
                    "placement-reset".into(),
                    "Reset",
                    false,
                    &key,
                    |p| *p = Policy::default(),
                )),
        );
    if !p.enabled {
        return Some(body.child(intro("Manual selection only.", t)));
    }
    body=body.child(intro("These limits apply when you choose automatic placement in a new chat. Always on marks a machine that normally stays online.",t))
        .child(row().center_y().gap(8.)
            .child(label("Active chats",12.,500.,t.muted).w(79.))
            .child(action(t,"placement-less".into(),"−",false,&key,|p|p.limit=(p.limit-1).max(1)))
            .child(label(p.limit.to_string(),13.,550.,t.text).key("placement-limit"))
            .child(action(t,"placement-more".into(),"+",false,&key,|p|p.limit=(p.limit+1).min(32)))
            .child(label("Maximum simultaneous chats",11.,450.,t.dim)));
    let cpu = CPU.map(u32::from);
    Some(
        body.child(values(
            t,
            "cpu",
            "CPU below",
            &cpu,
            p.max_cpu.into(),
            "%",
            &key,
            |p, x| p.max_cpu = x as u8,
        ))
        .child(values(
            t,
            "memory",
            "Free GiB",
            &GIB,
            p.min_gib,
            "",
            &key,
            |p, x| p.min_gib = x,
        )),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stored_placement_policies_have_bounded_private_keys_and_valid_thresholds() {
        let mut saved = Preferences::default();
        assert!(saved.valid() && saved.empty());
        let mut limits = Policy::default();
        assert!(!limits.eligible(Mode::Manual));
        assert!(limits.eligible(Mode::Online));
        assert!(!limits.eligible(Mode::Always));
        limits.always = true;
        limits.max_cpu = 90;
        limits.min_gib = 4;
        assert!(limits.eligible(Mode::Always));
        limits.enabled = false;
        assert!(!limits.eligible(Mode::Always) && !limits.eligible(Mode::Online));
        saved.machines.insert("a".repeat(64), limits);
        assert!(saved.valid());
        saved
            .projects
            .insert("ws://not-a-private-key".into(), Mode::Always);
        assert!(!saved.valid());
        saved.projects.clear();
        limits.limit = 0;
        saved.machines.insert("a".repeat(64), limits);
        assert!(!saved.valid());
    }
}
