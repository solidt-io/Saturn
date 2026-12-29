use super::*;

#[derive(Default)]
pub(super) struct Edit {
    pub(super) visible: bool,
    original: Option<BoardTask>,
    project: String,
    title: TextEdit,
    body: TextEdit,
    due: TextEdit,
    area: TextEdit,
    labels: TextEdit,
    blockers: TextEdit,
    add: TextEdit,
    agent: TextEdit,
    branch: TextEdit,
    status: BoardStatus,
    priority: String,
    kind: String,
    deleting: bool,
    sending: Option<usize>,
    message: String,
    history: bool,
    events: Option<Vec<Change>>,
}

#[derive(serde::Deserialize)]
struct Change {
    at: i64,
    changes: Vec<String>,
}

pub(super) fn refresh_history(s: &mut State, tx: &mut Tx) {
    let edit = &mut s.pages.board.edit;
    if !edit.history {
        return;
    }
    let Some(id) = edit.original.as_ref().map(|t| t.ref_.clone()) else {
        return;
    };
    call(
        s,
        "",
        "board.history",
        json!({"ref":id}),
        tx,
        move |s, v, _| {
            let edit = &mut s.pages.board.edit;
            if edit.history && edit.original.as_ref().is_some_and(|t| t.ref_ == id) {
                edit.events = Some(serde_json::from_value(v)?);
            }
            Ok(())
        },
    );
}

fn toggle_history(s: &mut State, tx: &mut Tx) {
    let edit = &mut s.pages.board.edit;
    edit.history = !edit.history;
    edit.events = None;
    edit.deleting = false;
    refresh_history(s, tx);
}

fn history(s: &State, task: &BoardTask) -> El {
    let t = &s.theme;
    let e = &s.pages.board.edit;
    let mut list = col()
        .key("task-history-events")
        .gap(10.)
        .w_full()
        .child(label(&task.title, 14., 600., t.text).wrap());
    if let Some(changes) = &e.events {
        if changes.is_empty() {
            list = list.child(note(t, "No changes recorded in Saturn yet."));
        }
        for change in changes {
            let time =
                chrono::DateTime::from_timestamp_millis(change.at).map_or_else(String::new, |dt| {
                    dt.with_timezone(&chrono::Local)
                        .format("%b %-d, %Y · %H:%M")
                        .to_string()
                });
            let mut item = panel(t).child(hint(t, &time));
            for text in &change.changes {
                let title = text
                    .strip_prefix("Module · ")
                    .map_or_else(|| text.clone(), |area| format!("Area · {area}"));
                item = item.child(label(title, 13., 400., t.text).wrap().selectable(true));
            }
            list = list.child(item);
        }
    } else if s.pages.requests.contains_key(&("board.history", true)) {
        list = list.child(note(t, "Loading history…"));
    } else {
        list = list.child(
            button(t, "task-history-retry", "Retry loading history", false)
                .on_press(refresh_history),
        );
    }
    if let Some(created) = &task.created {
        list = list.child(note(t, &format!("Created {created}")));
    }
    dialog(
        t,
        "task-history-view",
        "Task history",
        list,
        line()
            .w_full()
            .child(spring())
            .child(button(t, "task-history-back", "Back to task", true).on_press(toggle_history)),
        |s| s.pages.board.edit.history = false,
    )
}

impl Edit {
    fn from_task(row: &BoardTask) -> Self {
        Self {
            visible: true,
            original: Some(row.clone()),
            project: row.project_id.clone(),
            title: TextEdit::new(&row.title),
            body: TextEdit::new(&row.body),
            status: row.status,
            due: TextEdit::new(row.due.as_deref().unwrap_or_default()),
            area: TextEdit::new(row.module.as_deref().unwrap_or_default()),
            labels: TextEdit::new(row.labels.join(", ")),
            blockers: TextEdit::new(row.blocked_by.join(", ")),
            priority: row.priority.clone().unwrap_or_default(),
            kind: row.work_type.clone().unwrap_or_default(),
            ..Self::default()
        }
    }
    fn params(&self) -> Value {
        let csv = |value: &TextEdit| {
            value
                .text
                .split(',')
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        let mut p = json!({"title":self.title.text.trim(),"body":self.body.text,"status":self.status,
            "priority":self.priority,"workType":self.kind,"due":self.due.text.trim(),"module":self.area.text.trim(),
            "labels":csv(&self.labels),"blockedBy":csv(&self.blockers)});
        let lines = self
            .add
            .text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>();
        if let Some(task) = &self.original {
            p["ref"] = json!(task.ref_);
            p["addSubtasks"] = json!(lines);
        } else {
            p["project"] = json!(self.project);
            p["subtasks"] = json!(lines);
        }
        p
    }
}
pub(super) fn inspect(s: &mut State, id: &str, tx: &mut Tx) {
    let b = &mut s.pages.board;
    if let Some(task) = b.tasks.iter().find(|t| t.ref_ == id) {
        b.selection.cursor = Some(id.to_owned());
        b.selection.cancel();
        b.edit_generation = b.edit_generation.wrapping_add(1);
        b.edit = Edit::from_task(task);
        tx.focus("task-title", false);
    }
}
pub(super) fn create(s: &mut State, status: BoardStatus, tx: &mut Tx) {
    let b = &s.pages.board;
    let project = if b.scope().is_empty() {
        current_project(s).unwrap_or_default()
    } else {
        b.scope().into()
    };
    let mut edit = Edit {
        visible: true,
        status,
        project,
        priority: b.priority.clone(),
        kind: "task".into(),
        ..Edit::default()
    };
    if let Some((labels, value)) = &b.facet {
        if *labels {
            edit.labels = TextEdit::new(value);
        } else {
            edit.area = TextEdit::new(value);
        }
    }
    s.pages.board.edit_generation = s.pages.board.edit_generation.wrapping_add(1);
    s.pages.board.edit = edit;
    tx.focus("task-title", false);
}
fn close(s: &mut State) {
    s.pages.board.edit = Edit::default();
}

fn cancel(s: &mut State, tx: &mut Tx) {
    let target = s.pages.board.selection.cursor.clone();
    close(s);
    if keyboard::active(s) {
        keyboard::focus(s, target, tx);
    }
}
fn save(s: &mut State, tx: &mut Tx) {
    let edit = &mut s.pages.board.edit;
    if edit.title.text.trim().is_empty() || edit.project.is_empty() {
        edit.message = "Select a project and give the task a title.".into();
        return;
    }
    let method = if let Some(row) = &edit.original {
        if !s
            .pages
            .board
            .tasks
            .iter()
            .any(|t| t.ref_ == row.ref_ && t.updated_at == row.updated_at)
        {
            edit.message =
                "This task has changed. Close and reopen it to see the current version.".into();
            return;
        }
        "board.update"
    } else {
        "board.create"
    };
    let p = edit.params();
    let submitted = p.clone();
    let generation = s.pages.board.edit_generation;
    call(s, "", method, p, tx, move |s, v, tx| {
        let task: BoardTask = serde_json::from_value(v)?;
        let id = task.ref_.clone();
        let current = s.pages.board.edit_generation == generation && s.pages.board.edit.visible;
        let should_close = current && s.pages.board.edit.params() == submitted;
        if current && !should_close {
            // Preserve typing while the RPC was in flight. A second save
            // must update the newly created task, not create a duplicate.
            let draft = &mut s.pages.board.edit;
            let lines = if draft.original.is_some() {
                "addSubtasks"
            } else {
                "subtasks"
            };
            if draft.params()[lines] == submitted[lines] {
                draft.add.clear();
            }
            if draft.body.text == submitted["body"].as_str().unwrap_or_default() {
                draft.body = TextEdit::new(&task.body);
            }
            draft.original = Some(task.clone());
            draft.message = "Saved. Newer edits are still in your draft.".into();
        }
        update(s, task, tx);
        if should_close {
            close(s);
            if s.page == "tasks" && !s.pages.spaces.shared() {
                keyboard::focus(s, Some(id), tx);
            }
        }
        Ok(())
    });
}
fn remove(s: &mut State, tx: &mut Tx) {
    let edit = &mut s.pages.board.edit;
    if !edit.deleting {
        edit.deleting = true;
        return;
    }
    let Some(task) = &edit.original else {
        return;
    };
    let id = task.ref_.clone();
    let generation = s.pages.board.edit_generation;
    call(
        s,
        "",
        "board.remove",
        json!({"ref":id}),
        tx,
        move |s, _, tx| {
            s.pages.board.tasks.retain(|task| task.ref_ != id);
            s.pages.board.pinned.retain(|key| key != &id);
            if s.pages.board.edit_generation == generation {
                close(s);
            }
            if s.sample && s.page == "tasks" {
                load(s, tx);
            }
            Ok(())
        },
    );
}
fn subtask(s: &mut State, index: usize, done: Option<bool>, tx: &mut Tx) {
    let edit = &mut s.pages.board.edit;
    let Some(task) = &edit.original else {
        return;
    };
    if edit.params() != Edit::from_task(task).params() {
        edit.message = "Save your edits before changing the checklist or sending a subtask.".into();
        return;
    }
    if !s
        .pages
        .board
        .tasks
        .iter()
        .any(|r| r.ref_ == task.ref_ && r.updated_at == task.updated_at)
    {
        edit.message = "This task has changed. Close and reopen it first.".into();
        return;
    }
    let generation = s.pages.board.edit_generation;
    let draft = edit.params();
    let (method, p) = if let Some(done) = done {
        (
            "board.subtask",
            json!({"ref":task.ref_,"index":index,"done":done}),
        )
    } else {
        let agent = edit.agent.text.trim();
        if agent.is_empty() {
            edit.message = "Enter an agent name.".into();
            return;
        }
        (
            "board.send",
            json!({"ref":task.ref_,"index":index,"agent":agent,"branch":edit.branch.text.trim()}),
        )
    };
    call(s, "", method, p, tx, move |s, mut v, tx| {
        let session = v.get_mut("session").map(Value::take);
        let task: BoardTask = serde_json::from_value(if session.is_some() {
            v["task"].take()
        } else {
            v
        })?;
        let e = &mut s.pages.board.edit;
        let current = s.pages.board.edit_generation == generation
            && e.visible
            && e.original.as_ref().is_some_and(|x| x.ref_ == task.ref_);
        let unchanged = current && e.params() == draft;
        if unchanged {
            e.body = TextEdit::new(&task.body);
            e.status = task.status;
            e.original = Some(task.clone());
            e.message.clear();
            e.sending = None;
        } else if current {
            e.message = "The checklist changed while you were editing. Review your draft.".into();
        }
        update(s, task, tx);
        if let Some(v) = session
            && unchanged
            && s.page == "tasks"
            && !s.pages.spaces.shared()
        {
            close(s);
            open_session(s, "", v, tx)?;
        }
        Ok(())
    });
}
fn prepare(s: &mut State, index: usize, tx: &mut Tx) {
    let agent = s
        .active()
        .and_then(|r| r.agent.as_deref())
        .unwrap_or("codex")
        .to_owned();
    let edit = &mut s.pages.board.edit;
    edit.branch.clear();
    edit.agent = TextEdit::new(&agent);
    edit.agent.set_selection(0, agent.len());
    edit.sending = Some(index);
    tx.focus_and_reveal("subtask-agent", false);
}

pub(super) fn command(s: &mut State, action: &str, tx: &mut Tx) {
    let edit = &s.pages.board.edit;
    if !edit.visible || edit.history {
        return;
    }
    match action {
        "task.save" => save(s, tx),
        "task.subtask" => tx.focus_and_reveal("task-add-subtasks", false),
        "task.history" if edit.original.is_some() => toggle_history(s, tx),
        "task.agent" | "task.review" => {
            let Some(task) = edit.original.as_ref() else {
                return;
            };
            if action == "task.agent" {
                let ready = task
                    .subtasks
                    .iter()
                    .find(|sub| !sub.done && !sub.review && sub.session_id.is_none());
                if let Some(sub) = ready {
                    prepare(s, sub.index, tx);
                } else {
                    s.pages.board.edit.message =
                        "Add an unassigned subtask and save it first.".into();
                    tx.focus_and_reveal("task-add-subtasks", false);
                }
            } else if let Some(sub) = task.subtasks.iter().find(|sub| sub.review) {
                tx.focus_and_reveal(format!("subtask-check-{}", sub.index), true);
            } else {
                s.pages.board.edit.message = "No subtask is waiting for review.".into();
            }
        }
        _ => {}
    }
}

fn keys(s: &mut State, event: &rune_ui::KeyEvent, tx: &mut Tx) -> bool {
    use rune_ui::Key;
    if event.key == Key::Escape {
        let d = &s.pages.board.edit;
        if [
            &d.title,
            &d.body,
            &d.add,
            &d.due,
            &d.area,
            &d.labels,
            &d.blockers,
            &d.agent,
            &d.branch,
        ]
        .iter()
        .any(|field| field.is_composing())
        {
            return false;
        }
        cancel(s, tx);
        return true;
    }
    if event.mods.alt || event.mods.shift || !(event.mods.ctrl || event.mods.cmd || event.mods.logo)
    {
        return false;
    }
    if event.key == Key::Enter
        && matches!(tx.focused(), Some("subtask-agent" | "subtask-branch"))
        && let Some(index) = s.pages.board.edit.sending
    {
        subtask(s, index, None, tx);
        return true;
    }
    if matches!(event.key, Key::Command('s')) || matches!(&event.key,Key::Text(c) if c=="s") {
        save(s, tx);
        return true;
    }
    false
}

fn checklist(s: &State, row: &BoardTask) -> El {
    let t = &s.theme;
    let mut group = col().gap(4.).w_full();
    for sub in &row.subtasks {
        let (index, done) = (sub.index, sub.done);
        let mut task = line()
            .w_full()
            .child(
                tool(
                    t,
                    format!("subtask-check-{index}"),
                    if done { "check" } else { "box" },
                    "Toggle subtask",
                )
                .on_press(move |s: &mut State, tx: &mut Tx| subtask(s, index, Some(!done), tx)),
            )
            .child(flex(
                label(&sub.text, 13., 400., if done { t.dim } else { t.text }).wrap(),
            ));
        if sub.review {
            task = task.child(chip(t, "Review", t.waiting));
        }
        if let Some(id) = &sub.session_id
            && s.sessions.iter().any(|r| r.id == *id)
        {
            let id = id.clone();
            task = task.child(
                button(t, format!("subtask-open-{index}"), "Open thread", true)
                    .on_press(move |s: &mut State, tx: &mut Tx| s.open(&id, tx)),
            );
        } else if !done {
            task = task.child(
                tool(t, format!("subtask-agent-{index}"), "send", "Send to agent")
                    .on_press(move |s: &mut State, tx: &mut Tx| prepare(s, index, tx)),
            );
        }
        group = group.child(task.key(format!("subtask-{index}")));
    }
    if let Some(index) = s.pages.board.edit.sending {
        group = group.child(
            col()
                .w_full()
                .gap(6.)
                .child(
                    input(
                        t,
                        "subtask-agent",
                        "Agent",
                        &s.pages.board.edit.agent,
                        |s| &mut s.pages.board.edit.agent,
                    )
                    .w_full(),
                )
                .child(
                    input(
                        t,
                        "subtask-branch",
                        "Worktree branch (optional, defaults to current checkout)",
                        &s.pages.board.edit.branch,
                        |s| &mut s.pages.board.edit.branch,
                    )
                    .w_full(),
                )
                .child(
                    primary(t, "subtask-send", "send", "Send to agent  ·  Ctrl+Enter")
                        .on_press(move |s: &mut State, tx: &mut Tx| subtask(s, index, None, tx)),
                ),
        );
    }
    group
}

pub(super) fn render(s: &State) -> Option<El> {
    let b = &s.pages.board;
    let e = &b.edit;
    if !e.visible {
        return None;
    }
    let t = &s.theme;
    if e.history
        && let Some(task) = &e.original
    {
        return Some(history(s, task));
    }
    let mut body = col().w_full().gap(9.);
    if e.original.is_none() {
        let name = if e.project.is_empty() {
            "No local projects"
        } else {
            project_name(s, &e.project)
        };
        body = body.child(
            btn(t, "task-project", name)
                .child(icon("folder", 14., t.muted))
                .child(hint(t, name))
                .child(icon("chev-d", 12., t.muted))
                .on_press(|s: &mut State| {
                    let id = cycle(
                        local_projects(s).map(|p| p.id.as_str()),
                        &s.pages.board.edit.project,
                    );
                    s.pages.board.edit.project = id;
                }),
        );
    }
    let mut stages = row().gap(2.).w_full().scroll_x().key("task-stages");
    for status in BoardStatus::ALL {
        stages = stages.child(
            button(
                t,
                format!("task-status-{}", status.as_str()),
                name(status),
                status == e.status,
            )
            .px(7.)
            .on_press(move |s: &mut State| s.pages.board.edit.status = status),
        );
    }
    let priority = if e.priority.is_empty() {
        "Priority"
    } else {
        &e.priority
    };
    let kind = if e.kind.is_empty() { "Type" } else { &e.kind };
    body = body
        .child(
            input(t, "task-title", "Title", &e.title, |s| {
                &mut s.pages.board.edit.title
            })
            .w_full()
            .on_submit(save),
        )
        .child(stages)
        .child(
            line()
                .w_full()
                .child(button(t, "task-kind", kind, !e.kind.is_empty()).on_press(
                    |s: &mut State| {
                        let e = &mut s.pages.board.edit;
                        e.kind = cycle(["task", "feature", "improvement", "bug"], &e.kind);
                    },
                ))
                .child(
                    button(t, "task-priority", priority, !e.priority.is_empty()).on_press(
                        |s: &mut State| {
                            let e = &mut s.pages.board.edit;
                            e.priority = cycle(PRIORITIES, &e.priority);
                        },
                    ),
                )
                .child(flex(input(
                    t,
                    "task-due",
                    "Due date · YYYY-MM-DD",
                    &e.due,
                    |s| &mut s.pages.board.edit.due,
                ))),
        )
        .child(
            line()
                .w_full()
                .child(flex(input(t, "task-area", "Area", &e.area, |s| {
                    &mut s.pages.board.edit.area
                })))
                .child(flex(input(
                    t,
                    "task-labels",
                    "Labels, comma separated",
                    &e.labels,
                    |s| &mut s.pages.board.edit.labels,
                ))),
        )
        .child(
            input(
                t,
                "task-blockers",
                "Blocked by · project/id, …",
                &e.blockers,
                |s| &mut s.pages.board.edit.blockers,
            )
            .w_full(),
        )
        .child(
            area(t, "task-body", "Description (Markdown)", &e.body, |s| {
                &mut s.pages.board.edit.body
            })
            .w_full(),
        )
        .child(hint(t, "Subtasks   ·   Ctrl+S Save"));
    if let Some(row) = &e.original {
        body = body.child(checklist(s, row));
    }
    body = body.child(
        area(
            t,
            "task-add-subtasks",
            "Add subtasks, one per line",
            &e.add,
            |s| &mut s.pages.board.edit.add,
        )
        .h(68.)
        .w_full(),
    );
    if !e.message.is_empty() {
        body = body.child(label(&e.message, 12., 400., t.waiting).wrap());
    }
    let mut buttons = line().w_full();
    if let Some(task) = &e.original {
        let id = task.ref_.clone();
        let linked = id.clone();
        buttons = buttons
            .child(button(t, "task-history", "History", false).on_press(toggle_history))
            .child(button(t, "task-docs", "Linked docs", false).on_press(
                move |s: &mut State, tx: &mut Tx| {
                    let edit = &mut s.pages.board.edit;
                    if edit
                        .original
                        .as_ref()
                        .is_some_and(|item| Edit::from_task(item).params() != edit.params())
                    {
                        edit.message = "Save your changes before opening linked documents.".into();
                        return;
                    }
                    close(s);
                    s.pages.board.section = Docs;
                    docs::enter(s, Some(linked.clone()), tx);
                },
            ))
            .child(
                button(
                    t,
                    "task-delete",
                    if e.deleting {
                        "Confirm delete"
                    } else {
                        "Delete"
                    },
                    e.deleting,
                )
                .on_press(remove),
            )
            .child(
                button(
                    t,
                    "task-pin",
                    if b.pinned.contains(&id) {
                        "Unpin"
                    } else {
                        "Pin"
                    },
                    false,
                )
                .on_press(move |s: &mut State| {
                    let pins = &mut s.pages.board.pinned;
                    if pins.contains(&id) {
                        pins.retain(|x| *x != id);
                    } else {
                        pins.push(id.clone());
                    }
                }),
            );
    }
    buttons = buttons
        .child(spring())
        .child(button(t, "task-cancel", "Cancel", false).on_press(cancel))
        .child(
            primary(
                t,
                "task-save",
                "check",
                if e.original.is_some() {
                    "Save"
                } else {
                    "Create task"
                },
            )
            .on_press(save),
        );
    Some(
        dialog(
            t,
            "task-edit",
            e.original.as_ref().map_or("New task", |r| &r.ref_),
            body,
            buttons,
            close,
        )
        .on_key_preview(keys),
    )
}
