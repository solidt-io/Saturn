//! Match the board's displayed ordering, including derived PR/CI columns.
//! All mutations go through the same handlers as the corresponding controls.
use super::*;
use crate::commands::Motion;
use rune_ui::{Key, KeyEvent};

pub(crate) fn select_project(s: &mut State) {
    if !s.pages.board.edit.visible
        && matches!(s.pages.board.section, Work | Inbox)
        && !s.pages.spaces.shared()
    {
        let project = current_project(s).unwrap_or_default();
        if s.pages.board.scope() != project {
            s.pages.board.scope = Some(project);
            s.pages.board.selection = Default::default();
            s.pages.board.filter.clear();
            s.pages.board.facet = None;
            s.pages.board.priority.clear();
        }
    }
}

pub(crate) fn find_in(s: &State) -> String {
    if s.page == "tasks" && !s.pages.spaces.shared() {
        s.pages.board.scope().to_owned()
    } else {
        current_project(s).unwrap_or_default()
    }
}

pub(crate) fn open_result(
    s: &mut State,
    project: &str,
    task: Option<String>,
    doc: Option<u64>,
    tx: &mut Tx,
) {
    if !native_tasks(s)
        || editing(s)
        || (!project.is_empty() && !local_projects(s).any(|p| p.id == project))
    {
        return;
    }
    s.pages.board.scope = Some(project.to_owned());
    navigate(s, Work, tx);
    // Refresh before editing. A stale search result must never resurrect
    // a task that was removed or open a task owned by another project.
    s.pages.board.inspect_on_load = task.map(|id| (project.into(), id));
    s.dispatch("tasks", tx);
    if s.page == "tasks"
        && let Some(id) = doc
    {
        s.pages.board.focus_on_load = false;
        s.pages.board.section = Docs;
        docs::open_initial(s, id, tx);
    }
}

pub(crate) fn editing(s: &State) -> bool {
    s.page == "tasks" && s.pages.board.edit.visible && !s.pages.spaces.shared()
}

pub(crate) fn active(s: &State) -> bool {
    s.page == "tasks"
        && !s.pages.spaces.shared()
        && !editing(s)
        && matches!(s.pages.board.section, Work | Inbox)
        && native_tasks(s)
        && !spaces::providers::custom_board(s)
}

pub(crate) fn cancel_range(s: &mut State) -> bool {
    s.pages.board.selection.cancel()
}

pub(super) fn column_visible(b: &Board, column: BoardStatus) -> bool {
    b.all
        || matches!(column, Backlog | Doing | Review | Done)
        || b.scoped().any(|r| r.column == column)
}

fn order(s: &State) -> Vec<&BoardTask> {
    let rows = s.pages.board.rows(s);
    BoardStatus::ALL
        .into_iter()
        .flat_map(|column| rows.iter().copied().filter(move |r| r.column == column))
        .collect()
}

// Moving a card changes its parent. Rune's positional focus fallback
// would otherwise land on the previous column's Add button.
pub(super) fn focused_card(s: &State, tx: &Tx) -> Option<String> {
    if !active(s) || crate::view::overlay_open(s) {
        return None;
    }
    Some(tx.focused()?.strip_prefix("task-card-")?.to_owned())
}

pub(super) fn focus(s: &mut State, target: Option<String>, tx: &mut Tx) {
    if !active(s) {
        return;
    }
    let rows = order(s);
    let id = target
        .filter(|id| rows.iter().any(|r| r.ref_ == *id))
        .or_else(|| rows.first().map(|r| r.ref_.clone()));
    if let Some(id) = &id {
        tx.focus_and_reveal(format!("task-card-{id}"), true);
    } else {
        tx.focus("task-create", true);
    }
    s.pages.board.selection.cursor = id;
}

pub(super) fn loaded(s: &mut State, tx: &mut Tx) {
    let b = &mut s.pages.board;
    let requested = std::mem::take(&mut b.focus_on_load);
    if b.selection
        .marked
        .iter()
        .any(|key| !b.tasks.iter().any(|task| &task.ref_ == key))
    {
        b.selection.cancel();
    }
    if let Some((project, id)) = b.inspect_on_load.take()
        && b.scope() == project
        && active(s)
        && !crate::view::overlay_open(s)
    {
        if s.pages
            .board
            .tasks
            .iter()
            .any(|r| r.ref_ == id && r.project_id == project)
        {
            inspect(s, &id, tx);
            return;
        }
        s.notice = Some("The selected task no longer exists.".into());
    }
    if requested
        && !crate::view::overlay_open(s)
        && !tx.text_focused()
        && tx
            .focused()
            .is_none_or(|k| k.starts_with("task-card-") || k == "task-create")
    {
        focus(s, s.pages.board.selection.cursor.clone(), tx);
    }
}

pub(super) fn filtered(s: &mut State, tx: &mut Tx) {
    if active(s) {
        s.ui.drawer_open = false;
        focus(s, None, tx);
    }
}

pub(super) fn filter_key(s: &mut State, key: &KeyEvent, tx: &mut Tx) -> bool {
    if !active(s) || s.pages.board.filter.is_composing() {
        return false;
    }
    match key.key {
        Key::Escape => s.pages.board.filter.clear(),
        Key::Down => {}
        _ => return false,
    }
    filtered(s, tx);
    true
}

fn next(rows: &[&BoardTask], cursor: Option<usize>, motion: Motion) -> Option<usize> {
    if matches!(motion, Motion::Left | Motion::Right)
        && let Some(i) = cursor
    {
        let lane = rows[i].column;
        let offset = rows[..i]
            .iter()
            .rev()
            .take_while(|r| r.column == lane)
            .count();
        let other = if motion == Motion::Left {
            rows[..i].iter().rev().find(|r| r.column != lane)
        } else {
            rows[i + 1..].iter().find(|r| r.column != lane)
        };
        let Some(other) = other else {
            return Some(i);
        };
        let first = rows.iter().position(|r| r.column == other.column)?;
        let last = rows.iter().rposition(|r| r.column == other.column)?;
        return Some((first + offset).min(last));
    }
    motion.index(cursor, rows.len())
}

fn selected(rows: &[&BoardTask], selection: &crate::commands::Selection, id: &str) -> Vec<String> {
    rows.iter()
        .filter(|r| {
            if selection.visual() {
                selection.marked.contains(&r.ref_)
            } else {
                r.ref_ == id
            }
        })
        .map(|r| r.ref_.clone())
        .collect()
}

fn show(s: &mut State, section: Section, tx: &mut Tx) {
    if s.page != "tasks" {
        s.pages.board.scope = Some(current_project(s).unwrap_or_default());
        s.dispatch("tasks", tx);
    }
    if s.page != "tasks" {
        return;
    }
    navigate(s, section, tx);
    if matches!(section, Work | Inbox) {
        s.pages.board.focus_on_load = s.pages.requests.contains_key(&("board.list", true));
        focus(s, s.pages.board.selection.cursor.clone(), tx);
    }
}

pub(crate) fn command(s: &mut State, action: &str, tx: &mut Tx) {
    if !native_tasks(s) {
        s.notice = Some("The built-in Tasks view is unavailable.".into());
        return;
    }
    if editing(s) {
        form::command(s, action, tx);
        return;
    }
    match action {
        "task.work" => return show(s, Work, tx),
        "task.inbox" => return show(s, Inbox, tx),
        "task.docs" => return show(s, Docs, tx),
        "task.create" | "task.search" if !active(s) => show(s, Work, tx),
        _ => {}
    }
    if !active(s) {
        s.notice = Some("Open the private task board to use this action.".into());
        return;
    }
    match action {
        "task.create" => {
            cancel_range(s);
            create(s, Backlog, tx);
            return;
        }
        "nav.search" | "task.search" => {
            cancel_range(s);
            crate::view::show_rail(s);
            tx.focus_when_shown_and_reveal("tasks-search", false);
            return;
        }
        "task.refresh" => {
            load(s, tx);
            return;
        }
        "task.list" | "task.sort" | "task.priority" | "task.columns" => {
            let b = &mut s.pages.board;
            b.selection.cancel();
            match action {
                "task.list" => b.list ^= true,
                "task.priority" => b.priority = cycle(PRIORITIES, &b.priority),
                "task.columns" => b.all ^= true,
                _ => b.sort = (b.sort + 1) % SORTS.len(),
            }
            focus(s, s.pages.board.selection.cursor.clone(), tx);
            return;
        }
        _ => {}
    }
    let rows = order(s);
    let selection = &s.pages.board.selection;
    let cursor = rows
        .iter()
        .position(|r| Some(&r.ref_) == selection.cursor.as_ref());
    if let Some(motion) = Motion::from_action(action) {
        if let Some(i) = next(&rows, cursor, motion) {
            let keys = rows.iter().map(|r| r.ref_.as_str()).collect::<Vec<_>>();
            let mut moved = selection.clone();
            moved.move_to(&keys, i);
            tx.focus_and_reveal(format!("task-card-{}", keys[i]), true);
            s.pages.board.selection = moved;
        }
        return;
    }
    let Some(row) = rows.get(cursor.unwrap_or(0)) else {
        s.notice = Some("No matching tasks. Press c to create one.".into());
        return;
    };
    let id = row.ref_.clone();
    match action {
        "nav.visual" => s.pages.board.selection.toggle(&id),
        "nav.copy" => {
            let text = rows
                .iter()
                .filter(|r| {
                    if selection.visual() {
                        selection.marked.contains(&r.ref_)
                    } else {
                        r.ref_ == id
                    }
                })
                .map(|r| format!("{}  {}", r.ref_, r.title))
                .collect::<Vec<_>>()
                .join("\n");
            if !text.is_empty() {
                tx.copy(text);
                s.notice = Some("Copied task references and titles".into());
            }
            cancel_range(s);
        }
        "task.pin" => {
            let ids = selected(&rows, selection, &id);
            let pins = &mut s.pages.board.pinned;
            let pin = ids.iter().any(|id| !pins.contains(id));
            pins.retain(|p| !ids.contains(p));
            if pin {
                pins.extend(ids);
            }
            cancel_range(s);
        }
        "task.left" | "task.right" => {
            if selection.visual() {
                s.notice = Some("Press Esc to leave Visual before moving one task.".into());
                return;
            }
            let columns: Vec<_> = BoardStatus::ALL
                .into_iter()
                .filter(|c| column_visible(&s.pages.board, *c))
                .collect();
            let Some(i) = columns.iter().position(|c| *c == row.column) else {
                return;
            };
            let dest = if action == "task.left" {
                i.checked_sub(1)
            } else {
                Some(i + 1)
            };
            if let Some(&status) = dest.and_then(|i| columns.get(i)) {
                move_task(s, &id, status, tx);
            }
        }
        "task.thread" => {
            if let Some(thread) = row
                .subtasks
                .iter()
                .filter_map(|sub| sub.session_id.as_ref())
                .find(|id| {
                    s.sessions
                        .iter()
                        .any(|r| r.id == **id && r.project_id == row.project_id)
                })
                .cloned()
            {
                s.open(&thread, tx);
            } else {
                s.notice = Some("This task has no open thread.".into());
            }
        }
        "task.open" | "nav.open" | "nav.insert" | "task.subtask" | "task.history"
        | "task.agent" | "task.review" => {
            cancel_range(s);
            inspect(s, &id, tx);
            form::command(s, action, tx);
        }
        _ => {}
    }
}
