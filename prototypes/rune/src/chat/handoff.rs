//! Side-chat handoff reviews a frozen snapshot of user and assistant messages
//! and appends only the chosen excerpts to the main chat's draft without sending.
use super::*;
use saturn_base::protocol::Session;

const DEFAULT_TASK: &str = "Implement the approach discussed in the side chat.";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    User,
    Assistant,
}

#[derive(Clone)]
struct Excerpt {
    role: Role,
    text: String,
}

pub(super) struct Review {
    root: String,
    root_created: i64,
    root_title: String,
    source: String,
    source_created: i64,
    source_title: String,
    source_branch: Option<String>,
    machine: String,
    generation: u64,
    task: TextEdit,
    messages: Vec<Excerpt>,
    checked: Vec<bool>,
    command: Option<String>,
}

pub(super) fn main_chat(s: &State) -> Option<&Session> {
    let row = s.active()?;
    if row.archived || row.view != SessionView::Chat {
        return None;
    }
    let root = crate::view::owner_of(s, row)?;
    s.sessions.iter().find(|r| {
        r.id == root
            && !r.archived
            && r.view == SessionView::Chat
            && s.machine(&r.id) == s.machine(&row.id)
    })
}

pub(super) fn has_messages(thread: &Thread) -> bool {
    !excerpts(&thread.items).is_empty()
}

pub(super) fn command(text: &str) -> Option<&str> {
    let trimmed = text.trim();
    let rest = trimmed.strip_prefix('/').unwrap_or(trimmed);
    let tail = rest
        .get(..7)
        .filter(|head| head.eq_ignore_ascii_case("handoff"))
        .map(|_| &rest[7..])?;
    if tail.is_empty() {
        return Some("");
    }
    let first = tail.chars().next()?;
    if !first.is_whitespace() && first != ':' {
        return None;
    }
    Some(tail.trim_start_matches(|c: char| c.is_whitespace() || c == ':'))
}

fn excerpts(items: &[Item]) -> Vec<Excerpt> {
    items
        .iter()
        .filter_map(|item| {
            let (role, text) = match item {
                Item::User { text, .. } => (Role::User, visible_prompt(text)),
                Item::Assistant { text, .. } => (Role::Assistant, links::strip(text)),
                _ => return None,
            };
            (!text.trim().is_empty()).then(|| Excerpt {
                role,
                text: text.to_owned(),
            })
        })
        .collect()
}

fn format_handoff(task: &str, messages: &[&Excerpt], branch: Option<&str>) -> String {
    let context = messages
        .iter()
        .map(|m| {
            let who = match m.role {
                Role::User => "User",
                Role::Assistant => "Assistant",
            };
            format!("{who}: {}", m.text)
        })
        .collect::<Vec<_>>()
        .join("\n\n");
    let quoted = context
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .split('\n')
        .map(|line| format!("> {line}"))
        .collect::<Vec<_>>()
        .join("\n");
    let heading = match branch.filter(|b| !b.is_empty()) {
        Some(branch) => format!("Selected side chat messages (branch {branch}) for context only:"),
        None => "Selected side chat messages for context only:".to_owned(),
    };
    format!("{}\n\n{heading}\n\n{quoted}", task.trim())
}

pub(super) fn open(s: &mut State, raw_command: Option<String>, tx: &mut Tx) {
    s.chat.menu = None;
    prompt::close_menu(s);
    if visible(s) {
        return;
    }
    let Some(root) = main_chat(s).cloned() else {
        return;
    };
    let Some(source) = s.active().cloned() else {
        return;
    };
    let Some(thread) = current(s) else {
        return;
    };
    if !thread.ready {
        current_mut(s).warning = Some("Wait for a text message before handing off.".into());
        return;
    }
    let messages = excerpts(&thread.items);
    if messages.is_empty() {
        current_mut(s).warning = Some("Wait for a text message before handing off.".into());
        return;
    }
    let last = messages
        .iter()
        .rposition(|m| m.role == Role::User)
        .unwrap_or(0);
    let checked = (0..messages.len()).map(|i| i >= last).collect();
    let instruction = raw_command
        .as_deref()
        .and_then(command)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .unwrap_or(DEFAULT_TASK);
    let mut task = TextEdit::new(instruction);
    task.set_selection(task.text.len(), task.text.len());
    s.chat.handoff = Some(Review {
        root: root.id,
        root_created: root.created_at,
        root_title: root.title,
        source: source.id.clone(),
        source_created: source.created_at,
        source_title: source.title,
        source_branch: source.branch,
        machine: s.machine(&source.id).to_owned(),
        generation: s.chat.generation,
        task,
        messages,
        checked,
        command: raw_command,
    });
    tx.focus_when_shown("handoff-task", false);
}

pub(crate) fn visible(s: &State) -> bool {
    s.chat.handoff.is_some()
}

fn ready(s: &State, r: &Review) -> bool {
    if !s.page.is_empty()
        || s.chat.generation != r.generation
        || s.workspace_session().map(|row| row.id.as_str()) != Some(r.root.as_str())
        || s.active.as_deref() != Some(r.source.as_str())
        || s.machine(&r.source) != r.machine
        || s.machine(&r.root) != r.machine
    {
        return false;
    }
    let Some(source) = s.sessions.iter().find(|row| {
        row.id == r.source
            && row.created_at == r.source_created
            && !row.archived
            && row.view == SessionView::Chat
    }) else {
        return false;
    };
    let Some(root) = s.sessions.iter().find(|row| {
        row.id == r.root
            && row.created_at == r.root_created
            && !row.archived
            && row.view == SessionView::Chat
    }) else {
        return false;
    };
    crate::view::owner_of(s, source).as_deref() == Some(root.id.as_str())
}

fn cancel(s: &mut State, tx: &mut Tx) {
    s.chat.handoff = None;
    focus(tx);
}

fn accept(s: &mut State, tx: &mut Tx) {
    let Some(review) = s.chat.handoff.as_ref() else {
        return;
    };
    if !ready(s, review)
        || review.task.text.trim().is_empty()
        || !review.checked.iter().any(|&on| on)
    {
        return;
    }
    let review = s.chat.handoff.take().unwrap();
    let selected: Vec<&Excerpt> = review
        .messages
        .iter()
        .zip(&review.checked)
        .filter_map(|(m, &on)| on.then_some(m))
        .collect();
    let draft = format_handoff(
        &review.task.text,
        &selected,
        review.source_branch.as_deref(),
    );
    if let Some(cmd) = review.command
        && let Some(source) = s.chat.threads.get_mut(&review.source)
        && source.draft.text == cmd
    {
        source.draft.replace_text("");
        source.recalled = None;
        source.preview = false;
    }
    if !crate::view::focus_member(s, &review.root, tx) {
        s.error = Some("Reopen the main chat before handing off.".into());
        return;
    }
    if s.active.as_deref() == Some(review.root.as_str())
        && let Some(thread) = s.chat.threads.get_mut(&review.root)
    {
        thread.preview = false;
        let existing = thread.draft.text.clone();
        let next = if existing.trim().is_empty() {
            draft
        } else {
            format!("{existing}\n\n{draft}")
        };
        thread.draft.replace_text_recorded(next);
        focus(tx);
    }
}

pub(crate) fn modal(s: &State, cx: &Cx<State>) -> Option<El> {
    let review = s.chat.handoff.as_ref()?;
    let t = &s.theme;
    let is_ready = ready(s, review);
    let selected_count = review.checked.iter().filter(|&&on| on).count();
    let all_selected = selected_count == review.messages.len();
    let can_accept = is_ready && !review.task.text.trim().is_empty() && selected_count > 0;
    let mut list = col().w_full().gap(6.);
    for (i, message) in review.messages.iter().enumerate() {
        let on = review.checked[i];
        let who = match message.role {
            Role::User => "You",
            Role::Assistant => "Assistant",
        };
        let check = row()
            .size(16., 16.)
            .radius(4.)
            .center()
            .fill(c(if on { t.accent } else { t.code }))
            .border(1., c(if on { t.accent } else { t.border }));
        let check = if on {
            check.child(icon("check", 11., 0xffffff))
        } else {
            check
        };
        list = list.child(
            row()
                .key(format!("handoff-item-{i}"))
                .role("checkbox")
                .checked(on)
                .label(format!("{who}: {}", message.text))
                .focusable(true)
                .w_full()
                .gap(10.)
                .px(10.)
                .py(8.)
                .radius(8.)
                .fill(c(if on { t.selected } else { t.code }))
                .hover(c(t.hover))
                .child(check)
                .child(
                    col()
                        .min_w(0.)
                        .grow(1.)
                        .gap(2.)
                        .child(label(who, 12., 600., t.text))
                        .child(label(&message.text, 12., 430., t.muted).wrap()),
                )
                .on_press(move |s: &mut State| {
                    if let Some(r) = s.chat.handoff.as_mut()
                        && let Some(slot) = r.checked.get_mut(i)
                    {
                        *slot = !*slot;
                    }
                }),
        );
    }
    let mut body = col()
        .key("handoff-review")
        .role("dialog")
        .label("Handoff to main chat")
        .modal_tx(true, cancel)
        .w(540.)
        .max_w_frac(0.94)
        .max_h((cx.window_height() - 36.).max(240.))
        .scroll(ScrollSpec::default())
        .padding(18.)
        .gap(12.)
        .radius(12.)
        .fill(c(t.elevated))
        .border(1., c(t.border))
        .child(
            col()
                .w_full()
                .gap(3.)
                .child(label("Handoff to main chat", 17., 600., t.text))
                .child(
                    label(
                        format!("{} → {}", review.source_title, review.root_title),
                        12.,
                        430.,
                        t.muted,
                    )
                    .truncate(),
                ),
        )
        .child(
            col()
                .w_full()
                .gap(6.)
                .child(label("What should the main chat do?", 13., 550., t.text))
                .child(
                    text_input(&review.task, TextStyle::new(t.chat_font, 400.))
                        .key("handoff-task")
                        .label("What should the main chat do?")
                        .w_full()
                        .min_h(64.)
                        .wrap_anywhere()
                        .padding(9.)
                        .radius(8.)
                        .fill(c(t.code))
                        .border(1., c(t.border))
                        .color(c(t.text))
                        .return_inserts_newline(true)
                        .on_edit_opt(|s: &mut State| Some(&mut s.chat.handoff.as_mut()?.task)),
                ),
        )
        .child(
            row()
                .w_full()
                .center_y()
                .child(
                    label(
                        format!("Messages to include · {selected_count}"),
                        13.,
                        600.,
                        t.text,
                    )
                    .grow(1.),
                )
                .child(
                    button(
                        "handoff-toggle-all",
                        if all_selected {
                            "Clear selection"
                        } else {
                            "Select all"
                        },
                        t,
                    )
                    .child(label(
                        if all_selected {
                            "Clear selection"
                        } else {
                            "Select all"
                        },
                        12.,
                        520.,
                        t.accent,
                    ))
                    .on_press(|s: &mut State| {
                        if let Some(r) = s.chat.handoff.as_mut() {
                            let next = !r.checked.iter().all(|&on| on);
                            r.checked.fill(next);
                        }
                    }),
                ),
        )
        .child(
            col()
                .key("handoff-list")
                .w_full()
                .max_h(220.)
                .scroll(ScrollSpec { stick_bottom: true })
                .child(list),
        )
        .child(
            label(
                "Only selected text is added to the draft. Handoff does not copy files, tool output or code changes.",
                12.,
                430.,
                t.muted,
            )
            .wrap(),
        );
    if !is_ready {
        body = body.child(
            label(
                "Reopen the main chat before handing off.",
                12.,
                500.,
                t.error,
            )
            .wrap(),
        );
    }
    let accept_btn = button("handoff-accept", "Add to main draft", t)
        .fill(c(if can_accept { t.selected } else { t.code }))
        .child(label(
            "Add to main draft",
            13.,
            560.,
            if can_accept { t.text } else { t.dim },
        ));
    let accept_btn = if can_accept {
        accept_btn.on_press(accept)
    } else {
        accept_btn.inert()
    };
    body = body.child(
        row()
            .w_full()
            .center_y()
            .gap(8.)
            .child(spring())
            .child(
                button("handoff-cancel", "Cancel", t)
                    .child(label("Cancel", 13., 500., t.text))
                    .on_press(cancel),
            )
            .child(accept_btn),
    );
    Some(
        col()
            .pin(Some(0.), Some(0.), Some(0.), Some(0.))
            .center()
            .fill(c(0x000000).alpha(0.54))
            .child(body),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_handoff_command_variants() {
        assert_eq!(command("/handoff"), Some(""));
        assert_eq!(command("handoff"), Some(""));
        assert_eq!(command("  /HANDOFF:  Ship it "), Some("Ship it"));
        assert_eq!(command("/handoff Implement the chosen theme"), Some("Implement the chosen theme"));
        assert_eq!(command("/handoff\nline 2"), Some("line 2"));
        assert_eq!(command("handoffs"), None);
        assert_eq!(command("please handoff"), None);
    }

    #[test]
    fn formats_only_selected_excerpts_with_safe_quoting() {
        let items = [
            Excerpt { role: Role::Assistant, text: "line 1\r\nline 2".into() },
        ];
        let text = format_handoff("  Apply changes  ", &[&items[0]], Some("feat/ui"));
        assert_eq!(
            text,
            "Apply changes\n\nSelected side chat messages (branch feat/ui) for context only:\n\n> Assistant: line 1\n> line 2"
        );
    }
}
