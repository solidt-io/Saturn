//! Hub history belongs to the primary daemon. Opening a copy never contacts
//! the original session, reconnects to an agent, or executes rich content.
use super::*;
use serde::Deserialize;

#[derive(Default)]
pub(super) struct History {
    enabled: Option<bool>,
    saved: Option<bool>,
    machines: Option<Vec<Source>>,
    name: Option<String>,
    list: Option<Vec<Entry>>,
    selected: Option<String>,
    copy: Option<Value>,
    filter: TextEdit,
    confirm: Option<Action>,
    writing: bool,
    generation: u64,
    sources_changed: bool,
}

#[derive(Deserialize)]
struct Source {
    name: String,
    online: bool,
}

#[derive(Deserialize)]
struct Entry {
    id: String,
    title: String,
    at: i64,
    #[serde(default)]
    excluded: bool,
}
impl Entry {
    fn title(&self) -> &str {
        if self.title.trim().is_empty() {
            &self.id
        } else {
            &self.title
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Action {
    Enable(bool),
    Saved(bool),
    Exclude {
        name: String,
        session: String,
        excluded: bool,
    },
}
impl Action {
    fn request(&self) -> (&'static str, Value) {
        match self {
            Self::Enable(on) => ("hub.historySetting", json!({"enabled":on})),
            Self::Saved(on) => ("hub.historySaved", json!({"enabled":on})),
            Self::Exclude {
                name,
                session,
                excluded,
            } => (
                "hub.history.exclude",
                json!({"name":name,"session":session,"excluded":excluded}),
            ),
        }
    }

    fn detail(&self) -> (&'static str, String, &'static str) {
        match self {
            Self::Enable(true)=>("Turn on private history?",
                "This Hub will copy the text of loaded remote conversations on connection and after each turn. The text may contain secrets.".into(),"Enable"),
            Self::Enable(false)=>("Delete all saved copies?",
                "Turning off private history permanently deletes every saved copy from this Hub. Original sessions stay on their machines.".into(),"Delete all copies"),
            Self::Saved(true)=>("Include earlier chats?",
                "When a machine connects, the Hub will also read saved Claude Code, Codex and pi chats from unarchived sessions. The text may contain secrets.".into(),"Include earlier chats"),
            Self::Saved(false)=>("Stop importing earlier chats?",
                "Existing copies stay on this Hub. Turning off private history deletes them.".into(),"Stop importing"),
            Self::Exclude{name,excluded:true,..}=>("Delete this Hub copy?",
                format!("The original stays on {name}. The Hub keeps its session ID to skip future copies on this connection."),"Delete and exclude"),
            Self::Exclude{name,excluded:false,..}=>("Resume saving this chat?",
                format!("The Hub can copy this conversation again when {name} is online."),"Resume saving"),
        }
    }
}

impl History {
    fn invalidate(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.copy = None;
        self.confirm = None;
    }
    fn unselect(&mut self) {
        self.invalidate();
        self.selected = None;
    }
    fn choose(&mut self, name: Option<String>) {
        self.unselect();
        self.list = None;
        self.filter = TextEdit::default();
        self.name = name;
    }

    fn reconcile(&mut self) -> Option<String> {
        let machines = self.machines.as_deref()?;
        let name = machines
            .iter()
            .find(|m| Some(&m.name) == self.name.as_ref())
            .or_else(|| machines.first())
            .map(|m| m.name.clone());
        if self.name != name {
            self.choose(name);
        }
        if self.enabled == Some(true) && self.list.is_none() && !self.writing {
            self.name.clone()
        } else {
            None
        }
    }
    fn entry(&self, id: &str) -> Option<&Entry> {
        self.list.as_deref()?.iter().find(|e| e.id == id)
    }
    fn valid(&self, action: &Action) -> bool {
        if self.writing {
            return false;
        }
        match action {
            Action::Enable(on) => self.enabled == Some(!on),
            Action::Saved(on) => self.enabled == Some(true) && self.saved == Some(!on),
            Action::Exclude {
                name,
                session,
                excluded,
            } => {
                self.enabled == Some(true)
                    && self.name.as_ref() == Some(name)
                    && self.selected.as_ref() == Some(session)
                    && self.entry(session).is_some_and(|e| e.excluded != *excluded)
            }
        }
    }
}

pub(super) fn open(s: &mut State, name: Option<String>, tx: &mut Tx) {
    s.environments.history = History {
        name,
        ..Default::default()
    };
    if s.sample {
        return;
    }
    for method in ["hub.historySetting", "hub.historySaved", "hub.environments"] {
        request(s, "", method, json!({}), move |s, result, tx| {
            let h = &mut s.environments.history;
            match result {
                Ok(data) => match method {
                    "hub.historySetting" => h.enabled = data.as_bool(),
                    "hub.historySaved" => h.saved = data.as_bool(),
                    _ if !h.sources_changed => sources(s, &data, tx),
                    _ => {}
                },
                Err(e) => {
                    s.environments.errors.insert(method.into(), e);
                }
            }
            if method == "hub.historySetting"
                && let Some(name) = s.environments.history.reconcile()
            {
                list(s, name, tx);
            }
        });
    }
    tx.request_poll();
}

fn sources(s: &mut State, data: &Value, tx: &mut Tx) {
    match serde_json::from_value(data.clone()) {
        Ok(machines) => {
            s.environments.errors.remove("hub.environments");
            let h = &mut s.environments.history;
            h.sources_changed = true;
            h.machines = Some(machines);
            if let Some(name) = h.reconcile() {
                list(s, name, tx);
            }
        }
        Err(e) => {
            s.environments
                .errors
                .insert("hub.environments".into(), e.to_string());
        }
    }
}

pub(super) fn event(s: &mut State, machine: &str, name: &str, data: &Value, tx: &mut Tx) {
    if machine.is_empty()
        && name == "hub.environments"
        && s.environments.dialog == Some(Dialog::History)
    {
        sources(s, data, tx);
    }
}

fn list(s: &mut State, name: String, tx: &mut Tx) {
    let h = &mut s.environments.history;
    if h.enabled != Some(true) || h.writing {
        return;
    }
    h.choose(Some(name.clone()));
    let generation = h.generation;
    s.environments.errors.remove("history-list");
    s.environments.errors.remove("history-copy");
    request(
        s,
        "",
        "hub.history.list",
        json!({"name":name,"includeExcluded":true}),
        move |s, r, _| {
            let h = &mut s.environments.history;
            if h.generation != generation {
                return;
            }
            match r.and_then(|data| serde_json::from_value(data).map_err(|e| e.to_string())) {
                Ok(items) => h.list = Some(items),
                Err(error) => {
                    h.list = Some(vec![]);
                    s.environments.errors.insert("history-list".into(), error);
                }
            }
        },
    );
    tx.request_poll();
}

fn read(s: &mut State, session: String, tx: &mut Tx) {
    let h = &mut s.environments.history;
    if h.writing || h.enabled != Some(true) {
        return;
    }
    let Some(excluded) = h.entry(&session).map(|e| e.excluded) else {
        return;
    };
    let Some(name) = h.name.clone() else { return };
    s.environments.errors.remove("history-copy");
    h.invalidate();
    h.selected = Some(session.clone());
    let generation = h.generation;
    if excluded {
        h.confirm = Some(Action::Exclude {
            name,
            session,
            excluded: false,
        });
        return;
    }
    request(
        s,
        "",
        "hub.history.read",
        json!({"name":name,"session":session}),
        move |s, r, _| {
            let h = &mut s.environments.history;
            if h.generation != generation || h.selected.as_ref() != Some(&session) {
                return;
            }
            match r {
                Ok(data) => h.copy = Some(data),
                Err(error) => {
                    s.environments.errors.insert("history-copy".into(), error);
                }
            }
        },
    );
    tx.request_poll();
}

fn apply(s: &mut State, tx: &mut Tx) {
    let h = &mut s.environments.history;
    let Some(action) = h.confirm.take().filter(|a| h.valid(a)) else {
        return;
    };
    h.writing = true;
    s.environments.errors.remove("history-apply");
    let (method, args) = action.request();
    request(s, "", method, args, move |s, result, tx| {
        let h = &mut s.environments.history;
        h.writing = false;
        match result {
            Ok(value) => {
                match action {
                    Action::Enable(on) => {
                        h.enabled = value.as_bool();
                        if !on {
                            h.saved = Some(false);
                            h.choose(h.name.clone());
                        }
                    }
                    Action::Saved(_) => h.saved = value.as_bool(),
                    Action::Exclude { .. } => h.choose(h.name.clone()),
                }
                if let Some(name) = h.reconcile() {
                    list(s, name, tx);
                }
            }
            Err(error) => {
                s.environments.errors.insert("history-apply".into(), error);
            }
        }
    });
    tx.request_poll();
}

fn date(at: i64) -> String {
    chrono::DateTime::from_timestamp_millis(at)
        .map(|date| {
            date.with_timezone(&chrono::Local)
                .format("%b %-d, %Y · %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}

fn question(t: &Appearance, a: &Action) -> El {
    let (head, description, ok) = a.detail();
    let destructive = matches!(
        a,
        Action::Enable(false) | Action::Exclude { excluded: true, .. }
    );
    let confirm = pill("history-confirm", ok, t, true, false).on_press(apply);
    col().grow(1.).center().child(
        col()
            .max_w(440.)
            .gap(14.)
            .px(18.)
            .py(18.)
            .fill(c(t.background))
            .radius(12.)
            .border(1., c(t.border))
            .child(title(head, t))
            .child(intro(&description, t))
            .child(
                row()
                    .items_center()
                    .gap(8.)
                    .child(spring())
                    .child(pill("history-cancel", "Cancel", t, false, false).on_press(
                        |s: &mut State, _: &mut Tx| {
                            let h = &mut s.environments.history;
                            if matches!(
                                h.confirm,
                                Some(Action::Exclude {
                                    excluded: false,
                                    ..
                                })
                            ) {
                                h.unselect();
                            } else {
                                h.confirm = None;
                            }
                        },
                    ))
                    .child(if destructive {
                        confirm.fill(c(t.error))
                    } else {
                        confirm
                    }),
            ),
    )
}

fn controls(h: &History, t: &Appearance) -> El {
    let mut bar = row()
        .items_center()
        .gap(10.)
        .child(icon("history", 17., t.muted))
        .child(title("Hub history", t))
        .child(spring());
    if !h.writing && h.confirm.is_none() {
        if let (Some(true), Some(saved)) = (h.enabled, h.saved) {
            bar = bar.child(
                pill(
                    "history-saved",
                    if saved {
                        "Earlier chats included"
                    } else {
                        "Include earlier chats"
                    },
                    t,
                    saved,
                    true,
                )
                .on_press(move |s: &mut State, _: &mut Tx| {
                    s.environments.history.confirm = Some(Action::Saved(!saved))
                }),
            );
        }
        if let Some(enabled) = h.enabled {
            bar = bar.child(
                pill(
                    "history-toggle",
                    if enabled {
                        "Turn off history"
                    } else {
                        "Enable history"
                    },
                    t,
                    !enabled,
                    true,
                )
                .on_press(move |s: &mut State, _: &mut Tx| {
                    s.environments.history.confirm = Some(Action::Enable(!enabled))
                }),
            );
        }
    }
    bar.child(done(t))
}

fn sidebar(h: &History, t: &Appearance) -> El {
    let mut pane = col().gap(8.).min_h(0.);
    let mut names = col()
        .gap(3.)
        .key("history-sources")
        .max_h(128.)
        .scroll(ScrollSpec {
            stick_bottom: false,
        });
    for (i, source) in h.machines.as_deref().unwrap_or_default().iter().enumerate() {
        let name = source.name.clone();
        let current = Some(&name) == h.name.as_ref();
        names = names.child(
            button(format!("history-source-{i}"), &name, t)
                .px(8.)
                .fill(if current {
                    c(t.accent).alpha(0.17)
                } else {
                    c(t.panel)
                })
                .child(icon(
                    "laptop",
                    14.,
                    if source.online { t.working } else { t.dim },
                ))
                .child(label(&name, 13., 550., t.text).grow(1.).truncate())
                .child(label(
                    if source.online { "Online" } else { "Offline" },
                    11.,
                    450.,
                    t.muted,
                ))
                .on_press(move |s: &mut State, tx: &mut Tx| list(s, name.clone(), tx)),
        );
    }
    pane = pane.child(names);
    let Some(name) = h.name.clone() else {
        return pane.child(intro(
            if h.machines.is_some() {
                "No machines configured."
            } else {
                "Looking for machines…"
            },
            t,
        ));
    };
    pane = pane.child(
        row()
            .gap(6.)
            .items_center()
            .child(
                field(
                    t,
                    "history-filter",
                    "Find a saved chat",
                    &h.filter,
                    "Search saved chats",
                )
                .w(0.)
                .grow(1.)
                .on_edit(|s: &mut State| &mut s.environments.history.filter),
            )
            .child(
                pill("history-refresh", "Refresh", t, false, true)
                    .on_press(move |s: &mut State, tx: &mut Tx| list(s, name.clone(), tx)),
            ),
    );
    let mut entries = col()
        .gap(4.)
        .key("history-entries")
        .h(0.)
        .grow(1.)
        .scroll(ScrollSpec {
            stick_bottom: false,
        });
    let query = h.filter.text.trim().to_lowercase();
    let mut count = 0;
    for (i, item) in h.list.as_deref().unwrap_or_default().iter().enumerate() {
        if !query.is_empty() && !item.title().to_lowercase().contains(&query) {
            continue;
        }
        count += 1;
        let id = item.id.clone();
        let selected = h.selected.as_ref() == Some(&id);
        let caption = if item.excluded {
            "Excluded · Resume saving".into()
        } else {
            date(item.at)
        };
        entries = entries.child(
            col()
                .key(format!("history-item-{i}"))
                .role("button")
                .label(item.title().to_owned())
                .focusable(true)
                .gap(4.)
                .px(10.)
                .py(10.)
                .radius(8.)
                .fill(if selected {
                    c(t.accent).alpha(0.17)
                } else {
                    c(t.background)
                })
                .hover(c(t.hover))
                .child(label(item.title(), 13., 500., t.text).truncate())
                .child(
                    label(
                        caption,
                        11.,
                        450.,
                        if item.excluded { t.accent } else { t.muted },
                    )
                    .truncate(),
                )
                .on_press(move |s: &mut State, tx: &mut Tx| read(s, id.clone(), tx)),
        );
    }
    if count == 0 {
        entries = entries.child(intro(
            if h.list.is_some() {
                "No saved chats found."
            } else {
                "Loading…"
            },
            t,
        ));
    }
    pane.child(entries)
}

fn transcript(s: &State, narrow: bool) -> El {
    let h = &s.environments.history;
    let t = &s.theme;
    let mut body = col()
        .min_w(0.)
        .min_h(0.)
        .grow(1.)
        .gap(12.)
        .radius(10.)
        .px(16.)
        .py(16.)
        .fill(c(t.background));
    let Some(id) = h.selected.as_deref() else {
        return body
            .center()
            .child(icon("chat", 24., t.muted))
            .child(intro("Select a saved conversation to read it here.", t));
    };
    let mut bar = row().items_center().gap(8.);
    if narrow {
        bar = bar.child(
            pill("history-back", "Back", t, false, true)
                .on_press(|s: &mut State, _: &mut Tx| s.environments.history.unselect()),
        );
    }
    bar = bar.child(
        label(h.entry(id).map_or(id, Entry::title), 14., 600., t.text)
            .grow(1.)
            .truncate(),
    );
    if let Some(name) = h.name.as_ref() {
        let action = Action::Exclude {
            name: name.clone(),
            session: id.into(),
            excluded: true,
        };
        bar = bar.child(
            pill("history-delete", "Delete Hub copy", t, false, true).on_press(
                move |s: &mut State, _: &mut Tx| {
                    s.environments.history.confirm = Some(action.clone())
                },
            ),
        );
    }
    body = body.child(bar);
    let Some(copy) = &h.copy else {
        return body.child(intro(
            if s.environments.errors.contains_key("history-copy") {
                "This copy is no longer available."
            } else {
                "Loading conversation…"
            },
            t,
        ));
    };
    body = body.child(
        row()
            .items_center()
            .gap(10.)
            .child(
                label(
                    format!(
                        "{} · Read only · {}",
                        h.name.as_deref().unwrap_or(""),
                        date(copy["at"].as_i64().unwrap_or(0))
                    ),
                    12.,
                    450.,
                    t.muted,
                )
                .truncate()
                .grow(1.),
            )
            .child(
                pill("history-send", "Send to machine…", t, false, true).on_press(
                    |s: &mut State, tx: &mut Tx| {
                        let h = &mut s.environments.history;
                        if let (Some(name), Some(session), Some(copy)) =
                            (h.name.clone(), h.selected.clone(), h.copy.take())
                        {
                            super::close(s, tx);
                            super::send_saved(s, &name, &session, &copy, tx);
                        }
                    },
                ),
            ),
    );
    let mut items = col()
        .key(format!("history-text-{}", h.generation))
        .gap(15.)
        .grow(1.)
        .h(0.)
        .scroll(ScrollSpec {
            stick_bottom: false,
        });
    for item in copy["items"].as_array().into_iter().flatten() {
        let (who, color) = match item["kind"].as_str() {
            Some("user") => ("You", t.accent),
            Some("assistant") => ("Agent", t.working),
            _ => continue,
        };
        let Some(text) = item["text"].as_str() else {
            continue;
        };
        items = items.child(
            col()
                .gap(5.)
                .child(label(who, 12., 600., color))
                .child(label(text, 13., 400., t.text).wrap().selectable(true)),
        );
    }
    body.child(items)
}

pub(super) fn render(s: &State, cx: &Cx<State>) -> El {
    let h = &s.environments.history;
    let t = &s.theme;
    let shell = col().w_full().h(0.).grow(1.).gap(12.).child(controls(h, t));
    if let Some(action) = h.confirm.as_ref() {
        return shell.child(question(t, action));
    }
    if h.enabled != Some(true) || h.writing || s.sample {
        let text = if s.sample {
            "Connect to the live daemon to manage private history."
        } else if h.writing {
            "Updating private history…"
        } else if h.enabled.is_some() {
            "Private chat history is off. Enable it to save remote chat text here and read it while a machine is offline."
        } else {
            "Loading history settings…"
        };
        return shell.child(
            col()
                .grow(1.)
                .center()
                .gap(10.)
                .child(icon("laptop", 28., t.muted))
                .child(intro(text, t).max_w(480.))
                .child(
                    pill("history-retry", "Refresh", t, false, true)
                        .on_press(|s: &mut State, tx: &mut Tx| super::open(s, "hub.history", tx)),
                ),
        );
    }
    let narrow = cx.window_width() < 796.;
    let mut panes = row().h(0.).grow(1.).gap(14.);
    if !narrow || h.selected.is_none() {
        panes = panes.child(if narrow {
            sidebar(h, t).grow(1.)
        } else {
            sidebar(h, t).w(285.)
        });
    }
    if !narrow || h.selected.is_some() {
        panes = panes.child(transcript(s, narrow));
    }
    shell.child(panes)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dropping_a_machine_clears_its_text_and_invalidates_inflight_reads() {
        let mut h = History {
            enabled: Some(true),
            machines: Some(vec![Source {
                name: "Beta".into(),
                online: false,
            }]),
            name: Some("Alpha".into()),
            selected: Some("same".into()),
            copy: Some(json!({"items":[] })),
            ..Default::default()
        };
        assert_eq!(h.reconcile().as_deref(), Some("Beta"));
        assert_eq!(h.generation, 1);
        assert!(h.selected.is_none() && h.copy.is_none());
    }
    #[test]
    fn pending_exclusions_are_bound_to_the_source_and_session() {
        let mut h = History {
            enabled: Some(true),
            name: Some("Alpha".into()),
            selected: Some("42".into()),
            list: Some(vec![Entry {
                id: "42".into(),
                title: "One".into(),
                at: 0,
                excluded: false,
            }]),
            ..Default::default()
        };
        let action = Action::Exclude {
            name: "Alpha".into(),
            session: "42".into(),
            excluded: true,
        };
        assert!(h.valid(&action));
        h.writing = true;
        assert!(!h.valid(&action));
        h.writing = false;
        h.name = Some("Beta".into());
        assert!(!h.valid(&action));
    }
}
