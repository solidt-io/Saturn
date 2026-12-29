//! Keyboard selections reference only the user-visible messages of this chat.
//! Never reuse a hidden skill prefix, tool result or internal reasoning as a quote.
use super::*;
use crate::commands::Motion;

pub(crate) fn popup(s: &State) -> bool {
    s.chat.menu.is_some()
}

pub(crate) fn selected(s: &State) -> Option<usize> {
    (s.page.is_empty() && !s.ui.home && s.chat.range.cursor.is_some())
        .then_some(s.chat.range.marked.len())
}

pub(crate) fn clear(s: &mut State) -> bool {
    let had = s.chat.range.cursor.is_some();
    s.chat.range = Default::default();
    had
}

fn text(item: &Item) -> Option<&str> {
    match item {
        Item::User { text, .. } => Some(visible_prompt(text)),
        Item::Assistant { text, .. } => Some(text.as_str()),
        _ => None,
    }
    .filter(|s| !s.trim().is_empty())
}

pub(crate) fn run(s: &mut State, action: &str, tx: &mut Tx) {
    if !conversation::available(s) {
        s.notice = Some("Open a conversation first.".into());
        return;
    }
    if action == "nav.search" {
        s.dispatch("chat.find", tx);
        return;
    }
    if matches!(action, "nav.insert" | "nav.open") {
        clear(s);
        s.dispatch("focus_input", tx);
        return;
    }
    if s.ui.home || !s.page.is_empty() {
        s.dispatch("focus_input", tx);
    }
    let Some(thread) = current(s) else {
        return;
    };
    if action == "chat.approval" {
        if let Some(first) = thread.approvals.first() {
            let row = format!("chat-approval-{}", first.id);
            tx.scroll_key_to(row, 24.);
            // Focusing an approval never accepts it. Start on Deny for
            // permission prompts, or on the first answer for a question.
            let target = match first.questions.first() {
                None => format!("chat-decide-{}-deny", first.id),
                Some(q) if q.options.is_empty() => format!("chat-answer-{}-{}", first.id, q.id),
                Some(q) => format!("chat-option-{}-{}-0", first.id, q.id),
            };
            tx.focus_when_shown_and_reveal(target, true);
        } else {
            s.notice = Some("No pending approval in this conversation.".into());
        }
        return;
    }
    let messages = timeline::messages(s, thread)
        .filter(|item| text(item).is_some())
        .collect::<Vec<_>>();
    let ids = messages.iter().map(|item| item.id()).collect::<Vec<_>>();
    let cursor = s
        .chat
        .range
        .cursor
        .as_deref()
        .and_then(|id| ids.iter().position(|k| *k == id));
    let index = match Motion::from_action(action) {
        Some(motion) => motion.index(cursor, ids.len()),
        None => cursor.or_else(|| ids.len().checked_sub(1)),
    };
    let Some(i) = index else {
        return;
    };
    if matches!(action, "nav.copy" | "chat.quote") {
        let selection = &s.chat.range;
        let result = messages
            .iter()
            .filter(|m| {
                if selection.visual() {
                    selection.marked.contains(m.id())
                } else {
                    m.id() == ids[i]
                }
            })
            .filter_map(|m| text(m))
            .collect::<Vec<_>>()
            .join("\n\n");
        if result.is_empty() {
            return;
        }
        clear(s);
        if action == "nav.copy" {
            tx.copy(result);
        } else {
            let quoted = result
                .lines()
                .map(|line| format!("> {line}\n"))
                .collect::<String>();
            append_draft(s, &quoted, tx);
        }
        return;
    }
    let mut selection = s.chat.range.clone();
    if action == "nav.visual" {
        selection.toggle(ids[i]);
    } else {
        selection.move_to(&ids, i);
    }
    s.chat.range = selection;
    tx.blur();
    if let Some(id) = s.chat.range.cursor.as_deref()
        && let Some(row) = current(s).and_then(|thread| timeline::row_for(s, thread, id))
    {
        tx.release_stick_bottom(LOG);
        tx.scroll_key_to(row, 24.);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copied_and_quoted_text_omits_daemon_context_and_reasoning() {
        let draft = Item::User {
            id: "a".into(),
            images: None,
            text: format!(
                "{}Process the refund.\n\n--- Linked Saturn threads (context only) ---\nPrivate notes",
                saturn_base::protocol::PLAN_INSTRUCTION
            ),
        };
        assert_eq!(text(&draft), Some("Process the refund."));
        assert_eq!(
            text(&Item::Reasoning {
                id: "b".into(),
                text: "Private notes".into()
            }),
            None
        );
        assert_eq!(
            text(&Item::Assistant {
                id: "c".into(),
                text: " \n ".into()
            }),
            None
        );
        assert_eq!(
            text(&Item::Assistant {
                id: "d".into(),
                text: "All done".into()
            }),
            Some("All done")
        );
    }
}
