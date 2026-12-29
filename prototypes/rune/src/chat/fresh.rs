//! `/clear` stages a fresh conversation in the same workspace for the next
//! submitted message while leaving the original history untouched.
use super::*;
use saturn_base::protocol::Session;

pub(super) fn can_branch(s: &State) -> bool {
    s.active().is_some_and(|row| {
        !row.archived
            && row.view == SessionView::Chat
            && row.driver.is_some()
            && row.parent_id.is_none()
            && row.access != Access::Readonly
    }) && handoff::main_chat(s).is_none()
}

pub(super) fn first_message<'a>(s: &State, thread: &'a Thread) -> Option<&'a str> {
    if s.sample || s.chat.fresh_capable.contains(&thread.machine) {
        thread.items.iter().find_map(|item| match item {
            Item::User { id, .. } => Some(id.as_str()),
            _ => None,
        })
    } else {
        match thread
            .items
            .iter()
            .find(|item| matches!(item, Item::User { .. } | Item::Assistant { .. }))
        {
            Some(Item::User { id, .. }) => Some(id.as_str()),
            _ => None,
        }
    }
}

pub(super) fn available(s: &State, thread: &Thread) -> bool {
    can_branch(s) && first_message(s, thread).is_some()
}

pub(super) fn banner(thread: &Thread, t: &Appearance) -> Option<El> {
    if !thread.fresh {
        return None;
    }
    let keep = button("chat-fresh-cancel", "Keep current chat", t).child(label(
        "Keep current chat",
        t.small_font,
        550.,
        if thread.sending { t.dim } else { t.accent },
    ));
    let keep = if thread.sending {
        keep.inert()
    } else {
        keep.on_press(|s: &mut State, tx: &mut Tx| {
            if !current(s).is_some_and(|t| t.sending) {
                current_mut(s).fresh = false;
                focus(tx);
            }
        })
    };
    Some(
        row()
            .key("chat-fresh")
            .role("status")
            .w_full()
            .center_y()
            .gap(10.)
            .px(12.)
            .py(8.)
            .radius(10.)
            .fill(c(t.selected))
            .child(
                label(
                    "Your next message starts a fresh chat in this workspace. The current thread stays available.",
                    t.small_font,
                    450.,
                    t.text,
                )
                .grow(1.)
                .shrink()
                .wrap(),
            )
            .child(keep),
    )
}

struct PendingFresh {
    source_id: String,
    source_project: String,
    machine: String,
    generation: u64,
    expected: ChatTarget,
    text: String,
    draft: String,
    revision: u64,
    plan: bool,
    attachments: Vec<attachments::Attachment>,
}

fn matches_target(row: &Session, project: &str, expected: &ChatTarget) -> bool {
    !row.archived
        && row.view == SessionView::Chat
        && row.project_id == project
        && row.cwd == expected.cwd
        && row.driver == expected.driver
        && row.agent == expected.agent
        && row.model == expected.model
        && row.effort == expected.effort
        && row.access == expected.access
}

fn complete(s: &mut State, pending: PendingFresh, created: Session, tx: &mut Tx) {
    let active = s.active.as_ref() == Some(&pending.source_id)
        && s.chat.generation == pending.generation
        && s.page.is_empty();
    if let Some(source) = s.chat.threads.get_mut(&pending.source_id) {
        source.sending = false;
        source.fresh = false;
        let unchanged = source.draft.content_revision() == pending.revision
            && conversation::compose(source) == pending.draft
            && attachments::same(&source.attachments, &pending.attachments);
        if unchanged {
            source.draft.replace_text("");
            source.citations.clear();
            source.attachments.clear();
            source.reattach = false;
            source.recalled = None;
            source.preview = false;
        }
    }
    if active {
        conversation::reset(s);
    }
    let next_id = created.id.clone();
    let next_expected = ChatTarget::from(&created);
    s.put_session(&pending.machine, created);
    let mut queue = VecDeque::new();
    queue.push_back(Queued {
        expected: Some(next_expected),
        text: pending.text,
        plan: pending.plan,
        attachments: pending.attachments,
    });
    s.chat.threads.insert(
        next_id.clone(),
        Thread {
            machine: pending.machine.clone(),
            ready: !active,
            queue,
            ..Thread::default()
        },
    );
    if active {
        s.open(&next_id, tx);
    } else {
        attachments::submit(s, &next_id);
        s.notice = Some("Started a fresh chat in the sidebar.".into());
    }
    tx.request_poll();
}

pub(super) fn submit(s: &mut State, text: String, draft: String, tx: &mut Tx) {
    let Some(row) = s.active().cloned() else {
        return;
    };
    let Some(thread) = current(s) else {
        return;
    };
    let Some(first) = first_message(s, thread).map(str::to_owned) else {
        current_mut(s).warning =
            Some("Finish this turn and its queue before starting fresh.".into());
        return;
    };
    if thread.busy || !thread.queue.is_empty() || !thread.approvals.is_empty() || !can_branch(s) {
        current_mut(s).warning =
            Some("Finish this turn and its queue before starting fresh.".into());
        return;
    }
    if thread
        .attachments
        .iter()
        .any(attachments::Attachment::is_image)
        && !models::supports_images(s)
    {
        current_mut(s).warning = Some("Choose a model with image support first.".into());
        return;
    }
    let title: String = visible_prompt(&text)
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .chars()
        .take(70)
        .collect();
    let title = if title.is_empty() {
        "New chat".to_owned()
    } else {
        title
    };
    let machine = s.machine(&row.id).to_owned();
    let expected = ChatTarget::from(&row);
    let native_fresh = s.sample || s.chat.fresh_capable.contains(&machine);
    let pending = PendingFresh {
        source_id: row.id.clone(),
        source_project: row.project_id.clone(),
        machine: machine.clone(),
        generation: s.chat.generation,
        expected: expected.clone(),
        text,
        draft,
        revision: thread.draft.content_revision(),
        plan: thread.plan,
        attachments: thread.attachments.clone(),
    };
    let params = if native_fresh {
        json!({
            "id": row.id,
            "message": first,
            "before": true,
            "fresh": {
                "expectedTarget": expected,
                "title": title,
            }
        })
    } else {
        json!({
            "id": row.id,
            "message": first,
            "before": true,
        })
    };
    s.chat.menu = None;
    let thread = current_mut(s);
    thread.sending = true;
    thread.warning = None;
    s.request(&machine, "chat.branch", params, move |s, result, tx| {
        if s.machine(&pending.source_id) != pending.machine {
            if let Some(source) = s.chat.threads.get_mut(&pending.source_id) {
                source.sending = false;
            }
            return;
        }
        let created = match result
            .and_then(|v| serde_json::from_value::<Session>(v).map_err(|e| e.to_string()))
        {
            Ok(session) => session,
            Err(error) => {
                if let Some(source) = s.chat.threads.get_mut(&pending.source_id) {
                    source.sending = false;
                    source.warning = Some(error);
                }
                return;
            }
        };
        if created.id == pending.source_id
            || !matches_target(&created, &pending.source_project, &pending.expected)
        {
            if let Some(source) = s.chat.threads.get_mut(&pending.source_id) {
                source.sending = false;
                source.warning = Some("The daemon returned an unexpected conversation.".into());
            }
            return;
        }
        if native_fresh {
            complete(s, pending, created, tx);
        } else {
            let host = pending.machine.clone();
            let id = created.id.clone();
            s.request(
                &host,
                "sessions.rename",
                json!({"id": id, "title": title}),
                move |s, renamed, tx| {
                    let session = renamed
                        .and_then(|v| serde_json::from_value::<Session>(v).map_err(|e| e.to_string()))
                        .ok()
                        .filter(|row| {
                            row.id == created.id
                                && matches_target(row, &pending.source_project, &pending.expected)
                        })
                        .unwrap_or(created);
                    complete(s, pending, session, tx);
                },
            );
            tx.request_poll();
        }
    });
    tx.request_poll();
}
