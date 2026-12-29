//! Native bot management. Keep generated sessions, custom task drafts and
//! provider choices bound to the daemon where the bot actually lives.
use super::*;
use saturn_base::protocol::SessionStatus;

mod pins;
mod profile;
pub(crate) use pins::{Pin, header};
use profile::{Edit, edit, form};

const SCHEDULE: [(u64, &str); 5] = [
    (0, "Manual"),
    (1, "Hourly"),
    (6, "Every 6 hours"),
    (24, "Daily"),
    (168, "Weekly"),
];
fn schedule(hours: u64) -> &'static str {
    SCHEDULE
        .iter()
        .find(|e| e.0 == hours)
        .map_or("Manual", |x| x.1)
}

#[derive(Default)]
pub(super) struct Bots {
    host: String,
    route: String,
    selected: Option<String>,
    expanded: Option<String>,
    list: Vec<Value>,
    tasks: HashMap<(String, String), TextEdit>,
    edit: Edit,
    models: models::Catalog,
    confirm: Option<String>,
    next: f64,
    pins: pins::Cache,
}

fn projects(s: &State) -> impl Iterator<Item = &saturn_base::protocol::Project> {
    s.projects.iter().filter(|p| {
        s.machine(&p.id) == s.pages.bots.host
            && p.id != "wiki"
            && !(s.sample && matches!(p.id.as_str(), "saturn-odin" | "saturn-freja"))
    })
}
fn catalog(s: &mut State) -> &mut models::Catalog {
    &mut s.pages.bots.models
}
fn route(s: &State, host: &str) -> Option<String> {
    let marker = format!("bot-profiles:{host}");
    if s.sample {
        return Some(saturn_rune::package::digest(&marker));
    }
    s.client.as_ref()?.draft_key(host, marker.as_bytes())
}
fn session<'a>(s: &'a State, host: &str, id: &str) -> Option<&'a Session> {
    s.sessions
        .iter()
        .find(|row| row.id == id && !row.archived && s.machine(id) == host)
}
fn busy(s: &State) -> bool {
    ["bots.save", "bots.delete", "bots.run"]
        .iter()
        .any(|method| s.pages.requests.contains_key(&(*method, false)))
}

pub(super) fn open(s: &mut State, tx: &mut Tx) {
    let host = s
        .active()
        .map(|session| s.machine(&session.id).to_owned())
        .unwrap_or_default();
    switch(s, host, None, tx);
}

fn switch(s: &mut State, host: String, selected: Option<String>, tx: &mut Tx) {
    let owner = route(s, &host).unwrap_or_default();
    let b = &mut s.pages.bots;
    if owner != b.route {
        b.list.clear();
        b.models = models::Catalog::default();
    }
    b.route = owner;
    b.host = host;
    b.selected = selected;
    b.expanded = None;
    b.edit = Edit::default();
    b.confirm = None;
    b.models.close();
    b.pins.dismiss();
    refresh(s, tx);
}

fn refresh(s: &mut State, tx: &mut Tx) {
    let host = &s.pages.bots.host.clone();
    if s.pages.bots.route.is_empty() {
        return;
    }
    models::Catalog::load(
        s,
        host,
        catalog,
        |a| a.chat.is_some() && a.installed != Some(false),
        |_| {},
    );
    load(s, tx);
}

fn load(s: &mut State, tx: &mut Tx) {
    let host = s.pages.bots.host.clone();
    let owner = s.pages.bots.route.clone();
    s.pages.bots.next = tx.clock() + 30.;
    tx.wake_at(s.pages.bots.next);
    call(
        s,
        &host.clone(),
        "bots.list",
        json!({}),
        tx,
        move |s, v, _| {
            if s.pages.bots.route != owner || route(s, &host).as_ref() != Some(&owner) {
                return Ok(());
            }
            let rows: Vec<Value> = serde_json::from_value(v)?;
            pins::observe(s, &owner, &rows);
            let b = &mut s.pages.bots;
            b.list = rows;
            for row in &b.list {
                if let Some(id) = row["id"].as_str() {
                    b.tasks.entry((owner.clone(), id.into())).or_default();
                }
            }
            Ok(())
        },
    );
}

pub(super) fn event(s: &mut State, machine: &str, name: &str) {
    if s.page == "bots"
        && matches!(name, "wiki.changed" | "wiki.pages")
        && machine == s.pages.bots.host
        && s.pages.bots.edit.shown
        && crate::settings::packages::native(s, "bots")
    {
        profile::wiki_pages(s);
    }
}

pub(super) fn tick(s: &mut State, now: f64, tx: &mut Tx) {
    pins::tick(s, now, tx);
    if s.page != "bots" || !crate::settings::packages::native(s, "bots") {
        return;
    }
    let b = &s.pages.bots;
    if b.route.is_empty() {
        return;
    }
    if route(s, &b.host).as_ref() != Some(&b.route) {
        // An environment can be replaced under the same visible name. An
        // unfinished profile or task must never be shown on a new account.
        switch(s, String::new(), None, tx);
    } else if now >= b.next {
        if b.edit.shown || b.confirm.is_some() || busy(s) {
            s.pages.bots.next = now + 30.;
            tx.wake_at(now + 30.);
        } else {
            load(s, tx);
        }
    }
}

fn close(s: &mut State) {
    if busy(s) {
        return;
    }
    s.pages.bots.edit = Edit::default();
    s.pages.bots.confirm = None;
    s.pages.bots.models.close();
}

fn remove(s: &mut State, tx: &mut Tx) {
    let b = &s.pages.bots;
    let Some(id) = b.confirm.clone() else { return };
    let owner = b.route.clone();
    let host = b.host.clone();
    if busy(s) || route(s, &host).as_ref() != Some(&owner) {
        return;
    }
    call(
        s,
        &host.clone(),
        "bots.delete",
        json!({"id":id}),
        tx,
        move |s, _, _| {
            if route(s, &host).as_ref() != Some(&owner) {
                return Ok(());
            }
            pins::unpin(s, &owner, &id);
            s.pages.bots.tasks.remove(&(owner.clone(), id.clone()));
            if s.pages.bots.route == owner {
                s.pages.requests.remove(&("bots.list", true));
                s.pages.bots.list.retain(|v| v["id"] != id);
                s.pages.bots.selected = None;
                close(s);
            }
            Ok(())
        },
    );
}

fn working(s: &State, bot: &Value) -> bool {
    bot["threads"][0]
        .as_str()
        .and_then(|id| session(s, &s.pages.bots.host, id))
        .is_some_and(|row| row.status == SessionStatus::Running)
}
fn task_key(s: &State, id: &str) -> (String, String) {
    (s.pages.bots.route.clone(), id.to_owned())
}
fn ready(s: &State, v: &Value) -> bool {
    if busy(s) || working(s, v) {
        return false;
    }
    let Some(id) = v["id"].as_str() else {
        return false;
    };
    v["task"].as_str().is_some_and(|t| !t.trim().is_empty())
        || s.pages
            .bots
            .tasks
            .get(&task_key(s, id))
            .is_some_and(|t| !t.text.trim().is_empty())
}
fn run(s: &mut State, id: &str, tx: &mut Tx) {
    let b = &s.pages.bots;
    if !b.list.iter().any(|v| v["id"] == id && ready(s, v)) {
        return;
    }
    let key = task_key(s, id);
    let task = b
        .tasks
        .get(&key)
        .map(|t| t.text.clone())
        .unwrap_or_default();
    let host = b.host.clone();
    if route(s, &host).as_ref() != Some(&key.0) {
        return;
    }
    call(
        s,
        &host.clone(),
        "bots.run",
        json!({"id":id,"task":task}),
        tx,
        move |s, v, tx| {
            if route(s, &host).as_ref() != Some(&key.0) {
                return Ok(());
            }
            if let Some(current) = s.pages.bots.tasks.get_mut(&key)
                && current.text == task
            {
                current.clear();
            }
            if s.pages.bots.route == key.0 && s.page == "bots" {
                if let Some(bot) = s
                    .pages
                    .bots
                    .list
                    .iter()
                    .find(|row| row["id"] == key.1)
                    .cloned()
                    && pins::pinned(s, &key.0, &key.1)
                {
                    let mut bot = bot;
                    bot["threads"] = json!([v["id"]]);
                    pins::pin(s, &key.0, &bot);
                }
                open_session(s, &host, v, tx)?;
            }
            Ok(())
        },
    );
}

fn history(s: &State, item: &Value, id: &str) -> El {
    let t = &s.theme;
    let b = &s.pages.bots;
    let mut group = col().w_full().gap(4.);
    let threads = item["threads"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str())
        .filter_map(|id| session(s, &b.host, id))
        .collect::<Vec<_>>();
    let Some(latest) = threads.first() else {
        return group;
    };
    let thread = latest.id.clone();
    let mut header = line().w_full().child(
        button(t, format!("bot-latest-{id}"), "Latest thread", false)
            .on_press(move |s: &mut State, tx: &mut Tx| s.open(&thread, tx)),
    );
    let expanded = b.expanded.as_deref() == Some(id);
    if threads.len() > 1 {
        let selected = id.to_owned();
        header = header.child(
            button(
                t,
                format!("bot-history-{id}"),
                &format!("History · {}", threads.len()),
                expanded,
            )
            .on_press(move |s: &mut State| {
                s.pages.bots.expanded = (!expanded).then(|| selected.clone())
            }),
        );
    }
    group = group.child(header);
    if expanded {
        for (ix, row) in threads.into_iter().enumerate() {
            let thread = row.id.clone();
            group = group.child(
                button(t, format!("bot-thread-{id}-{ix}"), &row.title, false)
                    .w_full()
                    .on_press(move |s: &mut State, tx: &mut Tx| s.open(&thread, tx)),
            );
        }
    }
    group
}

fn card(s: &State, v: &Value) -> Option<El> {
    let t = &s.theme;
    let b = &s.pages.bots;
    let id = v["id"].as_str()?.to_owned();
    let key = task_key(s, &id);
    let edit_id = id.clone();
    let delete_id = id.clone();
    let pin_id = id.clone();
    let pinned = pins::pinned(s, &b.route, &id);
    let title = line()
        .w_full()
        .child(icon("sparkle", 17., t.accent))
        .child(flex(
            label(v["name"].as_str()?, 15., 600., t.text).truncate(),
        ))
        .child(
            tool(
                t,
                format!("bot-pin-{id}"),
                "pin",
                if pinned {
                    "Unpin from sidebar"
                } else {
                    "Pin to sidebar"
                },
            )
            .on_press(move |s: &mut State| {
                let owner = s.pages.bots.route.clone();
                if pinned {
                    pins::unpin(s, &owner, &pin_id);
                } else if let Some(v) = s
                    .pages
                    .bots
                    .list
                    .iter()
                    .find(|v| v["id"] == pin_id)
                    .cloned()
                {
                    pins::pin(s, &owner, &v);
                }
            }),
        )
        .child(
            tool(t, format!("bot-edit-{id}"), "pencil", "Edit bot")
                .on_press(move |s: &mut State, tx: &mut Tx| edit(s, Some(&edit_id), tx)),
        )
        .child(
            tool(t, format!("bot-delete-{id}"), "trash", "Delete bot")
                .on_press(move |s: &mut State| s.pages.bots.confirm = Some(delete_id.clone())),
        );
    let project = if v["orchestrator"] == true {
        "Orchestrator · All sessions"
    } else {
        projects(s)
            .find(|p| v["projectId"] == p.id)
            .map_or("Missing project", |p| p.name.as_str())
    };
    let mut body = panel(t)
        .w_full()
        .key(format!("bot-{id}"))
        .child(title)
        .child(
            line()
                .w_full()
                .child(chip(t, project, t.accent))
                .child(flex(hint(
                    t,
                    &format!(
                        "{}  ·  {}",
                        v["agent"].as_str()?,
                        v["model"]
                            .as_str()
                            .filter(|m| !m.is_empty())
                            .unwrap_or("Default model")
                    ),
                ))),
        )
        .child(note(t, v["instructions"].as_str().unwrap_or_default()));
    if let Some(page) = v["wikiPage"].as_str() {
        body = body.child(hint(t, &format!("LLM Wiki  ·  {page}")));
    }
    let mut timing = schedule(v["intervalHours"].as_u64().unwrap_or_default()).to_owned();
    for (field, caption) in [("nextRun", "Next"), ("lastRun", "Last")] {
        if v[field].is_number() {
            timing.push_str(&format!("  ·  {caption} {}", wiki::timestamp(&v[field])));
        }
    }
    body = body.child(note(t, &timing).key(format!("bot-timing-{id}")));
    if let Some(error) = v["lastError"].as_str() {
        body = body.child(label(error, 12., 400., t.error).wrap());
    }
    let task = area(
        t,
        &format!("bot-prompt-{id}"),
        v["task"]
            .as_str()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or("Give this bot a task…"),
        b.tasks.get(&key)?,
        move |s| s.pages.bots.tasks.entry(key.clone()).or_default(),
    )
    .w_full()
    .h(76.);
    let mut start = primary(
        t,
        format!("bot-run-{id}"),
        "play",
        if working(s, v) {
            "Working…"
        } else {
            "Run bot"
        },
    );
    let links = history(s, v, &id);
    start = if ready(s, v) {
        start.on_press(move |s: &mut State, tx: &mut Tx| run(s, &id, tx))
    } else {
        start.inert().opacity(0.5)
    };
    Some(
        body.child(task)
            .child(links)
            .child(line().w_full().child(spring()).child(start)),
    )
}

pub(super) fn render(s: &State, narrow: bool) -> El {
    let b = &s.pages.bots;
    let t = &s.theme;
    let mut top = title(s);
    if b.selected.is_some() {
        top = top.child(
            button(t, "bot-all", "All bots", false)
                .on_press(|s: &mut State| s.pages.bots.selected = None),
        );
    }
    if s.machines.len() > 1 {
        let host = s
            .machines
            .iter()
            .find(|m| m.key == b.host)
            .map_or("Machines", |m| m.name.as_str());
        top = top.child(button(t, "bot-machine", host, false).on_press(
            |s: &mut State, tx: &mut Tx| {
                if busy(s) {
                    return;
                }
                let host = cycle(
                    s.machines.iter().map(|m| m.key.as_str()),
                    &s.pages.bots.host,
                );
                switch(s, host, None, tx);
            },
        ));
    }
    let mut create = primary(t, "bot-create", "plus", "New bot");
    create = if b.models.agents.is_empty() || busy(s) {
        create.inert().opacity(0.5)
    } else {
        create.on_press(|s: &mut State, tx: &mut Tx| {
            s.pages.bots.selected = None;
            edit(s, None, tx);
        })
    };
    top = top
        .child(tool(t, "bots-refresh", "refresh", "Refresh bots").on_press(refresh))
        .child(create);
    let items = b
        .list
        .iter()
        .filter(|row| b.selected.as_ref().is_none_or(|id| row["id"] == *id))
        .collect::<Vec<_>>();
    let mut list = scroll("bot-list").padding(20.).gap(12.);
    if b.models.loaded && b.models.agents.is_empty() {
        list = list.child(note(
            t,
            "Install and sign in to a chat agent on this machine to create a bot.",
        ));
    }
    if items.is_empty() {
        list = list.child(note(
            t,
            if b.selected.is_some() {
                "The selected bot is no longer available."
            } else {
                "No bots yet. Create a bot to reuse instructions and memory across runs."
            },
        ));
    }
    let columns = if narrow { 1 } else { 2 };
    for rows in items.chunks(columns) {
        let mut line = row().w_full().gap(12.);
        for item in rows {
            if let Some(card) = card(s, item) {
                line = line.child(card.w(0.).grow(1.).min_w(0.));
            }
        }
        if columns > rows.len() {
            line = line.child(spring());
        }
        list = list.child(line);
    }
    let mut page = pane().child(top).child(rule(t)).child(list);
    if b.edit.shown {
        page = page.child(form(s));
    }
    if let Some(id) = &b.confirm {
        let name = b
            .list
            .iter()
            .find(|v| v["id"] == *id)
            .and_then(|v| v["name"].as_str())
            .unwrap_or("bot");
        page = page.child(dialog(
            t,
            "bot-confirm",
            &format!("Delete {name}?"),
            note(
                t,
                "This removes the bot, memory and schedule. Existing threads remain.",
            ),
            line()
                .w_full()
                .child(spring())
                .child(button(t, "bot-cancel", "Cancel", false).on_press(close))
                .child(primary(t, "bot-confirm-delete", "trash", "Delete bot").on_press(remove)),
            close,
        ));
    }
    page
}
