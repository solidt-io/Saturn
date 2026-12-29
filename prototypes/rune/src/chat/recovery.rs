//! Restore text into an idle composer. Recovery never sends or queues a turn.
use super::*;
use crate::view::drafts::{self, Target};

pub(crate) fn has_draft(s: &State, row: &saturn_base::protocol::Session) -> bool {
    if let Some(thread) = s.chat.threads.get(&row.id).filter(|r| r.recovery.is_some()) {
        !thread.draft.text.trim().is_empty()
            || !thread.citations.is_empty()
            || !thread.attachments.is_empty()
            || !thread.queue.is_empty()
    } else {
        drafts::has_chat(s, row)
    }
}

pub(crate) fn recovery_text(s: &State) -> Option<(&Target, &str, bool, conversation::Pending<'_>)> {
    let thread = current(s)?;
    Some((
        thread.recovery.as_ref()?,
        &thread.draft.text,
        thread.reattach || !thread.attachments.is_empty(),
        conversation::save(thread),
    ))
}

pub(super) fn load(s: &mut State) {
    let Some(row) = s.active().filter(|r| r.view == SessionView::Chat) else {
        return;
    };
    let Some(key) = Target::chat(s, row) else {
        return;
    };
    let id = row.id.clone();
    let machine = s.machine(&id).to_owned();
    if s.chat
        .threads
        .get(&id)
        .is_some_and(|t| t.recovery.as_ref() == Some(&key) && t.machine == machine)
    {
        return;
    }
    let saved = drafts::recover(s, &key).map(|d| (d.text.clone(), d.reattach, d.citations.clone()));
    let thread = s.chat.threads.entry(id).or_default();
    if thread.recovery.is_some() || thread.machine != machine {
        // Never carry private composer contents, files or queued turns
        // through a reused session ID.
        *thread = Thread {
            machine,
            ..Default::default()
        };
    }
    thread.recovery = Some(key);
    if thread.draft.text.is_empty()
        && thread.citations.is_empty()
        && let Some((text, reattach, citations)) = saved
    {
        thread.draft.replace_text(&text);
        thread.reattach = reattach;
        thread.citations=conversation::restore(citations);
    }
}

pub(crate) fn recover_profile(s: &mut State) {
    conversation::reset(s);
    for thread in s.chat.threads.values_mut() {
        thread.draft.clear();
        thread.citations.clear();
        thread.recalled = None;
        thread.attachments.clear();
        thread.reattach = false;
        thread.recovery = None;
    }
    load(s);
}
