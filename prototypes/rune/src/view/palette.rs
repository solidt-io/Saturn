//! The command palette uses the current Rune layout, session store and
//! revisioned daemon command list. It never evaluates search input as code.
use super::*;
use rune_ui::{ScrollSpec, TextEdit, TextStyle, text_input};
use saturn_base::protocol::SessionHit;
use std::time::Duration;

#[cfg(test)]
mod coverage;
mod repository;

#[derive(Default)]
pub(super) struct Palette {
    pub(super) open: bool,
    input: TextEdit,
    query: String,
    next: Option<f64>,
    selected: usize,
    hits: Vec<(String, SessionHit)>,
    repository: repository::Repository,
    revision: u64,
}

pub(super) fn open(s: &mut State, tx: &mut Tx) {
    let revision = s.ui.palette.revision.wrapping_add(1);
    s.ui.palette = Palette {
        open: true,
        revision,
        ..Default::default()
    };
    repository::load(s, tx);
    tx.focus_when_shown("palette-search", false);
}

pub(super) fn close(s: &mut State, _: &mut Tx) {
    s.ui.palette.open = false;
}

pub(super) fn tick(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    let p = &mut s.ui.palette;
    if !p.open {
        return false;
    }
    if p.query != p.input.text {
        p.query = p.input.text.clone();
        p.hits.clear();
        p.selected = 0;
        p.revision = p.revision.wrapping_add(1);
        p.next = (p.query.trim().chars().count() >= 2).then_some(now + 0.18);
        tx.scroll_to("palette-results", 0., 0.);
        tx.wake_after(Duration::from_millis(185));
        return true;
    }
    let Some(after) = p.next else {
        return false;
    };
    if after > now {
        tx.wake_after(Duration::from_secs_f64(after - now));
        return false;
    }
    p.next = None;
    let generation = p.revision;
    let params = json!({"query":p.query.trim(),"limit":100});
    for machine in s
        .machines
        .iter()
        .filter(|m| m.online)
        .map(|m| m.key.clone())
        .collect::<Vec<_>>()
    {
        let key = machine.clone();
        s.request(
            &machine,
            "sessions.search",
            params.clone(),
            move |s, reply, _| {
                let p = &mut s.ui.palette;
                if !p.open || p.revision != generation || p.query != p.input.text {
                    return;
                }
                if let Some(hits) = reply
                    .ok()
                    .and_then(|v| serde_json::from_value::<Vec<SessionHit>>(v).ok())
                {
                    p.hits
                        .extend(hits.into_iter().take(100).map(|r| (key.clone(), r)));
                }
            },
        );
    }
    tx.request_poll();
    false
}

struct Choice {
    group: &'static str,
    title: String,
    hint: String,
    action: String,
    rank: usize,
}

fn score(needle: &str, haystack: &str) -> Option<usize> {
    if needle.is_empty() {
        return Some(1);
    }
    let lower = haystack.to_lowercase();
    if let Some(i) = lower.find(needle) {
        return Some(500usize.saturating_sub(i).max(100));
    }
    let mut chars = lower.chars();
    let mut distance = 0;
    for ch in needle.chars() {
        distance += chars.position(|c| c == ch)?;
    }
    Some(85usize.saturating_sub(distance).max(1))
}

fn choices(s: &State) -> Vec<Choice> {
    let p = &s.ui.palette;
    let q = p.input.text.trim().to_lowercase();
    let mut items = Vec::new();
    let mut add = |group, title: &str, hint: &str, action: String| {
        // A checkout command or session title can equal a public command ID.
        // An exact ID must continue to invoke the user's intended command.
        let first =
            if !q.is_empty() && q == action && saturn_rune::commands::find(&action).is_some() {
                Some(600)
            } else {
                score(&q, title)
            };
        let second = score(&q, &format!("{group} {title} {hint} {action}")).map(|n| n * 4 / 5);
        if let Some(rank) = first.max(second) {
            items.push(Choice {
                group,
                title: title.to_owned(),
                hint: hint.to_owned(),
                action,
                rank,
            });
        }
    };
    for (i, row) in p.repository.rows.iter().enumerate() {
        let action = format!("repo-run:{i}");
        if row.kind == "test" {
            add("Tests", &format!("Run {}", row.name), &row.detail, action);
        } else {
            add("Commands", &row.name, &row.detail, action);
        }
    }
    let mut recent = s.sessions.iter().collect::<Vec<_>>();
    recent.sort_by_key(|s| std::cmp::Reverse(s.last_activity));
    for session in recent {
        let project = s.projects.iter().find(|p| p.id == session.project_id);
        let snippet = if !q.is_empty() && p.query == p.input.text {
            p.hits
                .iter()
                .find(|(host, hit)| {
                    host == s.machine(&session.id)
                        && hit.session.id == session.id
                        && hit.session.created_at == session.created_at
                        && hit.session.project_id == session.project_id
                        && !hit.session.archived
                })
                .and_then(|(_, hit)| hit.snippet.as_deref())
                .map(sidebar::plain_snippet)
        } else {
            None
        };
        let hint = [
            project.map(|p| p.name.as_str()),
            session.branch.as_deref(),
            snippet.as_deref(),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
        add(
            "Threads",
            &session.title,
            &hint,
            format!("open:{}", session.id),
        );
    }
    for (i, (host, hit)) in p.hits.iter().enumerate() {
        let session = &hit.session;
        if !session.archived
            || p.query != p.input.text
            || s.machine(&session.project_id) != host
            || !s.projects.iter().any(|p| p.id == session.project_id)
        {
            continue;
        }
        let mut hint = if host.is_empty() {
            "Reopen".to_owned()
        } else {
            format!("Reopen · {host}")
        };
        if let Some(text) = hit.snippet.as_deref() {
            hint.push_str(" · ");
            hint.push_str(&sidebar::plain_snippet(text));
        }
        add(
            if session.settled_at.is_some() {
                "Settled"
            } else {
                "Archived"
            },
            &session.title,
            &hint,
            format!("restore:{i}"),
        );
    }
    for (group, title, id) in commands::catalog(s) {
        let shortcut = s.commands.hint(&id);
        let hint = if id.starts_with("package:") {
            "Daemon"
        } else {
            shortcut
        };
        add(group, &title, hint, id);
    }
    for project in &s.projects {
        add(
            "New shell",
            &format!("New shell in {}", project.name),
            s.machine(&project.id),
            format!("project-shell:{}", project.id),
        );
        add(
            "Projects",
            &project.name,
            "Open project",
            format!("project:{}", project.id),
        );
    }
    if !q.is_empty() {
        items.sort_by_key(|i| std::cmp::Reverse(i.rank));
    }
    items.truncate(128);
    items
}

fn choose(s: &mut State, index: usize, tx: &mut Tx) {
    let Some(item) = choices(s).into_iter().nth(index) else {
        return;
    };
    close(s, tx);
    if let Some(index) = item
        .action
        .strip_prefix("repo-run:")
        .and_then(|v| v.parse().ok())
    {
        return repository::run(s, index, tx);
    }
    if let Some(project) = item.action.strip_prefix("project-shell:") {
        return home::shell(s, project, tx);
    }
    if let Some(i) = item
        .action
        .strip_prefix("restore:")
        .and_then(|v| v.parse::<usize>().ok())
    {
        let Some((host, hit)) = s.ui.palette.hits.get(i) else {
            return;
        };
        let key = host.clone();
        let session = hit.session.clone();
        if !session.archived
            || s.machine(&session.project_id) != key
            || !s.projects.iter().any(|p| p.id == session.project_id)
        {
            return;
        }
        s.request(
            &host.clone(),
            "sessions.archive",
            json!({"id":session.id,"archived":false}),
            move |s, reply, tx| {
                let checked = reply.and_then(|v| {
                    if v["id"] != session.id
                        || v["projectId"] != session.project_id
                        || v["createdAt"] != session.created_at
                        || v["archived"] == true
                    {
                        Err("The host restored another session. Check thread history.".into())
                    } else {
                        Ok(v)
                    }
                });
                s.open_reply(&key, checked, tx);
            },
        );
    } else {
        s.dispatch(&item.action, tx);
    }
}

fn key(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    let len = choices(s).len();
    let p = &mut s.ui.palette;
    let selected = if p.query == p.input.text {
        p.selected
    } else {
        0
    };
    match event.key {
        Key::Enter => choose(s, selected, tx),
        Key::Down | Key::Up | Key::Command('n' | 'p') if len > 0 => {
            p.selected = if matches!(event.key, Key::Up | Key::Command('p')) {
                (selected + len - 1) % len
            } else {
                (selected + 1) % len
            };
            tx.scroll_into_view(format!("palette-choice-{}", p.selected));
        }
        Key::Escape => close(s, tx),
        _ => return false,
    }
    true
}

pub(super) fn render(s: &State, cx: &Cx<State>) -> Option<El> {
    let p = &s.ui.palette;
    if !p.open {
        return None;
    }
    let (w, h) = cx.window_size();
    let t = &s.theme;
    let options = choices(s);
    let mut list = col()
        .key("palette-results")
        .role("listbox")
        .w_full()
        .min_h(0.)
        .shrink()
        .max_h((h * 0.67).min(540.))
        .padding(6.)
        .scroll(ScrollSpec::default());
    let mut last = "";
    if options.is_empty() {
        list = list.child(label("No matches", 13., 400., t.muted).padding(18.));
    }
    for (i, item) in options.iter().enumerate() {
        if last != item.group {
            list = list.child(label(item.group, t.meta_font, 600., t.dim).px(10.).py(7.));
            last = item.group;
        }
        let mut line = row()
            .key(format!("palette-choice-{i}"))
            .role("option")
            .label(&item.title)
            .h(34.)
            .w_full()
            .center_y()
            .gap(10.)
            .px(8.)
            .radius(6.)
            .hover(c(t.hover));
        if p.selected == i {
            line = line.fill(c(t.selected));
        }
        let action = item.action.clone();
        let revision = p.revision;
        list = list.child(
            line.child(
                label(&item.title, t.sidebar_font, 500., t.text)
                    .w(0.)
                    .grow(1.)
                    .min_w(0.)
                    .truncate(),
            )
            .child(
                label(&item.hint, t.small_font, 400., t.muted)
                    .max_w((w * 0.4).min(230.))
                    .truncate(),
            )
            .on_press(move |s: &mut State, tx: &mut Tx| {
                if s.ui.palette.revision == revision
                    && choices(s).get(i).is_some_and(|r| r.action == action)
                {
                    choose(s, i, tx);
                }
            }),
        );
    }
    let input = text_input(&p.input, TextStyle::new(15., 400.))
        .key("palette-search")
        .label("Search")
        .single_line()
        .h(42.)
        .min_w(0.)
        .grow(1.)
        .color(c(t.text))
        .placeholder("Search threads and commands…", c(t.dim))
        .on_edit(|s: &mut State| &mut s.ui.palette.input);
    let head = row()
        .w_full()
        .h(52.)
        .px(15.)
        .gap(12.)
        .center_y()
        .border_sides([0., 0., 1., 0.], c(t.divider))
        .child(icon("search", 16., t.muted))
        .child(input)
        .child(label("Esc", t.small_font, 400., t.dim));
    let body = col()
        .key("palette")
        .label("Command palette")
        .role("dialog")
        .modal_tx(true, close)
        .on_key_preview(key)
        .w((w - 32.).min(640.))
        .radius(12.)
        .border(1., c(t.border))
        .fill(c(t.elevated))
        .clip_y()
        .child(head)
        .child(list);
    Some(super::shade(h).child(body))
}
