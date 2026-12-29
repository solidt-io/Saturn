//! Delegations are live sessions owned by the active parent. Tool text
//! selects a card only after both owner and parent are verified.
use super::*;
use crate::{
    chat,
    style::{c, icon, label, spring},
};
use rune_ui::{El, ScrollSpec, col, row};
use saturn_base::protocol::{Task, TaskStatus};

mod summary;
pub(crate) use summary::{show_card, summary};

#[derive(Default)]
pub(super) struct Tasks {
    expanded: bool,
    parent: Option<String>,
    epoch: u64,
    next: f64,
    pending: bool,
    stopping: HashSet<String>,
    items: HashMap<String, Task>,
    watched: Option<String>,
}

fn child<'a>(s: &'a State, id: &str) -> Option<&'a Session> {
    let parent = s.active.as_ref()?;
    let owner = s.machine(parent);
    s.sessions.iter().find(|row| {
        row.id == id
            && !row.archived
            && row.parent_id.as_ref() == Some(parent)
            && s.machine(&row.id) == owner
    })
}

pub(crate) fn watching(s: &State) -> Option<String> {
    let id = s.inspector.tasks.watched.as_deref()?;
    child(s, id).map(|row| row.id.clone())
}

fn active(task: &Task) -> bool {
    matches!(task.status, TaskStatus::Running | TaskStatus::Waiting)
}

pub(super) fn tick(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    if s.sample {
        return false;
    }
    let ui = &mut s.inspector.tasks;
    if ui.parent != s.active {
        *ui = Tasks {
            parent: s.active.clone(),
            epoch: ui.epoch.wrapping_add(1),
            ..Default::default()
        };
    }
    let Some(parent) = ui.parent.clone() else {
        return false;
    };
    if ui.pending || !ui.stopping.is_empty() || now < ui.next {
        return false;
    }
    ui.next = now + 3.;
    let has_children = s
        .sessions
        .iter()
        .any(|session| session.parent_id.as_ref() == Some(&parent));
    if !has_children {
        let stale = !ui.items.is_empty();
        ui.items.clear();
        ui.watched = None;
        return stale;
    }
    let epoch = ui.epoch;
    ui.pending = true;
    let host = s.machine(&parent).to_owned();
    s.request(
        &host,
        "tasks.list",
        json!({"parent":parent}),
        move |s, result, tx| {
            if s.active.as_ref() != Some(&parent) || s.inspector.tasks.epoch != epoch {
                return;
            }
            s.inspector.tasks.pending = false;
            if let Ok(items) = result.and_then(|data| {
                serde_json::from_value::<Vec<Task>>(data).map_err(|e| e.to_string())
            }) {
                let items = items
                    .into_iter()
                    .filter(|item| child(s, &item.id).is_some())
                    .map(|task| (task.id.clone(), task))
                    .collect::<HashMap<_, _>>();
                let ui = &mut s.inspector.tasks;
                ui.next = tx.clock() + if items.values().any(active) { 3. } else { 20. };
                ui.items = items;
            }
            tx.wake_at(s.inspector.tasks.next);
        },
    );
    tx.request_poll();
    false
}

pub(crate) fn changed(s: &mut State) {
    s.inspector.tasks.next = 0.;
}

fn stop(s: &mut State, id: &str, tx: &mut Tx) {
    if s.sample || child(s, id).is_none() || !s.inspector.tasks.items.get(id).is_some_and(active) {
        return;
    }
    let ui = &mut s.inspector.tasks;
    if !ui.stopping.insert(id.to_owned()) {
        return;
    }
    // An old tasks.list response cannot overwrite this stop request.
    ui.epoch = ui.epoch.wrapping_add(1);
    ui.pending = false;
    let parent = ui.parent.clone();
    let host = s.machine(id).to_owned();
    let id = id.to_owned();
    s.request(
        &host,
        "tasks.stop",
        json!({"id":id}),
        move |s, result, tx| {
            if s.active != parent || s.inspector.tasks.parent != parent {
                return;
            }
            let ui = &mut s.inspector.tasks;
            ui.stopping.remove(&id);
            ui.next = 0.;
            match result.and_then(|v| serde_json::from_value::<Task>(v).map_err(|e| e.to_string()))
            {
                Ok(task) if task.id == id => {
                    ui.items.insert(id, task);
                }
                Ok(_) => s.error = Some("The daemon returned an unrelated task.".into()),
                Err(error) => s.error = Some(error),
            }
            tx.request_poll();
        },
    );
    tx.request_poll();
}

pub(crate) fn delegations<'a>(
    s: &'a State,
    entries: &[saturn_client::timeline::Entry<'a>],
) -> HashMap<&'a str, &'a Session> {
    let Some(parent) = s.active.as_ref() else {
        return HashMap::new();
    };
    let owner = s.machine(parent);
    let mut children = s
        .sessions
        .iter()
        .filter(|row| row.parent_id.as_ref() == Some(parent) && s.machine(&row.id) == owner)
        .collect::<Vec<_>>();
    if children.is_empty() {
        return HashMap::new();
    }
    children.sort_by_key(|row| row.created_at);
    let mut targets = HashMap::new();
    let mut ids = Vec::new();
    for row in children {
        let raw = if owner.is_empty() {
            row.id.as_str()
        } else {
            let Some((scope, _)) = parent.split_once(':') else {
                continue;
            };
            let Some((child_scope, id)) = row.id.split_once(':') else {
                continue;
            };
            if scope != child_scope {
                continue;
            }
            id
        };
        if !row.archived {
            targets.insert(raw, row);
        }
        // Settled children keep their place. Settling one must not link its
        // old tool to whichever active session was created next.
        ids.push(raw);
    }
    saturn_client::timeline::delegations(entries, &ids)
        .into_iter()
        .filter_map(|(id, child)| Some((id, *targets.get(child)?)))
        .collect()
}

pub(crate) fn card(s: &State, item: &str, id: &str) -> Option<El> {
    child(s, id)
        .filter(|row| show_card(s, row))
        .map(|row| body(s, row, "chat", item))
}

pub(super) fn sidebar(s: &State) -> Option<El> {
    let mut list = col().gap(6.);
    let parent = s.active.as_deref()?;
    let mut n = 0;
    for session in &s.sessions {
        if session.parent_id.as_deref() == Some(parent) && child(s, &session.id).is_some() {
            n += 1;
            list = list.child(body(s, session, "inspector", &session.id));
        }
    }
    (n > 0).then_some(list)
}

fn body(s: &State, session: &Session, place: &str, suffix: &str) -> El {
    let id = &session.id;
    let t = &s.theme;
    let ui = &s.inspector.tasks;
    let item = ui.items.get(id);
    let watch = ui.watched.as_ref() == Some(id);
    let (name, color) = match item.map(|a| a.status) {
        Some(TaskStatus::Waiting) => ("Waiting for you", t.waiting),
        Some(TaskStatus::Running) => ("Working", t.working),
        Some(TaskStatus::Done) => ("Done", t.idle),
        Some(TaskStatus::Stopped) => ("Stopped", t.stopped),
        Some(TaskStatus::Failed) => ("Failed", t.error),
        None => ("Checking…", t.muted),
    };
    let key = |op: &str| format!("{place}-task-{op}-{suffix}");
    let title = &session.title;
    let mut card = col()
        .w_full()
        .min_w(0.)
        .gap(6.)
        .padding(10.)
        .radius(10.)
        .fill(c(t.elevated))
        .border(1., c(t.border))
        .key(key("card"))
        .role("group")
        .label(format!("Task · {title}"))
        .child(
            row()
                .items_center()
                .gap(7.)
                .child(icon("sparkle", 14., color))
                .child(label(title, 13., 550., t.text).grow(1.).truncate())
                .child(label(name, 11.5, 500., color)),
        );
    let agent = item.map_or(session.agent.as_deref().unwrap_or("Agent"), |task| {
        task.agent.as_str()
    });
    let mut actions = row()
        .items_center()
        .gap(5.)
        .child(label(agent, 12., 500., t.muted).shrink().truncate())
        .child(spring());
    let target = id.clone();
    actions = actions.child(
        view::link(&key("watch"), if watch { "Hide" } else { "Watch" }, t).on_press(
            move |s: &mut State, tx: &mut Tx| {
                if child(s, &target).is_none() {
                    return;
                }
                s.inspector.tasks.watched = (!watch).then(|| target.clone());
                crate::view::restore_connections(s, tx);
            },
        ),
    );
    if item.is_some_and(active) && !ui.stopping.contains(id) {
        let target = id.clone();
        actions = actions.child(
            view::link(&key("stop"), "Stop", t)
                .on_press(move |s: &mut State, tx: &mut Tx| stop(s, &target, tx)),
        );
    }
    let target = id.clone();
    actions = actions.child(view::link(&key("open"), "Open", t).on_press(
        move |s: &mut State, tx: &mut Tx| {
            if child(s, &target).is_some() {
                s.open(&target, tx);
            }
        },
    ));
    card = card.child(actions);
    if watch {
        card = card.child(
            col()
                .w_full()
                .h(270.)
                .child(chat::task_preview(s, id, &key("preview"))),
        );
    } else if let Some(item) = item {
        if !item.waiting_for.is_empty() {
            card = card.child(label(item.waiting_for.join("\n"), 12., 450., t.waiting).wrap());
        }
        if let Some(result) = &item.result
            && !result.is_empty()
        {
            card = card.child(
                col()
                    .key(key("result"))
                    .max_h(180.)
                    .scroll(ScrollSpec {
                        stick_bottom: false,
                    })
                    .child(label(result, 12.5, 400., t.text).wrap().selectable(true)),
            );
        }
    }
    card
}

#[cfg(test)]
mod tests {
    use super::*;
    use saturn_client::timeline::{Entry, Kind, Status};

    #[test]
    fn only_a_child_of_the_active_thread_on_the_same_machine_can_become_a_card() {
        let mut s = State::from_options(crate::Options {
            bundled: true,
            ..Default::default()
        });
        let parent = "@hub:P";
        s.active = Some(parent.to_owned());
        s.owners.insert(parent.into(), "hub".into());
        let child = |id: &str, parent: &str, created_at: i64, archived: bool| -> Session {
            serde_json::from_value(json!({"id":id,"parentId":parent,"title":"Test","titleLocked":false,"projectId":"project","repo":"example","cwd":"/private","kind":"agent","agent":"claude","command":[],"status":"running","archived":archived,"createdAt":created_at,"lastActivity":0,"view":"chat","access":"ask"})).unwrap()
        };
        s.sessions = vec![
            child("@hub:fresh", parent, 3, false),
            child("@hub:gone", parent, 2, true),
            child("@hub:foreign", "@hub:other", 1, false),
            child("@else:mistake", parent, 1, false),
            child("@hub:wrong", parent, 1, false),
        ];
        for id in ["@hub:fresh", "@hub:gone", "@hub:foreign", "@else:mistake"] {
            s.owners.insert(id.into(), "hub".to_owned());
        }
        s.owners.insert("@hub:wrong".into(), "else".into());
        let call = |id| Entry {
            id,
            kind: Kind::Tool {
                name: "saturn.delegate",
                output: None,
                status: Status::Done,
                started_at: None,
                ended_at: None,
            },
        };
        let cards = delegations(&s, &[call("first"), call("second")]);
        assert_eq!(cards.len(), 1);
        assert_eq!(cards["second"].id, "@hub:fresh");
    }
}
