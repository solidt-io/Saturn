use super::*;
use crate::commands::Motion;

pub(crate) fn run(s: &mut State, action: &str, tx: &mut Tx) {
    if action == "nav.search" {
        crate::view::find(s, "find.threads", tx);
        return;
    }
    if action == "thread.focus" {
        if s.page == "tasks" {
            s.dispatch("chat", tx);
        }
        crate::view::show_rail(s);
    }
    let ids = visible(s);
    let focus = tx.focused().and_then(|k| k.strip_prefix("rail-thread-"));
    let current = focus
        .or(s.sidebar.cursor.as_deref())
        .or(s.active.as_deref())
        .and_then(|id| ids.iter().position(|k| k == id));
    let idx = if let Some(motion) = Motion::from_action(action) {
        motion.index(current, ids.len())
    } else {
        current.or(Some(0))
    };
    let Some(i) = idx.filter(|&i| i < ids.len()) else {
        if action == "thread.focus" {
            crate::view::find(s, "find.threads", tx);
        }
        return;
    };
    let id = ids[i].clone();
    if action == "thread.focus" || Motion::from_action(action).is_some() {
        s.sidebar.cursor = Some(id.clone());
        tx.focus_when_shown_and_reveal(format!("rail-thread-{id}"), true);
        if s.sidebar.visual {
            let org = &mut s.sidebar.org;
            let anchor = ids
                .iter()
                .position(|id| Some(id) == org.anchor.as_ref())
                .unwrap_or(i);
            org.selected = ids[anchor.min(i)..=anchor.max(i)].iter().cloned().collect();
        }
        return;
    }
    if action == "nav.visual" {
        // The bulk action strip appears above the list and changes its layout.
        // Keep the thread as the keyboard target in both directions.
        tx.focus_when_shown_and_reveal(format!("rail-thread-{id}"), true);
        s.sidebar.cursor = Some(id.clone());
        if !dismiss_selection(s) {
            s.sidebar.visual = true;
            s.sidebar.org.anchor = Some(id.clone());
            s.sidebar.org.selected.insert(id);
        }
        return;
    }
    if matches!(action, "nav.insert" | "nav.open") {
        dismiss_selection(s);
        s.open(&id, tx);
        return;
    }
    let selected = if s.sidebar.org.selected.is_empty() {
        vec![id]
    } else {
        ids.into_iter()
            .filter(|id| s.sidebar.org.selected.contains(id))
            .collect()
    };
    if selected.is_empty() {
        return;
    }
    let op = match action {
        "thread.pin" => organize::Action::Pin(true),
        "thread.unpin" => organize::Action::Pin(false),
        "thread.read" => organize::Action::Mark(true),
        "thread.snooze" => organize::Action::Snooze,
        "nav.copy" => {
            let titles = selected
                .iter()
                .filter_map(|id| s.sessions.iter().find(|r| &r.id == id))
                .map(|r| r.title.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            tx.copy(titles);
            cancel(s, tx);
            return;
        }
        _ => return,
    };
    s.sidebar.visual = false;
    organize::run(s, &selected, op, tx);
}

pub(crate) fn cancel(s: &mut State, tx: &mut Tx) -> bool {
    let visual = s.sidebar.visual;
    if !dismiss_selection(s) {
        return false;
    }
    if visual && let Some(id) = &s.sidebar.cursor {
        tx.focus_when_shown_and_reveal(format!("rail-thread-{id}"), true);
    }
    true
}
