//! The command palette uses the current Rune layout, session store and
//! revisioned daemon command list. It never evaluates search input as code.
use super::*;
use rune_ui::{ScrollSpec, TextEdit, TextStyle, text_input};
use saturn_base::protocol::SessionHit;
use std::time::Duration;

#[cfg(test)]
mod coverage;
mod find;
mod repository;
pub(crate) use find::open as find;

#[derive(Default)]
pub(super) struct Palette {
    pub(super) open: bool,
    input: TextEdit,
    query: String,
    next: Option<f64>,
    // Resolve the highlighted action again when async sources append results.
    selected: Option<String>,
    copied: bool,
    first_until: Option<f64>,
    hits: Vec<(String, SessionHit)>,
    repository: repository::Repository,
    index: find::Index,
    revision: u64,
}

pub(super) fn open(s: &mut State, tx: &mut Tx) {
    s.commands.navigation.before_palette = Some(commands::navigation_area(s, tx));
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
    s.ui.palette.index = Default::default();
}

pub(super) fn tick(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    let p = &mut s.ui.palette;
    if !p.open {
        return false;
    }
    if p.query != p.input.text {
        p.query = p.input.text.clone();
        p.hits.clear();
        p.selected = None;
        p.copied = false;
        p.first_until = None;
        p.revision = p.revision.wrapping_add(1);
        p.next =
            (p.index.transcripts() && p.query.trim().chars().count() >= 2).then_some(now + 0.18);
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
    let command_query = p.index.command_query(&p.input.text);
    let q = command_query.unwrap_or(p.input.text.trim()).to_lowercase();
    let mut items = Vec::new();
    let mut add = |group, title: &str, hint: &str, action: String| {
        if command_query.is_none() && !p.index.accepts(group) {
            return;
        }
        // A checkout command or session title can equal a public command ID.
        // An exact ID must continue to invoke the user's intended command.
        let first = if !q.is_empty()
            && q == action
            && (saturn_rune::commands::find(&action).is_some()
                || saturn_rune::commands::focus_key(&action).is_some())
        {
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
    if command_query.is_none() {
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
    }
    // Command groups are presentation labels. Neither a "Threads"
    // command nor a package can insert an action in a destination finder.
    if p.index.commands() || command_query.is_some() {
        for (group, title, id) in commands::catalog(s) {
            let shortcut = s.commands.hint(&id);
            let hint = if id.starts_with("package:") {
                "Daemon"
            } else {
                shortcut
            };
            add(group, &title, hint, id);
        }
    }
    if command_query.is_none() {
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
        p.index.append(&mut items, &q);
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
    if let Some(i) = item
        .action
        .strip_prefix("result:")
        .and_then(|v| v.parse::<usize>().ok())
    {
        find::choose(s, i, tx);
        return;
    }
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

impl Palette {
    fn highlighted(&self, options: &[Choice]) -> Option<usize> {
        if let Some(action) = &self.selected
            && self.query == self.input.text
        {
            return options.iter().position(|row| row.action == *action);
        }
        (!options.is_empty()).then_some(0)
    }
}

fn key(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    if s.ui.palette.input.is_composing() {
        return false;
    }
    let results = tx.focused() == Some("palette-results");
    let first =
        s.ui.palette
            .first_until
            .take()
            .is_some_and(|until| tx.clock() < until);
    if s.commands.normal_keys && s.commands.binding(event, tx) == Some("nav.normal") {
        tx.focus(
            if results {
                "palette-search"
            } else {
                "palette-results"
            },
            true,
        );
        return true;
    }
    if event.key == Key::Escape {
        close(s, tx);
        return true;
    }
    let mut next = None;
    if results
        && !event.mods.ctrl
        && !event.mods.cmd
        && !event.mods.logo
        && !event.mods.alt
        && let Key::Text(text) = &event.key
    {
        use commands::Motion;
        next = Some(match text.as_str() {
            "y" => {
                let rows = choices(s);
                if let Some(i) = s.ui.palette.highlighted(&rows) {
                    let row = &rows[i];
                    let id = if row.action.starts_with("result:") && row.group == "Controls" {
                        &row.hint
                    } else {
                        &row.action
                    };
                    if saturn_rune::commands::find(id).is_some()
                        || saturn_rune::commands::focus_key(id).is_some()
                    {
                        tx.copy(id.clone());
                        s.ui.palette.copied = true;
                    }
                }
                return true;
            }
            "i" | "/" => {
                tx.focus("palette-search", false);
                return true;
            }
            "G" | "g" if event.mods.shift || text == "G" => Motion::Last,
            "g" if first => Motion::First,
            "g" => {
                s.ui.palette.first_until = Some(tx.clock() + 1.);
                return true;
            }
            "j" | "l" => Motion::Next,
            "k" | "h" => Motion::Previous,
            _ => return false,
        });
    }
    if next.is_none()
        && !matches!(
            event.key,
            Key::Enter | Key::Up | Key::Down | Key::Command('n' | 'p')
        )
    {
        return false;
    }
    let options = choices(s);
    let len = options.len();
    let p = &mut s.ui.palette;
    let selected = p.highlighted(&options);
    if event.key == Key::Enter {
        // A disappearing destination must not activate its replacement.
        if let Some(i) = selected {
            choose(s, i, tx);
        }
        return true;
    }
    if len == 0 {
        return false;
    }
    let at = if let Some(motion) = next {
        motion.index(selected, len).unwrap()
    } else if matches!(event.key, Key::Up | Key::Command('p')) {
        selected.map_or(len - 1, |i| (i + len - 1) % len)
    } else {
        selected.map_or(0, |i| (i + 1) % len)
    };
    p.copied = false;
    p.selected = Some(options[at].action.clone());
    tx.scroll_into_view(format!("palette-choice-{at}"));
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
    let highlighted = p.highlighted(&options);
    let mut list = col()
        .key("palette-results")
        .role("listbox")
        .label("Results. Use j and k to move, slash to search.")
        .focusable(s.commands.normal_keys)
        .w_full()
        .min_h(0.)
        .shrink()
        .max_h((h * 0.67).min(540.))
        .padding(6.)
        .scroll(ScrollSpec::default());
    let mut last = "";
    if p.index.command_query(&p.input.text).is_some() && options.is_empty() {
        list = list.child(label("No matching commands", 13., 400., t.muted).padding(18.));
    } else if let Some(hint) = p
        .index
        .status()
        .filter(|_| p.index.command_query(&p.input.text).is_none())
    {
        list = list.child(label(hint, 13., 400., t.muted).padding(12.));
    } else if options.is_empty() {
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
        if highlighted == Some(i) {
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
        .placeholder(p.index.placeholder(), c(t.dim))
        .on_edit(|s: &mut State| &mut s.ui.palette.input);
    let normal = s.commands.hint("nav.normal");
    let keys = if p.copied {
        "ID copied".to_owned()
    } else if w >= 700. && s.commands.normal_keys && !normal.is_empty() {
        if p.index.commands() || p.index.can_copy_id(&p.input.text) {
            format!("{normal}  j k  ·  y ID  ·  Esc")
        } else {
            format!("{normal}  j k  ·  /  ·  Esc")
        }
    } else {
        "Esc".to_owned()
    };
    let head = row()
        .w_full()
        .h(52.)
        .px(15.)
        .gap(12.)
        .center_y()
        .border_sides([0., 0., 1., 0.], c(t.divider))
        .child(icon("search", 16., t.muted))
        .child(input)
        .child(label(keys, t.small_font, 400., t.dim));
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
