//! Per-window thread organization. Visible route indexes are temporary, so
//! persist the owning daemon, raw session id and creation time together.
use super::*;
use crate::environments::placement;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Preferences {
    pub(super) mode: Mode,
    pub(super) mode_set: bool,
    pub(super) layout: layout::Layout,
    pub(super) by_created: bool,
    pub(super) hide_empty: bool,
    pub(super) show_terminals: bool,
    #[serde(skip_serializing_if = "placement::Preferences::empty")]
    placement: placement::Preferences,
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    last_agents: HashMap<String, LastAgent>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    bot_pins: Vec<crate::pages::BotPin>,
    pub(super) folded: HashSet<String>,
    pub(super) pinned: Vec<String>,
    pub(super) groups: HashMap<String, Folder>,
    pub(super) snoozed: HashMap<String, i64>,
    pub(super) seen: HashMap<String, i64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Folder {
    pub id: String,
    pub name: String,
    pub icon: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LastAgent {
    pub agent: String,
    pub model: String,
    pub terminal: bool,
    pub effort: Option<saturn_base::protocol::Effort>,
}

impl LastAgent {
    fn valid(&self) -> bool {
        !self.agent.trim().is_empty()
            && self.agent.len() <= 256
            && self.model.len() <= 1024
            && !self
                .agent
                .chars()
                .chain(self.model.chars())
                .any(char::is_control)
    }
}

fn last_key(s: &State, machine: &str) -> Option<String> {
    let marker = format!("last-agent:{machine}");
    if s.sample {
        return Some(saturn_rune::package::digest(marker.as_bytes()));
    }
    s.client.as_ref()?.draft_key(machine, marker.as_bytes())
}

pub(crate) fn last_agent<'a>(s: &'a State, machine: &str) -> Option<&'a LastAgent> {
    s.sidebar.saved.last_agents.get(&last_key(s, machine)?)
}

pub(crate) fn remember_agent(s: &mut State, machine: &str, choice: LastAgent) {
    let Some(key) = last_key(s, machine) else {
        return;
    };
    let saved = &mut s.sidebar.saved.last_agents;
    if choice.valid()
        && (saved.len() < 128 || saved.contains_key(&key))
        && saved.get(&key) != Some(&choice)
    {
        saved.insert(key, choice);
        s.sidebar.dirty = true;
    }
}

pub(crate) fn archived(s: &mut State, machine: String, id: String, created: i64, tx: &mut Tx) {
    if let Some(connection) = s
        .client
        .as_ref()
        .and_then(|c| c.draft_key(&machine, b"archive"))
    {
        s.sidebar.undoable(
            "Archived",
            Undo::Archive {
                machine,
                id,
                created,
                connection,
            },
            tx,
        );
    }
}

impl Sidebar {
    pub(crate) fn placement(&self) -> &placement::Preferences {
        &self.saved.placement
    }
    pub(crate) fn update_placement(&mut self) -> &mut placement::Preferences {
        self.dirty = true;
        &mut self.saved.placement
    }
    pub(crate) fn bot_pins(&self) -> &[crate::pages::BotPin] {
        &self.saved.bot_pins
    }
    pub(crate) fn update_bot_pins(&mut self) -> &mut Vec<crate::pages::BotPin> {
        self.dirty = true;
        &mut self.saved.bot_pins
    }
}

impl Preferences {
    pub(crate) fn validate(&self) -> Result<()> {
        self.layout.validate()?;
        ensure!(self.placement.valid(),"Invalid automatic chat limits");
        crate::pages::BotPin::validate(&self.bot_pins)?;
        ensure!(
            self.last_agents.len() <= 128
                && self.last_agents.iter().all(|(key, value)| key.len() == 64
                    && key.bytes().all(|b| b.is_ascii_hexdigit())
                    && value.valid()),
            "Invalid agent selection"
        );
        for size in [
            self.folded.len(),
            self.pinned.len(),
            self.groups.len(),
            self.snoozed.len(),
            self.seen.len(),
        ] {
            ensure!(size <= 8192, "Too many saved thread settings");
        }
        ensure!(
            self.pinned.iter().collect::<HashSet<_>>().len() == self.pinned.len(),
            "Duplicate pinned thread"
        );
        ensure!(
            self.groups
                .values()
                .all(|g| uuid::Uuid::parse_str(&g.id).is_ok()
                    && !g.name.trim().is_empty()
                    && g.name.chars().count() <= 80
                    && g.icon.chars().count() <= 8
                    && !g.name.chars().chain(g.icon.chars()).any(char::is_control)),
            "Invalid thread group"
        );
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct Organization {
    pub selected: HashSet<String>,
    pub anchor: Option<String>,
    pub busy: HashSet<String>,
    pub background: HashMap<String, u64>,
    pub questions: HashSet<String>,
    pub previous: Option<String>,
    undo: Option<(String, Undo, i64)>,
}

enum Undo {
    Archive {
        machine: String,
        id: String,
        created: i64,
        connection: String,
    },
    Draft(Box<crate::view::drafts::Record>),
    Pin(Vec<String>),
    Group(HashMap<String, Folder>),
    Snooze(Vec<(String, Option<i64>)>),
}

impl Sidebar {
    pub(crate) fn restore(&mut self, prefs: Preferences) {
        self.saved = prefs;
        self.dirty = false;
        self.dialog = None;
        self.row_editor = false;
        self.intent = Default::default();
        self.menu = None;
        self.org.undo = None;
        self.org.previous = None;
        self.org.selected.clear();
        self.org.anchor = None;
    }

    pub(crate) fn changed(&mut self) -> Option<&Preferences> {
        std::mem::take(&mut self.dirty).then_some(&self.saved)
    }

    pub(crate) fn status(&mut self, id: &str, row: &serde_json::Value) {
        let o = &mut self.org;
        if row["busy"] == true {
            o.busy.insert(id.to_owned());
        } else {
            o.busy.remove(id);
        }
        if row["approvals"].as_array().is_some_and(|a| {
            a.iter()
                .any(|v| v["questions"].as_array().is_some_and(|q| !q.is_empty()))
        }) {
            o.questions.insert(id.to_owned());
        } else {
            o.questions.remove(id);
        }
        if let Some(n) = row["background"].as_u64().filter(|n| *n > 0) {
            o.background.insert(id.to_owned(), n);
        } else {
            o.background.remove(id);
        }
    }

    pub(crate) fn clear_status(&mut self, owners: &HashMap<String, String>, host: &str) {
        let keep = |id: &String| owners.get(id).is_some_and(|owner| owner != host);
        self.org.busy.retain(keep);
        self.org.questions.retain(keep);
        self.org.background.retain(|id, _| keep(id));
    }

    fn undoable(&mut self, title: &str, change: Undo, tx: &mut Tx) {
        self.org.undo = Some((title.to_owned(), change, now() + 8_000));
        self.dirty = true;
        tx.wake_after(Duration::from_secs(8));
    }
}

pub(super) fn raw<'a>(machine: &str, id: &'a str) -> &'a str {
    if !machine.is_empty()
        && id.starts_with('@')
        && let Some((_, raw)) = id.split_once(':')
    {
        raw
    } else {
        id
    }
}

pub(super) fn key(s: &State, row: &Session) -> String {
    let owner = s.machine(&row.id);
    format!(
        "{}:{}:{}:{}",
        owner.len(),
        owner,
        row.created_at,
        raw(owner, &row.id)
    )
}

pub(super) fn section(s: &State, id: &str) -> String {
    let bare = id.strip_prefix("settled:").unwrap_or(id);
    let owner = s.machine(bare);
    if owner.is_empty() {
        return id.into();
    }
    format!(
        "{}{}:{}:{}",
        if bare != id { "settled:" } else { "" },
        owner.len(),
        owner,
        raw(owner, bare)
    )
}

pub(super) fn find<'a>(s: &'a State, id: &str) -> Option<&'a Session> {
    s.sessions.iter().find(|row| row.id == id && !row.archived)
}

// The first snapshot is a baseline. A later update can finish an agent
// before its user ever selects it, including a tab in a hidden workspace.
pub(crate) fn observe(s: &mut State, row: &Session) {
    if row.kind != SessionKind::Agent || row.archived {
        return;
    }
    let id = key(s, row);
    if let std::collections::hash_map::Entry::Vacant(slot) = s.sidebar.saved.seen.entry(id) {
        slot.insert(row.last_activity);
        s.sidebar.dirty = true;
    }
}

pub(super) fn seen(s: &State, row: &Session) -> bool {
    s.sidebar
        .saved
        .seen
        .get(&key(s, row))
        .is_none_or(|stamp| row.last_activity <= *stamp)
}

pub(super) fn needs_response(s: &State, row: &Session) -> bool {
    needs_input(s, row)
        || crate::view::members(s, row)
            .into_iter()
            .any(|r| needs_input(s, r))
}

fn needs_input(s: &State, row: &Session) -> bool {
    s.waiting.contains(&row.id)
        || s.sidebar.org.questions.contains(&row.id)
        || crate::chat::limited(s, &row.id)
        || crate::settings::packages::mcp::waiting(s, &row.id) > 0
        || row.status == SessionStatus::Exited && row.exit_code.is_some_and(|n| n != 0)
}

pub(crate) fn on_screen(s: &State) -> Vec<String> {
    if !s.page.is_empty() || s.active.is_none() {
        return vec![];
    }
    crate::view::panel_keys(s)
        .into_iter()
        .filter_map(|id| match id.as_str() {
            saturn_client::panes::MAIN => s.workspace_session().map(|row| row.id.clone()),
            saturn_client::panes::EDITOR => None,
            _ => Some(id),
        })
        .collect()
}

fn mark(s: &mut State, ids: &[String], read: bool) {
    let visible = if read { vec![] } else { on_screen(s) };
    for id in ids {
        if let Some(row) =
            find(s, id).filter(|r| r.kind == SessionKind::Agent && !visible.contains(id))
        {
            let stamp = if read {
                row.last_activity
            } else {
                row.last_activity.saturating_sub(1)
            };
            let key = key(s, row);
            let seen = &mut s.sidebar.saved.seen;
            if seen.get(&key) != Some(&stamp) {
                seen.insert(key, stamp);
                s.sidebar.dirty = true;
            }
        }
    }
    if s.sidebar.saved.seen.len() > 500 {
        let keep = ids
            .iter()
            .filter_map(|id| find(s, id).map(|row| key(s, row)))
            .collect::<HashSet<_>>();
        let seen = &mut s.sidebar.saved.seen;
        let mut keys = seen
            .iter()
            .map(|(key, stamp)| (keep.contains(key), *stamp, key.clone()))
            .collect::<Vec<_>>();
        keys.sort_unstable();
        for (_, _, k) in keys.into_iter().take(seen.len() - 500) {
            seen.remove(&k);
        }
    }
}

pub(crate) fn removed(s: &mut State, id: &str) {
    if let Some(key) = find(s, id).map(|row| key(s, row)) {
        s.sidebar.dirty |= s.sidebar.saved.snoozed.remove(&key).is_some();
    }
    let org = &mut s.sidebar.org;
    org.selected.remove(id);
    org.busy.remove(id);
    org.questions.remove(id);
    org.background.remove(id);
    if org.anchor.as_deref() == Some(id) {
        org.anchor = None;
    }
}

pub(crate) fn tick(s: &mut State, tx: &mut Tx) -> bool {
    let intent_changed = intent::tick(s, tx) | search::tick(s, tx);
    let was_dirty = s.sidebar.dirty;
    let time = now();
    let expired = s
        .sidebar
        .org
        .undo
        .as_ref()
        .is_some_and(|(_, _, end)| *end <= time);
    if expired {
        s.sidebar.org.undo = None;
    }
    let visible = on_screen(s);
    mark(s, &visible, true);
    if s.sidebar.org.previous != s.active {
        s.sidebar.org.previous = s.active.clone();
        if let Some(row) = s.active()
            && let Some(g) = s.sidebar.saved.groups.get(&key(s, row))
        {
            let suffix = format!("|{}", g.id);
            let folded = &mut s.sidebar.saved.folded;
            let old = folded.len();
            folded.retain(|name| !name.ends_with(&suffix));
            s.sidebar.dirty |= old != folded.len();
        }
    }
    if !s.sidebar.saved.snoozed.is_empty() {
        let mut wake = HashSet::new();
        for row in &s.sessions {
            let k = key(s, row);
            if s.sidebar.saved.snoozed.contains_key(&k) && (row.archived || needs_response(s, row))
            {
                wake.insert(k);
            }
        }
        let slept = &mut s.sidebar.saved.snoozed;
        let old = slept.len();
        slept.retain(|key, at| *at > time && !wake.contains(key));
        s.sidebar.dirty |= old != slept.len();
        if let Some(at) = slept.values().min() {
            tx.wake_after(Duration::from_millis((at - time).clamp(1, 60_000) as u64));
        }
    }
    if !s.sidebar.org.selected.is_empty() {
        s.sidebar
            .org
            .selected
            .retain(|id| s.sessions.iter().any(|row| row.id == *id && !row.archived));
    }
    intent_changed || expired || was_dirty || s.sidebar.dirty
}

pub(super) fn assign(s: &mut State, keys: &[String], folder: Option<Folder>, tx: &mut Tx) {
    let undo = Undo::Group(s.sidebar.saved.groups.clone());
    for id in keys {
        if let Some(g) = &folder {
            s.sidebar.saved.groups.insert(id.clone(), g.clone());
        } else {
            s.sidebar.saved.groups.remove(id);
        }
    }
    s.sidebar.undoable(
        if folder.is_some() {
            "Grouped"
        } else {
            "Ungrouped"
        },
        undo,
        tx,
    );
}

pub(super) fn schedule(s: &mut State, keys: &[String], at: Option<i64>, tx: &mut Tx) {
    let map = &mut s.sidebar.saved.snoozed;
    let before = keys
        .iter()
        .map(|k| (k.clone(), map.get(k).copied()))
        .collect();
    for k in keys {
        if let Some(at) = at {
            map.insert(k.clone(), at);
        } else {
            map.remove(k);
        }
    }
    s.sidebar.undoable(
        if at.is_some() { "Snoozed" } else { "Awake" },
        Undo::Snooze(before),
        tx,
    );
}

pub(super) fn discard(s: &mut State, key: &str, tx: &mut Tx) {
    if let Some(record) = crate::view::drafts::discard(s, key) {
        s.sidebar
            .undoable("Draft discarded", Undo::Draft(Box::new(record)), tx);
    }
}

fn undo(s: &mut State, tx: &mut Tx) {
    let Some((_, op, until)) = s.sidebar.org.undo.take() else {
        return;
    };
    if now() > until {
        return;
    }
    let prefs = &mut s.sidebar.saved;
    match op {
        Undo::Archive {
            machine,
            id,
            created,
            connection,
        } => {
            if s.client
                .as_ref()
                .and_then(|c| c.draft_key(&machine, b"archive"))
                .as_ref()
                != Some(&connection)
            {
                s.error = Some("Reconnect the original machine to reopen this thread.".into());
                return;
            }
            s.request(
                &machine.clone(),
                "sessions.archive",
                json!({"id":id,"archived":false}),
                move |s, result, tx| {
                    let result = result.and_then(|row| {
                        if row["id"] == id
                            && row["createdAt"] == created
                            && row["archived"] == false
                        {
                            Ok(row)
                        } else {
                            Err("The restored thread changed. Check thread history.".into())
                        }
                    });
                    s.open_reply(&machine, result, tx);
                },
            );
        }
        Undo::Draft(record) => crate::view::drafts::undo(s, *record),
        Undo::Pin(ids) => prefs.pinned = ids,
        Undo::Group(groups) => prefs.groups = groups,
        Undo::Snooze(ids) => {
            for (k, value) in ids {
                if let Some(at) = value {
                    prefs.snoozed.insert(k, at);
                } else {
                    prefs.snoozed.remove(&k);
                }
            }
        }
    }
    s.sidebar.dirty = true;
    tx.request_poll();
}

#[derive(Clone, Copy)]
pub(super) enum Action {
    Pin(bool),
    Move(isize),
    Mark(bool),
    Snooze,
    Wake,
    Group,
    Ungroup,
}

pub(super) fn run(s: &mut State, ids: &[String], action: Action, tx: &mut Tx) {
    let keys = ids
        .iter()
        .filter_map(|id| find(s, id).map(|row| key(s, row)))
        .collect::<Vec<_>>();
    if keys.is_empty() || keys.len() != ids.len() {
        return;
    }
    s.sidebar.org.selected.clear();
    match action {
        Action::Pin(pin) => {
            let pins = &mut s.sidebar.saved.pinned;
            let before = Undo::Pin(pins.clone());
            pins.retain(|id| !keys.contains(id));
            if pin {
                pins.splice(..0, keys);
            }
            s.sidebar
                .undoable(if pin { "Pinned" } else { "Unpinned" }, before, tx);
        }
        Action::Move(by) => {
            let pins = &mut s.sidebar.saved.pinned;
            let Some(i) = pins.iter().position(|k| *k == keys[0]) else {
                return;
            };
            let before = Undo::Pin(pins.clone());
            let next = i.saturating_add_signed(by).min(pins.len() - 1);
            pins.swap(i, next);
            s.sidebar.undoable("Moved pin", before, tx);
        }
        Action::Mark(read) => {
            let mut all = ids.to_owned();
            for id in ids {
                if let Some(row) = find(s, id) {
                    all.extend(
                        crate::view::members(s, row)
                            .into_iter()
                            .map(|r| r.id.clone()),
                    );
                }
            }
            mark(s, &all, read)
        }
        Action::Group => schedule::open(s, keys, None, false, tx),
        Action::Ungroup => assign(s, &keys, None, tx),
        Action::Snooze => schedule::open(s, keys, None, true, tx),
        Action::Wake => schedule(s, &keys, None, tx),
    }
    tx.request_poll();
}

pub(super) fn reorder(s: &mut State, source: &str, target: &str, after: bool, tx: &mut Tx) {
    let pins = &mut s.sidebar.saved.pinned;
    if source == target || !pins.iter().any(|id| id == target) {
        return;
    }
    let Some(index) = pins.iter().position(|id| id == source) else {
        return;
    };
    let before = Undo::Pin(pins.clone());
    let key = pins.remove(index);
    let at = pins
        .iter()
        .position(|id| id == target)
        .expect("distinct target")
        + usize::from(after);
    pins.insert(at, key);
    if at != index {
        s.sidebar.undoable("Moved pin", before, tx);
    }
    tx.request_poll();
}

pub(super) fn select(s: &mut State, id: &str, tx: &mut Tx) {
    s.sidebar.visual=false;
    let mods = tx.mods();
    let add = mods.ctrl || mods.logo || mods.cmd;
    let range = mods.shift;
    if !range && !add {
        s.sidebar.org.selected.clear();
        s.sidebar.org.anchor = Some(id.to_owned());
        s.open(id, tx);
        return;
    }
    if range {
        let ids = visible(s);
        let start = s.sidebar.org.anchor.as_ref().or(s.active.as_ref());
        let Some(end) = ids.iter().position(|key| key == id) else {
            return;
        };
        let start = ids.iter().position(|key| Some(key) == start).unwrap_or(end);
        let selected = &mut s.sidebar.org.selected;
        if !add {
            selected.clear();
        }
        selected.extend(ids[start.min(end)..=start.max(end)].iter().cloned());
    } else {
        s.sidebar.org.anchor = Some(id.to_owned());
        if !s.sidebar.org.selected.remove(id) {
            s.sidebar.org.selected.insert(id.to_owned());
        }
    }
    tx.focus_when_shown(format!("rail-thread-{id}"), false);
}

pub(super) fn bar(s: &State, y: f32) -> Option<El> {
    let t = &s.theme;
    let n = s.sidebar.org.selected.len();
    let strip = row()
        .w_full()
        .h(28.)
        .gap(6.)
        .px(8.)
        .center_y()
        .fill(c(t.selected))
        .radius(8.);
    let item = |key: &str, text: &str| {
        button(key, text)
            .h(24.)
            .px(5.)
            .child(label(text, 12., 500., t.text))
    };
    if n > 0 {
        return Some(
            strip
                .child(label(format!("{n} selected"), 12., 500., t.text).grow(1.))
                .child(
                    item("rail-selected-read", "Read").on_press(|s: &mut State, tx: &mut Tx| {
                        let ids = s.sidebar.org.selected.iter().cloned().collect::<Vec<_>>();
                        run(s, &ids, Action::Mark(true), tx)
                    }),
                )
                .child(
                    tool(
                        "rail-selected-more",
                        "more",
                        "Selection actions",
                        14.,
                        t.text,
                    )
                    .on_press(move |s: &mut State, tx: &mut Tx| {
                        menus::show(s, Menu::Selection, y, tx)
                    }),
                )
                .child(
                    tool("rail-clear-selection", "x", "Clear selection", 14., t.text)
                        .on_press(|s: &mut State| { super::dismiss_selection(s); }),
                ),
        );
    }
    let (what, _, _) = s.sidebar.org.undo.as_ref()?;
    Some(
        strip
            .child(label(what, 12., 500., t.text).grow(1.))
            .child(item("rail-undo", "Undo").on_press(undo))
            .child(
                tool("rail-dismiss-undo", "x", "Dismiss", 14., t.text)
                    .on_press(|s: &mut State| s.sidebar.org.undo = None),
            ),
    )
}

pub(super) enum Entry<'a> {
    Head(&'a Folder, String, usize),
    Thread(&'a Session),
}

pub(super) fn entries<'a>(s: &'a State, g: &Group<'a>) -> Vec<Entry<'a>> {
    let mut members = HashMap::<&str, Vec<&Session>>::new();
    let groups = &s.sidebar.saved.groups;
    let mut items = Vec::new();
    if groups.is_empty() {
        return g.sessions.iter().map(|row| Entry::Thread(row)).collect();
    }
    for row in &g.sessions {
        if let Some(folder) = groups.get(&key(s, row)) {
            members.entry(&folder.id).or_default().push(row);
        }
    }
    for row in &g.sessions {
        if let Some(folder) = groups.get(&key(s, row)) {
            if let Some(rows) = members.remove(folder.id.as_str()) {
                let fold = format!("group:{}|{}", section(s, &g.key), folder.id);
                let closed = s.sidebar.saved.folded.contains(&fold);
                items.push(Entry::Head(folder, fold, rows.len()));
                if !closed {
                    items.extend(rows.into_iter().map(Entry::Thread));
                }
            }
        } else {
            items.push(Entry::Thread(row));
        }
    }
    items
}

pub(super) fn header(s: &State, folder: &Folder, fold: String, n: usize) -> El {
    let t = &s.theme;
    let id = folder.id.clone();
    let name = format!(
        "{} {}",
        if folder.icon.is_empty() {
            "◇"
        } else {
            &folder.icon
        },
        folder.name
    );
    let hidden = s.sidebar.saved.folded.contains(&fold);
    let options = format!("rail-folder-options-{fold}");
    row()
        .w_full()
        .h(27.)
        .pl(12.)
        .pr(4.)
        .gap(4.)
        .center_y()
        .child(
            button(format!("rail-folder-{fold}"), &name)
                .min_w(0.)
                .grow(1.)
                .h(26.)
                .gap(4.)
                .child(icon(if hidden { "chev-r" } else { "chev-d" }, 12., t.muted))
                .child(label(name, 12., 550., t.text).min_w(0.).grow(1.).truncate())
                .child(label(n.to_string(), 11., 500., t.dim))
                .on_press(move |s: &mut State| rows::toggle(s, &fold)),
        )
        .child(
            tool(
                options,
                "more",
                format!("Manage {}", folder.name),
                14.,
                t.muted,
            )
            .on_press(move |s: &mut State, tx: &mut Tx| {
                menus::show(s, Menu::Folder(id.clone()), 340., tx)
            }),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> (State, Tx) {
        let mut s = State::from_options(crate::Options {
            bundled: true,
            ..Default::default()
        });
        let mut tx = Tx::default();
        s.drain(&mut tx);
        (s, tx)
    }

    #[test]
    fn hidden_member_approval_wakes_the_root_and_mark_read_includes_its_tabs() {
        let (mut s, mut tx) = sample();
        let root = s.active().unwrap().clone();
        let mut side = root.clone();
        side.id = "hidden".into();
        side.status = SessionStatus::Idle;
        s.put_session("", side.clone());
        assert!(seen(&s, &side));
        s.dispatch("attach:hidden", &mut tx);
        s.dispatch("close_tab", &mut tx);
        assert!(
            crate::view::members(&s, &root)
                .iter()
                .any(|r| r.id == side.id)
        );
        side.last_activity += 100;
        s.put_session("", side.clone());
        assert!(!seen(&s, &side));
        assert_eq!(model::pressing(&s, &root).id, side.id);
        run(&mut s, &[root.id.clone()], Action::Mark(true), &mut tx);
        assert!(seen(&s, &side));
        let k = key(&s, &root);
        s.sidebar.saved.snoozed.insert(k.clone(), now() + 100_000);
        s.waiting.insert(side.id.clone());
        assert!(needs_response(&s, &root));
        assert!(Activity::of(&s, &root) == Activity::Waiting);
        tick(&mut s, &mut tx);
        assert!(!s.sidebar.saved.snoozed.contains_key(&k));
        assert!(!super::super::visible(&s).contains(&side.id));
    }

    #[test]
    fn bounded_read_markers_keep_visible_ids_distinct_from_remote_copies() {
        let (mut s, mut tx) = sample();
        let local = s.active().unwrap().clone();
        let mut remote = local.clone();
        remote.id = format!("@5:{}", local.id);
        s.put_session("lab", remote.clone());
        assert_ne!(key(&s, &local), key(&s, &remote));
        for n in 0..510 {
            s.sidebar
                .saved
                .seen
                .insert(format!("test:{n}:{}", local.id), local.last_activity + 50);
        }
        tick(&mut s, &mut tx);
        assert!(seen(&s, &local));
        assert_eq!(s.sidebar.saved.seen.len(), 500);
        mark(&mut s, &[local.id.clone(), remote.id.clone()], false);
        assert!(seen(&s, &local) && !seen(&s, &remote));
        assert_eq!(s.sidebar.saved.seen.len(), 500);
    }

    #[test]
    fn snoozed_sessions_wake_on_approval_exit_and_archive_and_forget_stale_status() {
        let (mut s, mut tx) = sample();
        let mut row = s.active().unwrap().clone();
        row.id = "wake".into();
        row.status = SessionStatus::Idle;
        s.put_session("", row.clone());
        let id = key(&s, &row);
        let snooze = |s: &mut State, tx: &mut Tx| {
            schedule(s, std::slice::from_ref(&id), Some(now() + 60000), tx);
            assert!(s.sidebar.saved.snoozed.contains_key(&id));
        };
        snooze(&mut s, &mut tx);
        s.waiting.insert(row.id.clone());
        tick(&mut s, &mut tx);
        assert!(!s.sidebar.saved.snoozed.contains_key(&id));
        s.waiting.remove(&row.id);
        snooze(&mut s, &mut tx);
        row.status = SessionStatus::Exited;
        row.exit_code = Some(1);
        s.put_session("", row.clone());
        tick(&mut s, &mut tx);
        assert!(!s.sidebar.saved.snoozed.contains_key(&id));
        row.status = SessionStatus::Running;
        row.exit_code = None;
        s.put_session("", row.clone());
        s.sidebar
            .status(&row.id, &json!({"busy":true,"background":2}));
        snooze(&mut s, &mut tx);
        row.archived = true;
        s.put_session("", row);
        assert!(!s.sidebar.saved.snoozed.contains_key(&id));
        assert!(!s.sidebar.org.busy.contains("wake"));
        assert!(!s.sidebar.org.background.contains_key("wake"));
    }
}
