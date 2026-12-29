//! Small desktop dialogs. The in-memory demo and connected sessions never
//! share an RPC path. An update requires confirmation of its exact target.
mod history;
mod machines;
mod manage;
mod pair;
pub(crate) mod placement;
mod process;
pub(crate) use process::{Action as Process, confirm as confirm_process};
mod projects;
pub(crate) use projects::remove_project;
mod sync;
mod terminals;
mod transfer;
mod updates;

use crate::{
    Appearance, State,
    style::{c, icon, label, mono, spring},
    terminal,
};
use rune_ui::{Color, Cx, El, ScrollSpec, TextEdit, TextStyle, Tx, col, el, row, text_input};
use saturn_base::protocol::{Session, SessionStatus, SessionView, UpdateStatus};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Copy, Clone, PartialEq)]
enum Dialog {
    History,
    Machines,
    Pair,
    Process,
    Remove,
    Sync,
    Terminals,
    Transfer,
    Updates,
}

#[derive(Default)]
pub struct Environments {
    dialog: Option<Dialog>,
    history: history::History,
    manage: manage::Manage,
    pair: pair::Panel,
    process: Option<process::Target>,
    remove: Option<projects::Removal>,
    sync: sync::Sync,
    transfer: transfer::Transfer,
    generation: u64,
    errors: BTreeMap<String, String>,
    hosts: Vec<Host>,
    icons: BTreeMap<String, String>,
    editing: Option<String>,
    placement_editor: Option<String>,
    assignments: HashMap<String,u32>,
    custom: TextEdit,
    saving: bool,
    pending: usize,
    remote: HashMap<String, terminals::Remote>,
    connected: Option<String>,
    statuses: BTreeMap<String, UpdateStatus>,
    update_busy: HashSet<String>,
    expanded: HashSet<String>,
    picker: Option<String>,
    channel_input: Option<(String, TextEdit)>,
    confirm: Option<updates::Confirmation>,
}

#[derive(Default)]
struct Host {
    key: String,
    name: String,
    online: bool,
    url: String,
    cpu: Option<f64>,
    icon: Option<String>,
    version: Option<String>,
    error: Option<String>,
}

impl Environments {
    fn reset(&mut self, dialog: Option<Dialog>) {
        *self = Self {
            dialog,
            generation: self.generation.wrapping_add(1),
            icons: std::mem::take(&mut self.icons),
            assignments: std::mem::take(&mut self.assignments),
            statuses: std::mem::take(&mut self.statuses),
            sync: std::mem::take(&mut self.sync),
            ..Default::default()
        };
    }
}

pub fn visible(s: &State) -> bool {
    s.environments.dialog.is_some()
}

pub(crate) fn send(s: &mut State, id: &str, tx: &mut Tx) {
    transfer::live(s, id, tx);
}

pub(crate) fn send_saved(s: &mut State, machine: &str, session: &str, copy: &Value, tx: &mut Tx) {
    transfer::saved(s, machine, session, copy, tx);
}

pub(crate) fn preferences(s: &mut State, data: &Value) {
    sync::preferences(s, data);
}

pub(crate) fn connection(s: &mut State, machine: &str, online: bool) {
    sync::connection(s, machine, online);
    if let Some(host) = s.environments.hosts.iter_mut().find(|h| h.key == machine) {
        host.online = online;
    }
    if !online {
        pair::reset(s, machine);
        process::disconnected(s, machine);
        updates::disconnected(s, machine);
        if s.environments
            .remove
            .as_ref()
            .is_some_and(|r| r.machine == machine)
            && !projects::busy(s)
        {
            s.environments.remove = None;
        }
        crate::settings::worktrees::disconnected(s, machine);
    }
    if online {
        match s.environments.dialog {
            Some(Dialog::Machines) => machines::load(s),
            Some(Dialog::Updates) => updates::load_machine(s, machine, false),
            _ => {}
        }
    }
}

pub(crate) fn refresh(s: &mut State) {
    if s.environments.dialog.is_none() {
        return;
    }
    s.environments.hosts = machines::hosts(s);
    if s.environments.dialog == Some(Dialog::Machines) {
        machines::load(s);
    }
}

pub(crate) fn detached(s: &mut State, machine: &str, tx: &mut Tx) {
    process::disconnected(s, machine);
    crate::settings::worktrees::disconnected(s, machine);
    manage::detached(s, machine);
    sync::detached(s, machine);
    pair::reset(s, machine);
    transfer::detached(s, machine, tx);
    updates::disconnected(s, machine);
    s.environments.statuses.remove(machine);
}

pub fn tick(s: &mut State, _now: f64, tx: &mut Tx) -> bool {
    pair::tick(s, tx) | sync::tick(s, tx)
}

pub fn open(s: &mut State, which: &str, tx: &mut Tx) {
    let dialog = match which {
        "hub.history" => Dialog::History,
        "machines" => Dialog::Machines,
        "pair" => Dialog::Pair,
        "sync" => Dialog::Sync,
        "terminals" => Dialog::Terminals,
        "updates" => Dialog::Updates,
        _ => return,
    };
    if !transfer::can_close(s) {
        return;
    }
    transfer::release(s);
    terminal::close_via(s, tx);
    s.environments.reset(Some(dialog));
    s.environments.hosts = machines::hosts(s);
    tx.focus_when_shown("environments-dialog", false);
    match dialog {
        Dialog::History => history::open(s, None, tx),
        Dialog::Machines => machines::load(s),
        Dialog::Pair | Dialog::Transfer | Dialog::Remove | Dialog::Process => {}
        Dialog::Sync => sync::open(s),
        Dialog::Terminals => terminals::refresh(s),
        Dialog::Updates => updates::load(s, false),
    }
}

fn close(s: &mut State, tx: &mut Tx) {
    if !transfer::can_close(s) || projects::busy(s) || process::busy(s) {
        return;
    }
    transfer::release(s);
    terminal::close_via(s, tx);
    s.environments.reset(None);
}

fn dismiss(s: &mut State, tx: &mut Tx) {
    if manage::dismiss(s, tx) {
        return;
    }
    let ui = &mut s.environments;
    if ui.confirm.take().is_some()
        || ui.channel_input.take().is_some()
        || ui.picker.take().is_some()
        || ui.editing.take().is_some()
        || ui.placement_editor.take().is_some()
    {
        tx.focus_when_shown("environments-dialog", false);
        return;
    }
    close(s, tx);
}

pub fn event(s: &mut State, machine: &str, name: &str, data: &Value, _tx: &mut Tx) {
    if machine.is_empty() {
        sync::event(s, name);
    }
    match name {
        "usage.changed" => {
            if let Some(host) = s.environments.hosts.iter_mut().find(|h| h.key == machine)
                && let Some(cpu) = data["machine"]["cpu"].as_f64()
            {
                host.cpu = Some(cpu);
            }
        }
        "hub.environments" => history::event(s, machine, name, data, _tx),
        "update.changed" => {
            if let Ok(status) = serde_json::from_value(data.clone()) {
                s.environments.statuses.insert(machine.to_string(), status);
            }
        }
        "app.changed" if machine.is_empty() => machines::apply(s, data),
        _ => {}
    }
}

pub(crate) fn session_changed(s: &mut State, machine: &str, id: &str) {
    process::changed(s, machine, id);
}

fn request(
    s: &mut State,
    machine: &str,
    method: &'static str,
    params: Value,
    done: impl FnOnce(&mut State, Result<Value, String>, &mut Tx) + 'static,
) {
    if s.sample {
        return;
    }
    let ui = &mut s.environments;
    let generation = ui.generation;
    ui.pending += 1;
    s.request(machine, method, params, move |s, result, tx| {
        if generation == s.environments.generation {
            s.environments.pending = s.environments.pending.saturating_sub(1);
            done(s, result, tx);
        }
    });
}

fn button(key: impl Into<String>, title: &str, t: &Appearance) -> El {
    row()
        .key(key.into())
        .label(title.to_owned())
        .role("button")
        .focusable(true)
        .center()
        .h(28.)
        .radius(7.)
        .hover(c(t.hover))
        .gap(6.)
}
fn pill(key: impl Into<String>, title: &str, t: &Appearance, primary: bool, small: bool) -> El {
    let (fill, color) = if primary {
        (t.working, t.side)
    } else {
        (t.button, t.text)
    };
    button(key, title, t)
        .px(if small { 10. } else { 12. })
        .h(if small { 24. } else { 30. })
        .radius(15.)
        .fill(c(fill))
        .border(1., c(if primary { fill } else { t.border }))
        .child(label(title, if small { 12. } else { 13. }, 500., color))
}
fn title(name: &str, t: &Appearance) -> El {
    label(name, 15., 650., t.text).shrink().truncate()
}
fn intro(text: &str, t: &Appearance) -> El {
    label(text, 13., 400., t.muted).mt(4.).wrap()
}
fn done(t: &Appearance) -> El {
    pill("environments-done", "Done", t, true, false).on_press(close)
}
fn field(t: &Appearance, id: &str, title: &str, text: &TextEdit, placeholder: &str) -> El {
    text_input(text, TextStyle::new(12., 400.).lh(18.))
        .key(id.to_owned())
        .label(title.to_owned())
        .placeholder(placeholder.to_owned(), c(t.dim))
        .px(8.)
        .py(5.)
        .h(28.)
        .single_line()
        .radius(8.)
        .color(c(t.text))
        .fill(c(t.background))
        .border(1., c(if text.focused { t.accent } else { t.border }))
        .caret(c(t.text), c(t.working).alpha(0.35))
}

pub fn render(s: &State, cx: &mut Cx<State>) -> Option<El> {
    let t = &s.theme;
    let ui = &s.environments;
    let dialog = ui.dialog?;
    let connected = ui.connected.is_some();
    let confirm = ui.confirm.as_ref();
    let (width, name, content) = if let Some(action) = confirm {
        (420., "Confirm update", updates::confirmation(s, action))
    } else {
        match dialog {
            Dialog::History => (1050., "Hub history", history::render(s, cx)),
            Dialog::Machines => (640., "Machines", machines::view(s)),
            Dialog::Pair => (515., "Pair phone", pair::view(s)),
            Dialog::Process => (480., "Manage session", process::view(s)),
            Dialog::Remove => (470., "Remove project", projects::view(s)),
            Dialog::Sync => (595., "Sync settings", sync::view(s)),
            Dialog::Transfer => (765., "Send to machine", transfer::view(s)),
            Dialog::Terminals => (
                if connected { 1200. } else { 620. },
                "Running terminals",
                terminals::view(s),
            ),
            Dialog::Updates => (560., "Updates", updates::view(s)),
        }
    };
    let top = if matches!(
        dialog,
        Dialog::Terminals | Dialog::History | Dialog::Transfer
    ) || confirm.is_some()
    {
        0.
    } else {
        cx.window_height() * 0.12
    };
    let mut panel = col()
        .key("environments-dialog")
        .role("dialog")
        .label(name)
        .w(width)
        .max_w((cx.window_width() - 32.).max(140.))
        .max_h((cx.window_height() - top - 32.).max(100.))
        .fill(c(t.panel))
        .radius(15.)
        .border(1., c(t.border))
        .px(20.)
        .py(18.)
        .gap(12.)
        .modal_tx(true, dismiss)
        .focusable(true);
    let content = content.key(if connected { "remote-terminal" } else { name });
    if connected || dialog == Dialog::History {
        panel = panel.h(cx.window_height() * 0.86).child(content);
    } else {
        panel = panel.child(content.min_h(0.).shrink().scroll(ScrollSpec {
            stick_bottom: false,
        }));
    }
    for message in ui.errors.values() {
        panel = panel.child(label(message, 12., 400., t.error).wrap());
    }
    let mut overlay = col()
        .key("environments-overlay")
        .pin(Some(0.), Some(0.), Some(0.), Some(0.))
        .fill(Color::BLACK.alpha(0.56))
        .items_center();
    overlay = if top > 0. {
        overlay.pt(top)
    } else {
        overlay.center()
    };
    Some(overlay.child(panel))
}
