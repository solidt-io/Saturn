//! A pin belongs to an authenticated daemon, not a row number in the current
//! connection list. Save the ID and fallback caption, never a task or memory.
use super::*;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Pin {
    route: String,
    id: String,
    name: String,
}

impl Pin {
    pub(crate) fn validate(pins: &[Self]) -> Result<()> {
        ensure!(pins.len() <= 128, "Too many pinned bots");
        let mut seen = HashSet::new();
        for p in pins {
            ensure!(
                p.route.len() == 64
                    && p.route.bytes().all(|c| c.is_ascii_hexdigit())
                    && !p.id.is_empty()
                    && p.id.len() <= 256
                    && !p.name.is_empty()
                    && p.name.len() <= 512
                    && !p.id.chars().chain(p.name.chars()).any(char::is_control)
                    && seen.insert((&p.route, &p.id)),
                "Invalid pinned bot"
            );
        }
        Ok(())
    }
    fn matches(&self, route: &str, id: &str) -> bool {
        self.route == route && self.id == id
    }
    fn current(&self, s: &State) -> Option<String> {
        s.machines
            .iter()
            .find(|m| route(s, &m.key).as_ref() == Some(&self.route))
            .map(|m| m.key.clone())
    }
    fn latest<'a>(&self, s: &'a State, host: &str) -> Option<&'a Session> {
        s.pages
            .bots
            .pins
            .threads
            .get(&(self.route.clone(), self.id.clone()))?
            .iter()
            .find_map(|id| session(s, host, id))
    }
    fn open(&self, s: &mut State, tx: &mut Tx, manage: bool) {
        let Some(host) = self.current(s) else { return };
        if !manage && let Some(id) = self.latest(s, &host).map(|r| r.id.clone()) {
            s.open(&id, tx);
            return;
        }
        if enter_native(s, "bots") {
            s.ui.drawer_open = false;
            switch(s, host, Some(self.id.clone()), tx);
        }
    }
}

#[derive(Default)]
pub(super) struct Cache {
    threads: HashMap<(String, String), Vec<String>>,
    next: HashMap<String, f64>,
    tickets: HashMap<String, u64>,
    menu: Option<Pin>,
}

impl Cache {
    pub(super) fn dismiss(&mut self) {
        self.menu = None;
    }
}

pub(super) fn pinned(s: &State, route: &str, id: &str) -> bool {
    s.sidebar.bot_pins().iter().any(|p| p.matches(route, id))
}

pub(super) fn unpin(s: &mut State, route: &str, id: &str) {
    if !pinned(s, route, id) {
        return;
    }
    s.sidebar
        .update_bot_pins()
        .retain(|p| !p.matches(route, id));
    s.pages
        .bots
        .pins
        .threads
        .remove(&(route.to_owned(), id.to_owned()));
    s.pages.bots.pins.menu = None;
}

fn caption(v: &Value) -> String {
    v["name"]
        .as_str()
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control())
        .take(120)
        .collect()
}

pub(super) fn pin(s: &mut State, route: &str, v: &Value) {
    let Some(id) = v["id"].as_str() else { return };
    let mut list = s.sidebar.bot_pins().to_vec();
    let pin = Pin {
        route: route.to_owned(),
        id: id.to_owned(),
        name: caption(v),
    };
    if let Some(previous) = list.iter_mut().find(|p| p.matches(route, id)) {
        *previous = pin;
    } else {
        list.push(pin);
    }
    if let Err(e) = Pin::validate(&list) {
        s.error = Some(e.to_string());
        return;
    }
    if list != s.sidebar.bot_pins() {
        *s.sidebar.update_bot_pins() = list;
    }
    remember(s, route, id, v);
}

fn remember(s: &mut State, route: &str, id: &str, v: &Value) {
    let ids = v["threads"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|id| id.as_str().map(str::to_owned))
        .collect();
    s.pages
        .bots
        .pins
        .threads
        .insert((route.to_owned(), id.to_owned()), ids);
}

pub(super) fn observe(s: &mut State, route: &str, items: &[Value]) {
    s.pages.bots.pins.tickets.remove(route);
    let list = s.sidebar.bot_pins().to_vec();
    for p in list.into_iter().filter(|p| p.route == route) {
        if let Some(v) = items.iter().find(|v| v["id"] == p.id) {
            pin(s, route, v);
        } else {
            // A successful full list is authoritative. A disconnect or a
            // rejected provider request must not silently unpin anything.
            unpin(s, route, &p.id);
        }
    }
}

pub(super) fn tick(s: &mut State, now: f64, tx: &mut Tx) {
    if s.sample || s.sidebar.bot_pins().is_empty() || !crate::settings::packages::native(s, "bots")
    {
        return;
    }
    let mut hosts = Vec::new();
    for m in &s.machines {
        if !m.online || (s.page == "bots" && m.key == s.pages.bots.host) {
            continue;
        }
        let Some(route) = route(s, &m.key) else {
            continue;
        };
        if s.sidebar.bot_pins().iter().any(|p| p.route == route)
            && s.pages.bots.pins.next.get(&route).is_none_or(|t| *t <= now)
        {
            hosts.push((m.key.clone(), route));
        }
    }
    for (host, route_id) in hosts {
        s.pages.bots.pins.next.insert(route_id.clone(), now + 30.);
        tx.wake_at(now + 30.);
        s.pages.next += 1;
        let ticket = s.pages.next;
        s.pages.bots.pins.tickets.insert(route_id.clone(), ticket);
        s.request(
            &host.clone(),
            "bots.list",
            json!({}),
            move |s, result, _| {
                if s.pages.bots.pins.tickets.get(&route_id) != Some(&ticket)
                    || route(s, &host).as_ref() != Some(&route_id)
                {
                    return;
                }
                if let Ok(Value::Array(rows)) = result {
                    observe(s, &route_id, &rows);
                }
            },
        );
    }
}

pub(crate) fn header(s: &State, header: El, small: bool) -> El {
    if s.sidebar.bot_pins().is_empty()
        || !crate::settings::packages::native(s, "bots")
        || !available(s, "bots")
    {
        return header;
    }
    let t = &s.theme;
    let mut rows = col()
        .key("rail-bots")
        .w_full()
        .gap(1.)
        .max_h(if small { 88. } else { 140. })
        .scroll(ScrollSpec::default());
    let mut shown = false;
    for (ix, pin) in s.sidebar.bot_pins().iter().enumerate() {
        let Some(host) = pin.current(s) else { continue };
        shown = true;
        let latest = pin.latest(s, &host);
        let selected =
            latest.is_some_and(|row| s.active.as_ref() == Some(&row.id)) && s.page.is_empty();
        let p = pin.clone();
        let context = pin.clone();
        let manage = pin.clone();
        let mut button = btn(t, format!("rail-bot-{ix}"), &pin.name)
            .h(if small { 26. } else { 32. })
            .on_press(move |s: &mut State, tx: &mut Tx| p.open(s, tx, false))
            .on_secondary_press(move |s: &mut State, _, _| {
                s.pages.bots.pins.menu = Some(context.clone())
            })
            .child(icon(
                "sparkle",
                15.,
                if selected { t.accent } else { t.muted },
            ))
            .child(flex(
                label(&pin.name, t.sidebar_font, 500., t.text).truncate(),
            ));
        if selected {
            button = button.fill(c(t.selected));
        }
        if let Some(row) = latest {
            let dot = if row.status == saturn_base::protocol::SessionStatus::Running {
                t.working
            } else {
                t.idle
            };
            button = button.child(el().w(6.).h(6.).radius(3.).fill(c(dot)));
        }
        rows = rows.child(line().w_full().gap(1.).child(flex(button)).child(
            tool(t, format!("rail-bot-menu-{ix}"), "more", "Manage bot").on_press(
                move |s: &mut State| {
                    let menu = &mut s.pages.bots.pins.menu;
                    *menu = if menu.as_ref() == Some(&manage) {
                        None
                    } else {
                        Some(manage.clone())
                    };
                },
            ),
        ));
        if s.pages.bots.pins.menu.as_ref() == Some(pin) {
            let view = pin.clone();
            let remove = pin.clone();
            rows = rows.child(
                line()
                    .w_full()
                    .gap(4.)
                    .child(
                        super::button(t, format!("rail-bot-view-{ix}"), "Open bot", false)
                            .on_press(move |s: &mut State, tx: &mut Tx| view.open(s, tx, true)),
                    )
                    .child(
                        super::button(t, format!("rail-bot-unpin-{ix}"), "Unpin", false)
                            .on_press(move |s: &mut State| unpin(s, &remove.route, &remove.id)),
                    ),
            );
        }
    }
    if shown { header.child(rows) } else { header }
}
