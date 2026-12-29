//! Touch-first workspace pages. Lists are paged in the view to keep the
//! number of live edit controls and accessibility nodes bounded.
use super::*;
use crate::tools::{Confirm, Kind, Screen, names, rows, text_field as field};
use serde_json::{Value, json};
mod forms;
mod review;
mod sessions;
mod usage;

fn card(t: Ink) -> El {
    col()
        .w_full()
        .radius(15.)
        .padding(14.)
        .gap(8.)
        .fill(t.panel)
}
fn title(value: impl Into<String>, t: Ink) -> El {
    label(value, 16., 640., t.text).wrap().wrap_anywhere()
}
fn muted(value: impl Into<String>, t: Ink) -> El {
    line(value, 14., t.muted).wrap_anywhere()
}
fn hint(value: impl Into<String>, t: Ink) -> El {
    label(value, 13., 600., t.accent).wrap().wrap_anywhere()
}
fn choices(id: &str) -> El {
    row()
        .key(id.to_owned())
        .w_full()
        .scroll_x()
        .gap(6.)
        .items_center()
}
fn date(ms: &Value) -> String {
    ms.as_i64()
        .and_then(chrono::DateTime::from_timestamp_millis)
        .map(|d| {
            d.with_timezone(&chrono::Local)
                .format("%d %b %Y · %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}
fn entry(
    key: &str,
    head: &str,
    description: &str,
    t: Ink,
    tap: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    press(key, head, t, tap)
        .w_full()
        .padding(13.)
        .gap(10.)
        .fill(t.panel)
        .child(
            col()
                .shrink()
                .min_w(0.)
                .grow(1.)
                .gap(5.)
                .child(title(head, t))
                .child(muted(description, t)),
        )
        .child(label("›", 24., 500., t.accent))
}
fn search(s: &State, t: Ink, placeholder: &str) -> El {
    text_input(&s.tools.query, TextStyle::new(16., 400.))
        .key("workspace-search")
        .label(placeholder.to_owned())
        .single_line()
        .placeholder(placeholder.to_owned(), t.muted)
        .color(t.text)
        .padding(12.)
        .w_full()
        .h(48.)
        .fill(t.panel)
        .radius(13.)
        .on_edit(|s: &mut State| &mut s.tools.query)
}
fn filter(s: &State, t: Ink, id: &'static str, options: Vec<(String, String)>) -> El {
    let mut list = choices(&format!("filters-{id}"));
    for (i, (value, label)) in options.into_iter().enumerate() {
        list = list.child(button(
            &format!("filter-{id}-{i}"),
            &label,
            t,
            s.tools.filter(id) == value,
            move |s, _| {
                s.tools.change_filter(id, &value);
            },
        ));
    }
    list
}
fn toggle(
    key: &str,
    label: &str,
    t: Ink,
    active: bool,
    action: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    press(key, label, t, action)
        .w_full()
        .fill(t.panel)
        .px(12.)
        .gap(8.)
        .child(title(label, t).shrink())
        .child(flex())
        .child(hint(if active { "On" } else { "Off" }, t))
}
fn more(s: &State, t: Ink, count: usize, base: El) -> El {
    if count == 0 {
        return if s.tools.job.is_some() {
            base
        } else {
            base.child(muted("No matching entries.", t))
        };
    }
    if count <= s.tools.limit {
        return base;
    }
    base.child(button("workspace-more", "Show more", t, false, |s, _| {
        s.tools.limit += 40
    }))
}
fn menu(s: &State, t: Ink, mut view: El) -> El {
    let Some(machine) = s.machine.as_ref() else {
        return view;
    };
    let direct = machine.environment.is_none();
    view = view.child(hint(s.label(machine), t));
    if let Some(target) = s.active().filter(|target| &target.machine == machine) {
        let enabled = s
            .current()
            .and_then(|m| m.chats.get(&target.session))
            .is_some_and(|chat| chat.suggestions);
        let mut actions = card(t).child(title("This conversation", t)).child(toggle(
            "chat-suggestions",
            "Suggest the next message",
            t,
            enabled,
            move |s, _| s.tools.confirm = Some(Confirm::Suggestions(!enabled)),
        ));
        if direct {
            actions = actions.child(button("chat-settle", "Settle thread", t, false, |s, _| {
                s.tools.confirm = Some(Confirm::Settle)
            }));
        }
        view = view.child(actions);
    }
    for (screen, key, description, show) in [
        (
            Screen::Threads,
            "threads",
            "Search conversations and open agent terminals as chats",
            true,
        ),
        (
            Screen::Tasks,
            "tasks",
            "Projects, board, priorities and dependencies",
            true,
        ),
        (
            Screen::Issues,
            "issues",
            "Team board, comments and activity on the paired Hub",
            true,
        ),
        (
            Screen::Reviews,
            "reviews",
            "Review pull requests, patches and commits",
            true,
        ),
        (
            Screen::Bots,
            "bots",
            "Run bots and manage schedules",
            direct,
        ),
        (
            Screen::Usage,
            "usage",
            "Plan limits, tokens and cost by model",
            true,
        ),
        (
            Screen::Settled,
            "settled",
            "Find threads and continue from a summary",
            direct,
        ),
        (
            Screen::History,
            "history",
            "Read conversations saved by the Hub",
            !direct,
        ),
        (
            Screen::Settings,
            "settings",
            "Display, notifications and updates",
            true,
        ),
    ] {
        if show {
            view = view.child(entry(
                &format!("go-{key}"),
                screen.title(),
                description,
                t,
                move |s, tx| {
                    tx.blur();
                    s.navigate(screen);
                },
            ));
        }
    }
    view
}

fn confirm(s: &State, action: &Confirm, t: Ink) -> El {
    let (heading, description) = match action {
        Confirm::Discard => (
            "Discard changes?".into(),
            "Edits in this form will be lost.",
        ),
        Confirm::RemoveBot => (
            "Delete this bot?".into(),
            "Its schedule will stop. Existing conversations remain.",
        ),
        Confirm::SaveOrchestrator => (
            "Save this orchestrator?".into(),
            "It can read conversations across this machine and its linked Hub environments. It can ask to start and control agents.",
        ),
        Confirm::Run => (
            "Start this bot?".into(),
            "The selected agent will run the task on this machine and use its plan.",
        ),
        Confirm::Comment => (
            "Post this comment?".into(),
            "The comment will be visible to members of this shared workspace.",
        ),
        Confirm::Exclude(true) => (
            "Delete the Hub copy?".into(),
            "The original stays on its machine. This session will be excluded from future backups.",
        ),
        Confirm::Exclude(false) => (
            "Resume saving this chat?".into(),
            "The Hub can copy this conversation again when the machine reconnects.",
        ),
        Confirm::Approve(head) => (
            format!("Approve {}?", head.chars().take(12).collect::<String>()),
            "Saturn will recheck the commit and submit your review to the forge.",
        ),
        Confirm::Reviewer { login, request, .. } => (
            format!(
                "{} {login}?",
                if *request {
                    "Request review from"
                } else {
                    "Remove reviewer"
                }
            ),
            "This changes the list of reviewers on the pull request.",
        ),
        Confirm::Settle => (
            "Settle this conversation?".into(),
            "This closes the active session and removes temporary files, including its snapshots. Save anything you need first.",
        ),
        Confirm::View(_) => (
            "Switch to chat?".into(),
            "This switches the session from the command line to a chat. You can switch back on the desktop.",
        ),
        Confirm::Suggestions(true) => (
            "Enable suggestions?".into(),
            "The agent may use additional quota to suggest a next message. You choose whether to send it.",
        ),
        Confirm::Suggestions(false) => (
            "Disable suggestions?".into(),
            "Your agent will stop suggesting new messages for this conversation.",
        ),
    };
    let mut panel = card(t)
        .child(title(heading, t))
        .child(muted(description, t));
    if let Some(machine) = s.tools_route() {
        panel = panel.child(hint(s.label(&machine), t));
    }
    panel
        .child(button("tool-confirm", "Confirm", t, true, |s, _| {
            s.confirm_tool()
        }))
        .child(button("tool-cancel", "Cancel", t, false, |s, _| {
            s.tools.confirm = None
        }))
}

pub fn render(s: &State, t: Ink, width: f32) -> El {
    let state = &s.tools;
    let mut bar = header(state.screen.title(), t);
    if state.job.is_none()
        && state.confirm.is_none()
        && state.form.is_none()
        && !matches!(
            state.screen,
            Screen::Menu | Screen::Settings | Screen::Threads
        )
    {
        bar = bar
            .child(flex())
            .child(button("workspace-reload", "Refresh", t, false, |s, _| {
                s.reload_tools(true)
            }));
    }
    let mut root = surface().w_full().child(bar).child(rule(t));
    if state.job.is_some() {
        root = root.child(
            muted(
                if state.mutating {
                    "Waiting for confirmation…"
                } else {
                    "Loading…"
                },
                t,
            )
            .px(14.)
            .py(7.),
        );
    } else if !s.route_ready() {
        root = root
            .child(line("Offline · Reconnect to load or save changes.", 14., t.amber).padding(10.));
    }
    if let Some(e) = &state.error {
        root = root.child(line(e, 14., t.red).padding(10.));
    }
    if let Some(message) = &state.message {
        root = root.child(hint(message, t).padding(10.));
    }
    let id = if state.confirm.is_some() {
        "confirmation".into()
    } else if state.mutating {
        "saving".into()
    } else if let Some(form) = &state.form {
        format!("edit-{:?}", form.kind)
    } else {
        format!("{:?}", state.screen)
    };
    let view = scroll(&format!("workspace-{id}")).gap(10.).padding(14.);
    let body = if let Some(action) = &state.confirm {
        view.child(confirm(s, action, t))
    } else if state.mutating {
        view.child(muted("Keep this page open until the machine responds.", t))
    } else if let Some(form) = &state.form {
        forms::editor(s, t, view, form)
    } else {
        match state.screen {
            Screen::Menu => menu(s, t, view),
            Screen::Tasks | Screen::Issues => forms::board(s, t, view, width),
            Screen::Bots => forms::bots(s, t, view),
            Screen::Reviews => review::list(s, t, view),
            Screen::Pull => review::detail(s, t, view),
            Screen::Usage => usage::report(s, t, view),
            Screen::Settled | Screen::History | Screen::Replay | Screen::Threads => {
                sessions::list(s, t, view)
            }
            Screen::Settings => sessions::settings(s, t, view),
        }
    };
    root.child(body)
}
