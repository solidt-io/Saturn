//! Resolve stored tab relationships against the current window's sessions.
//! A side tab belongs to one project and machine, even after reconnecting.
use super::*;

fn matches(s: &State, anchor: &Session, child: &Session) -> bool {
    anchor.id != child.id
        && !anchor.archived
        && !child.archived
        && anchor.project_id == child.project_id
        && s.machine(&anchor.id) == s.machine(&child.id)
}

fn includes(layout: &Layout, key: &str) -> bool {
    layout.panes.iter().chain(&layout.hidden).any(|p| p == key)
}

fn supported(s: &State) -> bool {
    s.root.has_slot(Slot::Chat) && s.root.has_slot(Slot::Editor)
}

pub(crate) fn owner_of(s: &State, child: &Session) -> Option<String> {
    if child.archived || matches!(child.id.as_str(), MAIN | EDITOR) {
        return None;
    }
    if includes(&s.ui.panes, &child.id)
        && let Some(anchor) = s.workspace_session()
        && matches(s, anchor, child)
        && supported(s)
    {
        return Some(anchor.id.clone());
    }
    let machine = s.machine(&child.id);
    s.ui.book.owners(machine, &child.id).find(|root| {
        // The live layout wins over the previous frame on detach.
        s.ui.root_session.as_ref() != Some(root)
            && supported(s)
            && s.sessions
                .iter()
                .any(|r| r.id == *root && matches(s, r, child))
    })
}

/// Hidden tabs still own their chat, activity and outstanding approvals.
pub(crate) fn members<'a>(s: &'a State, anchor: &Session) -> Vec<&'a Session> {
    let saved;
    let layout = if s.ui.root_session.as_ref() == Some(&anchor.id) {
        &s.ui.panes
    } else {
        let Some(panes) = s.ui.book.saved_tabs(s.machine(&anchor.id), &anchor.id) else {
            return vec![];
        };
        saved = panes;
        &saved
    };
    if !supported(s) {
        return vec![];
    }
    let mut group = Vec::new();
    for key in layout.panes.iter().chain(&layout.hidden) {
        if matches!(key.as_str(), MAIN | EDITOR) || key.starts_with("plugin:") {
            continue;
        }
        if let Some(child) = s
            .sessions
            .iter()
            .find(|r| r.id == *key && matches(s, anchor, r))
            && owner_of(s, child).as_ref() == Some(&anchor.id)
            && !group.iter().any(|item: &&Session| item.id == child.id)
        {
            group.push(child);
        }
    }
    group
}

/// A palette/search hit may be a hidden tab or belong to an inactive window
/// layout. Reveal it without turning the tab into a new workspace root.
pub(crate) fn reveal_member(s: &mut State, id: &str, tx: &mut Tx) -> bool {
    let Some(owner) = s
        .sessions
        .iter()
        .find(|r| r.id == id)
        .and_then(|r| owner_of(s, r))
    else {
        return false;
    };
    let chat = s.chat_pane(id);
    if components::disabled(s, if chat { "chat" } else { "terminal" }) {
        return false;
    }
    if s.ui.root_session.as_ref() != Some(&owner) {
        record(s);
        s.active = Some(owner.clone());
        restore(s, false);
    }
    if !s.ui.panes.panes.iter().any(|key| key == id) {
        s.ui.place(id, None);
    }
    if !s.ui.panes.panes.iter().any(|key| key == id) {
        s.notice = Some("Close a tab before restoring this thread.".into());
        s.reopen(tx);
        return true;
    }
    s.ui.focus(id);
    s.active = Some(if chat { id.to_owned() } else { owner });
    s.reopen(tx);
    if chat {
        chat::focus(tx);
    } else {
        terminal::focus_id(s, id, tx);
    }
    true
}
