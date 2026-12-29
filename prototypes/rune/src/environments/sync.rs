//! One-way settings sync. The first state after startup is a baseline. Only
//! a local edit or an explicit action may cause a write to another machine.
use super::*;
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

const PARTS: [(&str, &str); 3] = [
    ("app", "Settings"),
    ("keys", "Shortcuts"),
    ("plugins", "Plugins and themes"),
];

#[derive(Default, Clone, PartialEq, Eq)]
struct Selection {
    names: BTreeSet<String>,
    parts: BTreeSet<String>,
    auto: bool,
}
impl Selection {
    fn read(value: &Value) -> Self {
        let list = |key: &str| {
            value[key]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect::<BTreeSet<_>>()
        };
        let mut parts = list("sync_parts");
        parts.retain(|p| PARTS.iter().any(|(id, _)| id == p));
        if !value["sync_parts"].is_array() {
            parts.extend(PARTS.map(|(key, _)| key.to_string()));
        }
        Self {
            names: list("sync_to"),
            parts,
            auto: value["sync_auto"] == true,
        }
    }
    fn patch(&self) -> Value {
        json!({"patch":crate::settings::sparse(json!({"sync_to":self.names,"sync_parts":self.parts,"sync_auto":self.auto}))})
    }
    fn ready(&self) -> bool {
        !self.names.is_empty() && !self.parts.is_empty()
    }
}

#[derive(Default)]
pub(super) struct Sync {
    loaded: bool,
    current: Selection,
    draft: Selection,
    due: Option<Instant>,
    missed: BTreeSet<String>,
    queue: BTreeSet<String>,
    busy: BTreeSet<String>,
    results: BTreeMap<String, Result<String, String>>,
    saving: bool,
    revision: u64,
}

impl Sync {
    fn invalidate(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.due = None;
        self.queue.clear();
        self.busy.clear();
        self.missed.clear();
    }
    fn schedule(&mut self) {
        if self.loaded && self.current.auto && self.current.ready() {
            self.queue = self.current.names.clone();
            self.due = Some(Instant::now() + Duration::from_millis(800));
        }
    }
    fn online(&mut self, name: &str) {
        if self.missed.remove(name) && self.current.auto && self.current.names.contains(name) {
            self.queue.insert(name.into());
            self.due = Some(Instant::now() + Duration::from_millis(300));
        }
    }
}

pub(super) fn preferences(s: &mut State, data: &Value) {
    let sync = &mut s.environments.sync;
    let selected = Selection::read(data);
    if !sync.loaded || selected != sync.current {
        let changed = sync.loaded;
        sync.invalidate();
        sync.current = selected.clone();
        sync.draft = selected;
        sync.loaded = true;
        if changed {
            sync.schedule();
        }
    }
}
pub(super) fn detached(s: &mut State, key: &str) {
    let sync = &mut s.environments.sync;
    sync.current.names.remove(key);
    sync.draft.names.remove(key);
    sync.missed.remove(key);
    sync.queue.remove(key);
    sync.busy.remove(key);
    sync.results.remove(key);
}
pub(super) fn connection(s: &mut State, key: &str, online: bool) {
    if online && !key.is_empty() {
        s.environments.sync.online(key);
    }
}
pub(super) fn event(s: &mut State, name: &str) {
    if !s.sample && matches!(name, "app.changed" | "keys.changed" | "plugins.changed") {
        s.environments.sync.schedule();
    }
}
pub(super) fn tick(s: &mut State, tx: &mut Tx) -> bool {
    let sync = &mut s.environments.sync;
    let Some(at) = sync.due else {
        return false;
    };
    if at > Instant::now() {
        tx.wake_after(at.saturating_duration_since(Instant::now()));
        return false;
    }
    if !sync.busy.is_empty() || sync.saving {
        return false;
    }
    sync.due = None;
    let targets = std::mem::take(&mut sync.queue);
    if !s.sample && sync.current.auto {
        copy(s, targets);
    }
    true
}
pub(super) fn open(s: &mut State) {
    let sync = &mut s.environments.sync;
    sync.draft = sync.current.clone();
    if !s.sample && !sync.loaded {
        crate::settings::load(s);
    }
}
fn describe(value: Value) -> Result<String, String> {
    let mut list = vec![];
    if value["app"] == true {
        list.push("settings".into());
    }
    if value["keys"] == true {
        list.push("shortcuts".into());
    }
    if value["plugins"] == true {
        list.push(format!(
            "plugins ({} files)",
            value["files"].as_u64().unwrap_or_default()
        ));
    }
    Ok(if list.is_empty() {
        "Already in sync".into()
    } else {
        format!("Copied {}", list.join(", "))
    })
}
fn copy(s: &mut State, targets: BTreeSet<String>) {
    let sync = &mut s.environments.sync;
    if s.sample || !sync.current.ready() || !sync.busy.is_empty() {
        return;
    }
    let revision = sync.revision;
    for name in targets {
        if name.is_empty() || !sync.current.names.contains(&name) {
            continue;
        }
        if s.machines.iter().any(|m| m.key == name && m.online) {
            sync.missed.remove(&name);
            sync.busy.insert(name.clone());
            sync.results.remove(&name);
        } else {
            if sync.current.auto {
                sync.missed.insert(name.clone());
            }
            sync.results.insert(name, Err("Offline".into()));
        }
    }
    if sync.busy.is_empty() {
        return;
    }
    let parts = sync.current.parts.clone();
    s.request(
        "",
        "sync.export",
        json!({"parts":parts}),
        move |s, bundle, _| {
            let sync = &mut s.environments.sync;
            if sync.revision != revision {
                return;
            }
            let targets = sync.busy.clone();
            for name in targets {
                let Ok(bundle) = &bundle else {
                    sync_result(
                        s,
                        revision,
                        &name,
                        Err("Could not export local settings.".into()),
                    );
                    continue;
                };
                let target = name.clone();
                s.request(
                    &name,
                    "sync.import",
                    json!({"bundle":bundle}),
                    move |s, r, _| sync_result(s, revision, &target, r.and_then(describe)),
                );
            }
        },
    );
}
fn sync_result(s: &mut State, revision: u64, name: &str, result: Result<String, String>) {
    let sync = &mut s.environments.sync;
    if sync.revision != revision || !sync.busy.remove(name) {
        return;
    }
    if result.is_err() && sync.current.auto && !s.machines.iter().any(|m| m.key == name && m.online)
    {
        sync.missed.insert(name.into());
    }
    sync.results.insert(name.into(), result);
}
fn save(s: &mut State, tx: &mut Tx) {
    let sync = &mut s.environments.sync;
    if s.sample || !sync.loaded || sync.saving || !sync.busy.is_empty() {
        return;
    }
    sync.saving = true;
    let patch = sync.draft.patch();
    s.environments.errors.remove("sync");
    s.request("", "app.set", patch, |s, r, _| {
        s.environments.sync.saving = false;
        match r {
            Ok(data) => crate::settings::apply(s, &data),
            Err(error) => {
                s.environments.errors.insert("sync".into(), error);
            }
        }
    });
    tx.request_poll();
}
fn toggle(list: &mut BTreeSet<String>, value: &str) {
    if !list.remove(value) {
        list.insert(value.into());
    }
}
pub(super) fn view(s: &State) -> El {
    let t = &s.theme;
    let sync = &s.environments.sync;
    let mut body=col().w_full().gap(10.).child(title("Sync settings",t))
        .child(intro("Copy the selected settings from this daemon to the selected machines. This can overwrite their preferences. Plugin files may include code and private text.",t));
    if s.sample || !sync.loaded {
        return body
            .child(intro("Connect to a live daemon to sync preferences.", t))
            .child(done(t));
    }
    let mut parts = row().gap(6.).w_full().flex_wrap();
    for (id, caption) in PARTS {
        parts = parts.child(
            pill(
                format!("sync-{id}"),
                caption,
                t,
                sync.draft.parts.contains(id),
                true,
            )
            .on_press(move |s: &mut State| toggle(&mut s.environments.sync.draft.parts, id)),
        );
    }
    body = body.child(parts);
    let mut count = 0;
    for m in s.machines.iter().filter(|m| !m.key.is_empty()) {
        count += 1;
        let name = m.key.clone();
        let (status, color) = if sync.busy.contains(&name) {
            ("Copying…", t.accent)
        } else if sync.missed.contains(&name) {
            ("Waiting for connection", t.waiting)
        } else if !m.online {
            ("Offline", t.muted)
        } else {
            match sync.results.get(&name) {
                Some(Ok(text)) => (text.as_str(), t.idle),
                Some(Err(text)) => (text.as_str(), t.error),
                None => ("Online", t.muted),
            }
        };
        body = body.child(
            row()
                .w_full()
                .center_y()
                .gap(8.)
                .child(
                    pill(
                        format!("sync-to-{count}"),
                        &m.name,
                        t,
                        sync.draft.names.contains(&name),
                        true,
                    )
                    .on_press(move |s: &mut State| {
                        toggle(&mut s.environments.sync.draft.names, &name)
                    }),
                )
                .child(label(status, 12., 400., color).shrink().wrap()),
        );
    }
    if count == 0 {
        body = body.child(intro("Add a machine first.", t));
    }
    body=body.child(pill("sync-auto",if sync.draft.auto{"Keep in sync · On"}else{"Keep in sync · Off"},t,sync.draft.auto,true)
        .on_press(|s:&mut State|{let v=&mut s.environments.sync.draft.auto;*v=!*v;}))
        .child(intro("When enabled, saving this selection or changing local settings pushes updates. Offline destinations catch up on reconnect.",t));
    let mut actions = row().w_full().gap(8.).center_y().child(spring());
    if !sync.saving && sync.busy.is_empty() {
        if sync.current != sync.draft {
            actions =
                actions.child(pill("sync-save", "Save selection", t, false, false).on_press(save));
        } else if sync.current.ready() {
            actions = actions.child(
                pill("sync-now", "Copy selected now", t, false, false).on_press(
                    |s: &mut State, tx: &mut Tx| {
                        copy(s, s.environments.sync.current.names.clone());
                        tx.request_poll();
                    },
                ),
            );
        }
    }
    body.child(actions.child(done(t)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn idle_startup_has_no_writes_and_retry_is_scoped() {
        let value =
            json!({"sync_auto":true,"sync_to":["odin","freja"],"sync_parts":["keys","other"]});
        let mut state = Sync {
            current: Selection::read(&value),
            loaded: true,
            ..Default::default()
        };
        assert!(state.due.is_none());
        assert_eq!(
            state.current.patch()["patch"]["sync_parts"],
            json!(["keys"])
        );
        state.online("odin");
        assert!(state.due.is_none());
        state.missed.insert("freja".into());
        state.online("freja");
        assert_eq!(state.queue, BTreeSet::from(["freja".into()]));
        state.invalidate();
        state.missed.insert("deleted".into());
        state.online("deleted");
        assert!(state.queue.is_empty());
        state.schedule();
        assert_eq!(state.queue, state.current.names);
    }
}
