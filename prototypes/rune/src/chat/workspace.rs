//! Live Git changes and the shared saved-turn patch reader. Read-only calls
//! are routed to the original session. Nothing in this panel sends a prompt.
mod diff;
use super::*;
pub(super) use diff::patch;
use serde::Deserialize;
use timeline::{chevron, counts, small};

#[derive(Default)]
pub(super) struct Workspace {
    revision: u64,
    pub(super) forced: bool,
    open: bool,
    loading: bool,
    summary: Option<Summary>,
    error: Option<String>,
    file: Option<Selected>,
    controls: HashMap<String, diff::Controls>,
}

#[derive(Deserialize)]
struct Summary {
    total: usize,
    files: Vec<File>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct File {
    path: String,
    added: Option<u64>,
    removed: Option<u64>,
    #[serde(default)]
    new_file: bool,
}

struct Selected {
    index: usize,
    result: Option<Result<String, String>>,
}

pub(super) fn visible(s: &State) -> bool {
    let ui = &s.chat.workspace;
    ui.forced || ui.summary.as_ref().is_some_and(|summary| summary.total > 0)
}

fn active(s: &State, id: &str) -> bool {
    !s.sample
        && s.active.as_deref() == Some(id)
        && current(s).is_some_and(|t| t.machine == s.machine(id) && !t.busy && t.ready)
}

pub(crate) fn show(s: &mut State, tx: &mut Tx) {
    let Some(id) = s.active.clone().filter(|id| active(s, id)) else {
        s.error = Some("Select an idle, connected chat to review its workspace.".into());
        return;
    };
    s.page.clear();
    s.chat.workspace.forced = true;
    s.chat.workspace.open = true;
    refresh(s, &id);
    scroll_to_end(tx);
    tx.request_poll();
}

pub(crate) fn refresh(s: &mut State, id: &str) {
    if !active(s, id) {
        return;
    }
    let id = id.to_owned();
    let machine = s.machine(&id).to_owned();
    let generation = s.chat.generation;
    let ui = &mut s.chat.workspace;
    ui.file = None;
    ui.loading = true;
    ui.error = None;
    ui.controls.remove("live");
    ui.revision = ui.revision.wrapping_add(1);
    let revision = ui.revision;
    s.request(
        &machine,
        "sessions.changes",
        json!({"id":id}),
        move |s, r, _| {
            if generation != s.chat.generation
                || revision != s.chat.workspace.revision
                || !active(s, &id)
            {
                return;
            }
            let ui = &mut s.chat.workspace;
            ui.loading = false;
            match r
                .and_then(|data| serde_json::from_value::<Summary>(data).map_err(|e| e.to_string()))
            {
                Ok(mut summary) => {
                    summary.files.truncate(500);
                    ui.summary = Some(summary);
                }
                Err(error) => {
                    ui.summary = None;
                    ui.error = Some(error);
                }
            }
        },
    );
}

fn toggle(s: &mut State, index: usize, tx: &mut Tx) {
    let Some(id) = s.active.clone().filter(|id| active(s, id)) else {
        return;
    };
    let machine = s.machine(&id).to_owned();
    let generation = s.chat.generation;
    let ui = &mut s.chat.workspace;
    if ui.loading {
        return;
    }
    let Some(file) = ui.summary.as_ref().and_then(|r| r.files.get(index)) else {
        return;
    };
    ui.revision = ui.revision.wrapping_add(1);
    ui.controls.remove("live");
    if ui.file.as_ref().is_some_and(|f| f.index == index) {
        ui.file = None;
        return;
    }
    let params = json!({"id":id,"path":file.path});
    let revision = ui.revision;
    ui.file = Some(Selected {
        index,
        result: None,
    });
    s.request(&machine, "sessions.changes", params, move |s, r, _| {
        if generation != s.chat.generation
            || revision != s.chat.workspace.revision
            || !active(s, &id)
        {
            return;
        }
        if let Some(selected) = &mut s.chat.workspace.file {
            selected.result =
                Some(r.and_then(|v| serde_json::from_value(v).map_err(|e| e.to_string())));
        }
    });
    tx.request_poll();
}

pub(super) fn render(s: &State) -> El {
    let t = &s.theme;
    let ui = &s.chat.workspace;
    let total = ui.summary.as_ref().map_or(0, |r| r.total);
    let files = ui.summary.as_ref().map_or(&[][..], |r| &r.files);
    let added = files
        .iter()
        .filter_map(|f| f.added)
        .fold(0u64, u64::saturating_add);
    let removed = files
        .iter()
        .filter_map(|f| f.removed)
        .fold(0u64, u64::saturating_add);
    let title = format!(
        "Workspace changes · {total} file{}",
        if total == 1 { "" } else { "s" }
    );
    let mut head = button("workspace-changes", &title, t)
        .h(35.2)
        .w(0.)
        .grow(1.)
        .min_w(0.)
        .gap(7.)
        .child(chevron(ui.open, t))
        .child(small(title, t).truncate())
        .child(spring())
        .on_press(|s: &mut State| s.chat.workspace.open = !s.chat.workspace.open);
    if added != 0 || removed != 0 {
        head = head.child(counts(added, removed, t));
    }
    let refresh = tool(
        "workspace-refresh",
        "refresh",
        "Refresh workspace changes",
        14.,
        t,
    )
    .on_press(|s: &mut State, tx: &mut Tx| {
        if let Some(id) = s.active.clone() {
            s.chat.workspace.forced = true;
            refresh(s, &id);
            tx.request_poll();
        }
    });
    let mut body = col()
        .w_full()
        .py(1.)
        .border(1., c(t.divider))
        .radius(11.)
        .child(
            row()
                .w_full()
                .center_y()
                .px(5.)
                .child(head)
                .child(if ui.loading { refresh.inert() } else { refresh }),
        );
    if ui.loading {
        return body.child(small("Checking the workspace…", t).px(12.).py(7.));
    }
    if let Some(error) = &ui.error {
        return body.child(label(error, 12., 400., t.error).wrap().padding(10.));
    }
    if !ui.open {
        return body;
    }
    let mut list = col()
        .w_full()
        .key("workspace-files")
        .max_h(420.)
        .scroll(ScrollSpec::default())
        .border_sides([1., 0., 0., 0.], c(t.divider))
        .child(
            small(
                if files.is_empty() {
                    "No uncommitted changes."
                } else {
                    "Uncommitted changes include edits made outside this chat."
                },
                t,
            )
            .wrap()
            .px(12.)
            .py(9.),
        );
    for (i, file) in files.iter().enumerate() {
        let selected = ui.file.as_ref().filter(|f| f.index == i);
        let stats = match (file.added, file.removed) {
            (Some(plus), Some(minus)) => counts(plus, minus, t),
            _ => small(if file.new_file { "New" } else { "Binary" }, t),
        };
        list = list.child(
            button(format!("workspace-file-{i}"), &file.path, t)
                .h(34.)
                .w_full()
                .px(12.)
                .gap(7.)
                .child(chevron(selected.is_some(), t))
                .child(small(&file.path, t).grow(1.).min_w(0.).truncate())
                .child(stats)
                .on_press(move |s: &mut State, tx: &mut Tx| toggle(s, i, tx)),
        );
        if let Some(selected) = selected {
            list = list.child(match &selected.result {
                Some(Ok(text)) => patch(
                    s,
                    s.active.as_deref().unwrap_or_default(),
                    "live",
                    &file.path,
                    file.new_file,
                    text,
                ),
                Some(Err(message)) => label(message, 12., 400., t.error).wrap().padding(10.),
                None => small("Loading patch…", t).padding(10.),
            });
        }
    }
    if total > files.len() {
        list =
            list.child(small(format!("Showing the first {} files", files.len()), t).padding(10.));
    }
    body = body.child(list);
    body
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn switching_a_file_or_refreshing_the_workspace_invalidates_the_pending_patch() {
        let mut s = State::from_options(crate::Options {
            bundled: true,
            ..Default::default()
        });
        let mut tx = Tx::default();
        s.sample = false;
        s.memory = None;
        s.active = Some("chat".into());
        s.chat.threads.insert(
            "chat".into(),
            Thread {
                ready: true,
                ..Thread::default()
            },
        );
        let summary = json!({"total":2,"files":[{"path":"one"},{"path":"two"}]});
        s.chat.workspace.summary = Some(serde_json::from_value(summary).unwrap());
        toggle(&mut s, 0, &mut tx);
        let first = s.pending.remove(&s.sequence).unwrap();
        toggle(&mut s, 1, &mut tx);
        let second = s.pending.remove(&s.sequence).unwrap();
        first(&mut s, Ok(json!("old")), &mut tx);
        assert!(s.chat.workspace.file.as_ref().unwrap().result.is_none());
        refresh(&mut s, "chat");
        second(&mut s, Ok(json!("late")), &mut tx);
        assert!(s.chat.workspace.file.is_none());
        let reply = s.pending.remove(&s.sequence).unwrap();
        s.active = Some("other".into());
        reply(&mut s, Ok(json!({"total":0,"files":[]})), &mut tx);
        assert_eq!(s.chat.workspace.summary.unwrap().total, 2);
    }
}
