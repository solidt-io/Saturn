//! Owner-managed grants for a root chat. The primary daemon is the only
//! authority for dispatch and recovery. Direct machine links provide display
//! metadata and resource measurements, never a fallback for a failed launch.
mod access;
mod queue;
mod view;

use super::{State, Tx, Value, json};
use crate::{
    Appearance,
    style::{c, icon, label, mono, spring},
};
use rune_ui::{Color, Cx, El, ScrollSpec, TextEdit, TextStyle, col, el, row, text_input};
use saturn_base::protocol::{AgentDef, Sample, SessionView};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use view::{button, panel, small};

#[derive(Clone, Deserialize, Serialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct Target {
    machine: String,
    project_id: String,
    agent: String,
    model: String,
    #[serde(default = "default_limit")]
    limit: usize,
    #[serde(default)]
    followups: bool,
    max_cpu: Option<u8>,
    #[serde(default, rename = "minFreeMiB")]
    min_free_mib: u64,
}
fn default_limit() -> usize {
    4
}

#[derive(Deserialize)]
struct Host {
    name: String,
    online: bool,
}

#[derive(Deserialize)]
struct Capacity {
    active: usize,
    cpu: Option<f64>,
    #[serde(rename = "freeMiB")]
    free_mib: Option<u64>,
}

#[derive(Deserialize)]
struct Entry {
    job: String,
    machine: Option<String>,
    session: Option<String>,
    prompt: Option<String>,
    state: String,
    base: Option<String>,
    created: i64,
    #[serde(default)]
    previous: Vec<Target>,
}
#[derive(Deserialize)]
struct Job {
    job: String,
    machine: String,
    session: String,
}

#[derive(Default)]
pub(super) struct Workers {
    parent: Option<String>,
    generation: u64,
    busy: HashSet<(String, &'static str)>,
    errors: BTreeMap<String, String>,
    next: f64,
    writing: bool,
    saved: Option<Vec<Target>>,
    draft: Vec<Target>,
    conflict: bool,
    hosts: Vec<Host>,
    agents: HashMap<String, Vec<AgentDef>>,
    capacity: HashMap<String, Capacity>,
    history: HashMap<String, Vec<Sample>>,
    showing_history: Option<String>,
    picker: Option<(String, &'static str)>,
    queue: Option<Vec<Entry>>,
    jobs: Vec<Job>,
    report: Option<Value>,
    tab_queue: bool,
    brief: TextEdit,
    destination: Option<String>,
    same_commit: bool,
}

impl Workers {
    fn reset(&mut self, parent: Option<String>) {
        *self = Self {
            parent,
            generation: self.generation.wrapping_add(1),
            brief: TextEdit::new(String::new()).with_return_inserts_newline(true),
            ..Default::default()
        };
    }
    fn changed(&self) -> bool {
        self.saved
            .as_ref()
            .is_some_and(|targets| targets != &self.draft)
    }
    fn ready(&self) -> bool {
        !self.writing
            && !self.conflict
            && self.saved.is_some()
            && self.queue.is_some()
            && !self.changed()
            && !self.draft.is_empty()
            && !self.errors.contains_key("workers.queue")
            && !self.errors.contains_key("workers.list")
    }
    fn target(&self, name: &str) -> Option<&Target> {
        self.draft.iter().find(|t| t.machine == name)
    }
    fn load(&mut self, targets: Vec<Target>) {
        let changed = self.changed();
        if self.saved.as_ref() != Some(&targets) {
            if changed && self.draft != targets {
                self.conflict = true;
            } else {
                self.draft = targets.clone();
                self.conflict = false;
            }
            self.report = None;
            self.jobs.clear();
            self.saved = Some(targets);
        }
        if self
            .destination
            .as_deref()
            .is_some_and(|name| self.target(name).is_none())
        {
            self.destination = None;
        }
    }
    fn available(&self, name: &str) -> bool {
        self.hosts.iter().any(|h| h.name == name && h.online)
    }
    fn accept_hosts(&mut self, hosts: Vec<Host>) {
        let online = |name: &str| hosts.iter().any(|h| h.online && h.name == name);
        self.agents.retain(|name, _| online(name));
        self.capacity.retain(|name, _| online(name));
        self.history.retain(|name, _| online(name));
        self.hosts = hosts;
    }
}

pub(crate) fn available(s: &State) -> bool {
    !s.sample
        && crate::settings::packages::visible(s, "workers")
        && s.active().is_some_and(|a| {
            !a.archived
                && a.parent_id.is_none()
                && a.view == SessionView::Chat
                && s.machine(&a.id).is_empty()
        })
}

pub(crate) fn visible(s: &State) -> bool {
    s.inspector.workers.parent.is_some()
}

pub(crate) fn open(s: &mut State, tx: &mut Tx) {
    if !available(s) {
        s.notice = Some("Select a local root chat with the workers view enabled.".into());
        return;
    }
    s.inspector.workers.reset(s.active.clone());
    tx.focus_when_shown("workers-dialog", false);
    if crate::settings::packages::native(s,"workers"){refresh(s, tx);}
}

fn close(s: &mut State, tx: &mut Tx) {
    let ui = &mut s.inspector.workers;
    if ui.picker.take().is_some() {
        tx.focus_when_shown("workers-dialog", false);
        return;
    }
    ui.reset(None);
}

pub(super) fn tick(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    if visible(s) {
        if s.active != s.inspector.workers.parent || !available(s) {
            s.inspector.workers.reset(None);
            return true;
        }
        if now >= s.inspector.workers.next && !s.inspector.workers.writing && crate::settings::packages::native(s,"workers") {
            refresh(s, tx);
        }
    }
    false
}

fn raw_id<'a>(s: &State, host: &str, id: &'a str) -> Option<&'a str> {
    if host.is_empty() || s.machine(id) != host {
        return None;
    }
    // Scope numbers are monotonically assigned when connections are
    // created. They intentionally diverge from positions after hotplug.
    let (scope, raw) = id.strip_prefix('@')?.split_once(':')?;
    (scope.parse::<usize>().ok()? != 0 && !raw.is_empty()).then_some(raw)
}

fn query(
    s: &mut State,
    host: &str,
    method: &'static str,
    params: Value,
    apply: impl FnOnce(&mut Workers, Value) -> Result<(), serde_json::Error> + 'static,
) {
    let w = &mut s.inspector.workers;
    let token = (host.to_string(), method);
    if w.writing || !w.busy.insert(token.clone()) {
        return;
    }
    let generation = w.generation;
    s.request(host, method, params, move |s, result, _| {
        let w = &mut s.inspector.workers;
        if w.generation != generation || w.parent != s.active {
            return;
        }
        w.busy.remove(&token);
        if !token.0.is_empty() && !w.available(&token.0) {
            return;
        }
        let key = if token.0.is_empty() {
            method.to_string()
        } else {
            format!("{} · {method}", token.0)
        };
        match result.and_then(|data| apply(w, data).map_err(|e| e.to_string())) {
            Ok(()) => {
                w.errors.remove(&key);
            }
            Err(error) => {
                if method == "workers.capacity" {
                    w.capacity.remove(&token.0);
                }
                w.errors.insert(key, error);
            }
        }
    });
}

fn refresh(s: &mut State, tx: &mut Tx) {
    let w = &mut s.inspector.workers;
    let Some(parent) = w.parent.clone() else {
        return;
    };
    if w.writing {
        return;
    }
    w.next = tx.clock() + 3.;
    tx.wake_at(w.next);

    let args = json!({"parent":parent});
    query(s, "", "workers.list", args.clone(), |w, data| {
        w.load(serde_json::from_value(data)?);
        Ok(())
    });
    query(s, "", "workers.queue", args.clone(), |w, data| {
        w.queue = Some(serde_json::from_value(data)?);
        Ok(())
    });
    query(s, "", "workers.jobs", args, |w, data| {
        w.jobs = serde_json::from_value(data)?;
        if let Some(report) = &w.report
            && !w.jobs.iter().any(|j| report["job"] == j.job)
        {
            w.report = None;
        }
        Ok(())
    });
    query(s, "", "hub.environments", json!({}), |w, data| {
        let initial = w.hosts.is_empty();
        w.accept_hosts(serde_json::from_value(data)?);
        if initial && w.hosts.iter().any(|h| h.online) {
            w.next = 0.;
        }
        Ok(())
    });
    let machines = s
        .inspector
        .workers
        .hosts
        .iter()
        .filter(|h| h.online && !h.name.is_empty())
        .filter(|h| s.machines.iter().any(|m| m.key == h.name && m.online))
        .map(|h| h.name.clone())
        .collect::<Vec<_>>();
    for machine in machines {
        let name = machine.clone();
        if !s.inspector.workers.agents.contains_key(&machine) {
            query(s, &machine, "agents.list", json!({}), move |w, data| {
                let mut agents: Vec<AgentDef> = serde_json::from_value(data)?;
                agents.retain(|a| a.chat.is_some() && a.installed != Some(false));
                w.agents.insert(name, agents);
                Ok(())
            });
        }
        let name = machine.clone();
        query(
            s,
            &machine,
            "workers.capacity",
            json!({}),
            move |w, data| {
                w.capacity.insert(name, serde_json::from_value(data)?);
                Ok(())
            },
        );
        if s.inspector.workers.showing_history.as_ref() == Some(&machine) {
            let name = machine.clone();
            let start = chrono::Local::now().timestamp_millis() - 3_600_000;
            query(
                s,
                &machine,
                "usage.history",
                json!({"since":start,"points":96}),
                move |w, data| {
                    w.history.insert(name, serde_json::from_value(data)?);
                    Ok(())
                },
            );
        }
    }
    tx.request_poll();
}

fn write(s: &mut State, method: &'static str, mut data: Value, tx: &mut Tx) {
    if !available(s) {
        return;
    }
    let ui = &mut s.inspector.workers;
    if ui.writing || ui.parent != s.active {
        return;
    }
    data["parent"] = json!(ui.parent);
    ui.writing = true;
    ui.generation = ui.generation.wrapping_add(1);
    let generation = ui.generation;
    ui.picker = None;
    ui.busy.clear();
    ui.errors.remove("action");
    s.request("", method, data.clone(), move |s, result, tx| {
        let ui = &mut s.inspector.workers;
        if generation != ui.generation || ui.parent != s.active {
            return;
        }
        ui.writing = false;
        match result {
            Ok(_) if method == "workers.configure" => {
                ui.saved = Some(ui.draft.clone());
                ui.conflict = false;
                ui.report = None;
                ui.jobs.clear();
                ui.queue = None;
                s.notice = Some(
                    if ui.draft.is_empty() {
                        "Remote delegation disabled."
                    } else {
                        "Worker access saved for this chat."
                    }
                    .into(),
                );
            }
            Ok(_) if method == "workers.enqueue" && data["prompt"] == ui.brief.text => {
                ui.brief = TextEdit::new(String::new()).with_return_inserts_newline(true);
            }
            Ok(_) => {}
            Err(error) => {
                ui.errors.insert("action".into(), error);
            }
        }
        refresh(s, tx);
    });
    tx.request_poll();
}

pub(crate) fn render(s: &State, cx: &Cx<State>) -> Option<El> {
    visible(s).then(|| view::render(s, cx.window_width(), cx.window_height()))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn worker(machine: &str) -> Target {
        Target {
            machine: machine.into(),
            agent: "codex".into(),
            project_id: "p".into(),
            model: "".into(),
            limit: 4,
            followups: false,
            min_free_mib: 0,
            max_cpu: None,
        }
    }

    #[test]
    fn access_changes_disarm_enqueue_instead_of_overwriting_an_open_draft() {
        let mut ui = Workers {
            queue: Some(vec![]),
            ..Default::default()
        };
        ui.load(vec![worker("a")]);
        assert!(ui.ready());
        ui.draft[0].followups = true;
        assert!(!ui.ready());
        ui.load(vec![]);
        assert!(ui.conflict && !ui.ready());
        assert!(ui.draft[0].followups);
    }

    #[test]
    fn a_removed_host_cannot_keep_its_capacity_or_agents() {
        let mut ui = Workers::default();
        ui.capacity.insert(
            "a".into(),
            Capacity {
                active: 0,
                cpu: None,
                free_mib: None,
            },
        );
        ui.agents.insert("a".into(), vec![]);
        ui.accept_hosts(vec![Host {
            name: "a".into(),
            online: false,
        }]);
        assert!(ui.agents.is_empty() && ui.capacity.is_empty());
    }
}
