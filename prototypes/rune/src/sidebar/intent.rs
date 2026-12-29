//! Delayed keyboard hints and a single hover card. Hover may request stored
//! token counts, never chat.get, which can launch an agent on a live daemon.
use super::*;
use rune_ui::Mods;
use std::time::Duration;

#[derive(Default)]
pub(super) struct Intent {
    pending: Option<Pending>,
    next: u64,
    modifier: Mods,
    due: Option<f64>,
    hints: HashMap<String, String>,
}

struct Pending {
    id: String,
    identity: String,
    ticket: u64,
    show: f64,
    visible: bool,
    tokens: Option<String>,
}

pub(crate) fn dismiss(s: &mut State) {
    let h = &mut s.sidebar.intent;
    h.pending = None;
    h.hints.clear();
    h.due = None;
}

fn blocked(s: &State) -> bool {
    s.sidebar.menu.is_some() || crate::view::overlay_open(s) || s.page == "tasks"
}

fn enter(s: &mut State, id: &str, inside: bool, tx: &mut Tx) {
    if !inside {
        if s.sidebar
            .intent
            .pending
            .as_ref()
            .is_some_and(|p| p.id == id)
        {
            s.sidebar.intent.pending = None;
        }
        return;
    }
    if blocked(s) {
        return;
    }
    let Some(row) = organize::find(s, id) else {
        return;
    };
    let identity = organize::key(s, row);
    let machine = s.machine(id).to_owned();
    let read = !s.sample
        && row.view == SessionView::Chat
        && !row.archived
        && !s.sidebar.org.busy.contains(id)
        && s.machines.iter().any(|m| m.key == machine && m.online);
    let h = &mut s.sidebar.intent;
    h.next = h.next.wrapping_add(1);
    let ticket = h.next;
    h.pending = Some(Pending {
        id: id.into(),
        identity,
        ticket,
        show: tx.clock() + 0.40,
        visible: false,
        tokens: None,
    });
    tx.wake_after(Duration::from_millis(405));
    if read {
        s.request(
            &machine,
            "chat.context",
            json!({"id":id}),
            move |s, r, _| {
                let Some(p) = s
                    .sidebar
                    .intent
                    .pending
                    .as_mut()
                    .filter(|p| p.ticket == ticket)
                else {
                    return;
                };
                let Ok(stats) = r else {
                    return;
                };
                if let Some(used) = stats["used"].as_u64() {
                    p.tokens = Some(
                        if let Some(limit) = stats["limit"].as_u64().filter(|n| *n > 0) {
                            format!("{used} / {limit} tokens")
                        } else {
                            format!("{used} tokens")
                        },
                    );
                }
            },
        );
    }
}

pub(super) fn card(s: &State, row: &Session, card: El) -> El {
    let id = row.id.clone();
    let focused = id.clone();
    let card = card
        .on_hover_change(move |s: &mut State, inside, tx| enter(s, &id, inside, tx))
        .hover_delays(Duration::from_millis(150), Duration::ZERO)
        .on_focus_change(move |s: &mut State, on, tx| {
            if !on || tx.focus_visible() {
                enter(s, &focused, on, tx);
            }
        });
    hint(s, &format!("rail-thread-{}", row.id), card)
}

pub(super) fn hint(s: &State, key: &str, node: El) -> El {
    let Some(text) = s.sidebar.intent.hints.get(key) else {
        return node;
    };
    let t = &s.theme;
    node.child(
        el().key(format!("rail-hint-{key}"))
            .label(text)
            .inert()
            .pin(None, Some(3.), Some(3.), None)
            .h(21.)
            .min_w(21.)
            .px(5.)
            .center()
            .radius(5.)
            .fill(c(t.selected))
            .border(1., c(t.ink))
            .child(label(text, 12., 600., t.text)),
    )
}

fn shortcut(hint: &str, mods: Mods) -> Option<&str> {
    let (keys, caption) = hint.rsplit_once('+')?;
    if caption.is_empty() || caption.contains(' ') {
        return None;
    }
    let mut matched = Mods::default();
    for key in keys.split('+') {
        match key.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => matched.ctrl = true,
            "cmd" | "meta" | "super" | "command" => matched.logo = true,
            "shift" => matched.shift = true,
            "alt" | "option" => matched.alt = true,
            "mod" => {
                if cfg!(target_os = "macos") {
                    matched.logo = true;
                } else {
                    matched.ctrl = true;
                }
            }
            _ => return None,
        }
    }
    (mods.ctrl == matched.ctrl
        && mods.alt == matched.alt
        && mods.shift == matched.shift
        && mods.logo == matched.logo)
        .then_some(caption)
}

fn targets(s: &State) -> Vec<String> {
    let mut keys = vec![];
    if !s.sidebar.saved.folded.contains("drafts") {
        keys.extend(
            rows::draft_entries(s)
                .iter()
                .enumerate()
                .map(|(i, _)| format!("rail-draft-open-{i}")),
        );
    }
    keys.extend(visible(s).into_iter().map(|id| format!("rail-thread-{id}")));
    keys
}

pub(super) fn tick(s: &mut State, tx: &mut Tx) -> bool {
    let mods = tx.mods();
    let time = tx.clock();
    let blocked = blocked(s);
    let keyboard = blocked
        || tx
            .focused()
            .is_some_and(|k| k.starts_with("terminal-grid") || k.starts_with("editor-"));
    let h = &mut s.sidebar.intent;
    let mut changed = false;
    if blocked {
        changed |= h.pending.take().is_some();
    } else if let Some(p) = &mut h.pending
        && !p.visible
    {
        if time >= p.show {
            p.visible = true;
            changed = true;
        } else {
            tx.wake_after(Duration::from_secs_f64(p.show - time));
        }
    }
    if mods != h.modifier || keyboard {
        h.modifier = mods;
        changed |= !h.hints.is_empty();
        h.hints.clear();
        h.due = (!keyboard && mods != Mods::default()).then_some(time + 0.20);
    }
    if let Some(due) = h.due {
        if due > time {
            tx.wake_after(Duration::from_secs_f64(due - time));
        } else {
            h.due = None;
            let keys = targets(s);
            for (i, key) in keys.into_iter().take(9).enumerate() {
                if let Some(caption) =
                    shortcut(s.commands.hint(&format!("thread.jump.{}", i + 1)), mods)
                {
                    s.sidebar.intent.hints.insert(key, caption.to_owned());
                    changed = true;
                }
            }
        }
    }
    // Some window systems deliver modifier release without requesting a
    // redraw. Poll only while badges are visible so release hides them promptly.
    if !s.sidebar.intent.hints.is_empty() {
        tx.wake_after(Duration::from_millis(48));
    }
    changed
}

pub(crate) fn preview(s: &State, cx: &Cx<State>) -> Option<El> {
    let p = s
        .sidebar
        .intent
        .pending
        .as_ref()
        .filter(|p| p.visible && !blocked(s))?;
    let row =
        organize::find(s, &p.id).filter(|r| !r.archived && organize::key(s, r) == p.identity)?;
    let [x, y, w, _] = cx.window_layout(&format!("rail-thread-{}", p.id))?;
    let t = &s.theme;
    let width = (cx.window_width() - 16.).clamp(150., 320.);
    let left = if x + w + width + 8. < cx.window_width() {
        x + w + 6.
    } else {
        (x - width - 6.).max(8.)
    };
    let height = cx
        .window_layout("rail-thread-preview")
        .map_or(198., |r| r[3]);
    let top = y.clamp(8., (cx.window_height() - height - 8.).max(8.));
    let mut card = col()
        .key("rail-thread-preview")
        .role("tooltip")
        .label(&row.title)
        .absolute(left, top)
        .w(width)
        .max_h((cx.window_height() - 16.).max(120.))
        .padding(14.)
        .gap(6.)
        .radius(11.)
        .fill(c(t.elevated))
        .border(1., c(t.border))
        .inert()
        .child(label(&row.title, 14., 600., t.text).wrap().max_lines(3));
    let line = |text: &str| label(text, 12., 450., t.muted).truncate();
    card = card.child(line(&format!(
        "{} · {}",
        row.repo,
        model::host(s, &row.project_id)
    )));
    if let Some(branch) = &row.branch {
        card = card.child(
            rune_ui::row()
                .gap(5.)
                .center_y()
                .child(icon("branch", 13., t.muted))
                .child(line(branch)),
        );
    }
    let kind = if row.view == SessionView::Terminal {
        "Terminal"
    } else {
        row.agent.as_deref().unwrap_or("Chat")
    };
    let status = if row.status == SessionStatus::Exited {
        "Stopped"
    } else {
        Activity::of(s, row).label()
    };
    card = card.child(line(&format!("{kind} · {status}")));
    if row.view == SessionView::Chat {
        card = card.child(line(&format!(
            "{} · {}",
            row.access.as_str(),
            rows::ago(row.last_activity)
        )));
        if let Some(text) = &p.tokens {
            card = card.child(line(text));
        }
    }
    let refs = references::lookup(s, row);
    if let Some(pr) = refs.pull {
        card = card.child(line(&format!("PR #{} · {}", pr.number, pr.title)));
    }
    for task in refs.tasks.iter().take(3) {
        card = card.child(line(&format!("{} · {}", task.id, task.title)));
    }
    for issue in refs.issues.iter().take(3) {
        card = card.child(line(&format!("#{} · {}", issue.number, issue.title)));
    }
    Some(card)
}
