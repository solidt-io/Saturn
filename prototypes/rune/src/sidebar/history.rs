//! Thread history spans online daemons. Preserve each machine's full-text
//! ranking and never treat an Enter in the search field as archive consent.
use super::*;
use rune_ui::KeyEvent;
use saturn_base::protocol::SessionHit;
use std::time::Duration;

const INPUT: &str = "history-query";
const LIST: &str = "history-list";
const FILTERS: [&str; 6] = ["All", "Working", "Idle", "Stopped", "Settled", "Archived"];
const PAGE: usize = 48;

#[derive(Default)]
pub(super) struct History {
    input: TextEdit,
    query: String,
    project: Option<String>,
    filter: usize,
    picker: bool,
    pending: Option<f64>,
    revision: u64,
    busy: Option<u64>,
    sources: Vec<(String, Option<Vec<SessionHit>>)>,
    errors: Vec<String>,
    rows: Vec<(String, SessionHit)>,
    limit: usize,
}

pub(crate) fn open(s: &mut State, tx: &mut Tx) {
    s.page = "threads".into();
    let h = &mut s.sidebar.history;
    *h = History {
        revision: h.revision,
        ..Default::default()
    };
    reload(s, tx);
    tx.focus_when_shown(INPUT, false);
}

pub(super) fn reload(s: &mut State, tx: &mut Tx) {
    let h = &mut s.sidebar.history;
    h.revision = h.revision.wrapping_add(1);
    h.picker = false;
    h.errors.clear();
    h.rows.clear();
    h.sources.clear();
    h.limit = PAGE;
    h.pending = Some(tx.clock() + 0.12);
    h.query = h.input.text.clone();
    tx.scroll_to_instant(LIST, 0., 0.);
    tx.wake_after(Duration::from_millis(125));
}

fn merge(
    sources: &mut [(String, Option<Vec<SessionHit>>)],
    ranked: bool,
) -> Vec<(String, SessionHit)> {
    let mut hits = Vec::new();
    for (name, rows) in sources {
        for (i, hit) in rows.take().unwrap_or_default().into_iter().enumerate() {
            hits.push((i, name.clone(), hit));
        }
    }
    if ranked {
        hits.sort_by_key(|(i, _, _)| *i);
    } else {
        hits.sort_by_key(|(_, _, hit)| std::cmp::Reverse(hit.session.last_activity));
    }
    hits.into_iter().map(|(_, name, hit)| (name, hit)).collect()
}

fn finish(s: &mut State, revision: u64, index: usize, reply: crate::client::Reply) {
    if s.page != "threads" {
        return;
    }
    let h = &mut s.sidebar.history;
    if h.revision != revision || h.query != h.input.text {
        return;
    }
    let Some((name, rows)) = h.sources.get_mut(index) else {
        return;
    };
    let data =
        reply.and_then(|v| serde_json::from_value::<Vec<SessionHit>>(v).map_err(|e| e.to_string()));
    match data {
        Ok(mut hits) => {
            hits.truncate(200);
            hits.retain(|hit| {
                h.project
                    .as_ref()
                    .is_none_or(|id| *id == hit.session.project_id)
            });
            *rows = Some(hits);
        }
        Err(e) => {
            h.errors.push(format!(
                "{} · {e}",
                if name.is_empty() { "Local" } else { name }
            ));
            *rows = Some(vec![]);
        }
    }
    if h.sources.iter().all(|(_, rows)| rows.is_some()) {
        h.rows = merge(&mut h.sources, !h.query.trim().is_empty());
        h.sources.clear();
    }
}

pub(crate) fn tick(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    if s.page != "threads" {
        return false;
    }
    if s.sidebar.history.input.text != s.sidebar.history.query {
        reload(s, tx);
        return true;
    }
    let Some(due) = s.sidebar.history.pending else {
        return false;
    };
    if due > now {
        tx.wake_after(Duration::from_secs_f64(due - now));
        return false;
    }
    let h = &s.sidebar.history;
    let project = h.project.as_deref();
    let owner = project.map(|id| s.machine(id));
    let sources = s
        .machines
        .iter()
        .filter(|m| m.online && owner.is_none_or(|host| host == m.key))
        .map(|m| m.key.clone())
        .collect::<Vec<_>>();
    let revision = h.revision;
    let params =
        json!({"query":h.query.trim(),"projectId":project,"limit":200,"settledOnly":h.filter==4});
    s.sidebar.history.pending = None;
    s.sidebar.history.sources = sources.iter().map(|m| (m.clone(), None)).collect();
    if sources.is_empty() {
        s.sidebar
            .history
            .errors
            .push("No matching machine is connected.".into());
    }
    for (index, machine) in sources.into_iter().enumerate() {
        s.request(
            &machine,
            "sessions.search",
            params.clone(),
            move |s, reply, _| finish(s, revision, index, reply),
        );
    }
    tx.request_poll();
    true
}

fn status(s: &State, row: &Session) -> usize {
    if row.settled_at.is_some() {
        4
    } else if row.archived {
        5
    } else if row.status == SessionStatus::Exited {
        3
    } else if row.status == SessionStatus::Running || s.sidebar.org.busy.contains(&row.id) {
        1
    } else {
        2
    }
}

#[derive(Clone, Copy)]
enum Action {
    Open,
    Continue,
    Summary,
}

fn select_hit(s: &mut State, index: usize, revision: u64, action: Action, tx: &mut Tx) {
    let h = &s.sidebar.history;
    if s.page != "threads" || h.busy.is_some() || h.revision != revision || h.input.text != h.query
    {
        return;
    }
    let Some((machine, hit)) = h.rows.get(index) else {
        return;
    };
    let (machine, row) = (machine.clone(), hit.session.clone());
    if !s.machines.iter().any(|m| m.online && m.key == machine)
        || s.machine(&row.project_id) != machine
        || !s.projects.iter().any(|p| p.id == row.project_id)
    {
        s.error = Some("Reconnect the project and search again.".into());
        return;
    }
    let (method, params) = match action {
        Action::Continue => {
            crate::view::continue_from(s, &row, tx);
            return;
        }
        Action::Summary => {
            let Some(path) = row.summary_path else { return };
            (
                "editor.open",
                json!({"sessionId":row.id,"file":path,"line":1}),
            )
        }
        Action::Open if !row.archived => {
            if organize::find(s, &row.id)
                .is_some_and(|r| r.created_at == row.created_at && s.machine(&r.id) == machine)
            {
                s.open(&row.id, tx);
            } else {
                reload(s, tx);
            }
            return;
        }
        Action::Open => ("sessions.archive", json!({"id":row.id,"archived":false})),
    };
    let (query, project, filter) = (h.query.clone(), h.project.clone(), h.filter);
    let ticket = s.sequence.wrapping_add(1);
    s.sidebar.history.busy = Some(ticket);
    s.request(&machine.clone(), method, params, move |s, result, tx| {
        // A session event can refresh the search before this reply arrives.
        if s.sidebar.history.busy != Some(ticket) {
            return;
        }
        s.sidebar.history.busy = None;
        let h = &s.sidebar.history;
        if s.page == "threads"
            && h.input.text == query
            && h.project == project
            && h.filter == filter
            && s.machine(&row.project_id) == machine
            && s.projects.iter().any(|p| p.id == row.project_id)
        {
            let checked = result.and_then(|v| {
                if method == "sessions.archive"
                    && (v["id"] != row.id
                        || v["projectId"] != row.project_id
                        || v["createdAt"] != row.created_at
                        || v["archived"] == true)
                {
                    Err("The host restored another session. Search again to check history.".into())
                } else {
                    Ok(v)
                }
            });
            s.open_reply(&machine, checked, tx);
        }
    });
    tx.request_poll();
}

fn visible(s: &State) -> Vec<usize> {
    let h = &s.sidebar.history;
    h.rows
        .iter()
        .enumerate()
        .filter(|(_, (_, hit))| h.filter == 0 || h.filter == status(s, &hit.session))
        .map(|(i, _)| i)
        .collect()
}

fn nav(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    if event.mods != rune_ui::Mods::NONE {
        return false;
    }
    if event.key == Key::Escape {
        if s.sidebar.history.picker {
            s.sidebar.history.picker = false;
        } else {
            s.page.clear();
        }
        return true;
    }
    if !matches!(event.key, Key::Up | Key::Down | Key::Enter) {
        return false;
    }
    let focus = tx.focused().unwrap_or_default();
    let on_input = focus == INPUT;
    if !on_input && !focus.starts_with("history-open-") {
        return false;
    }
    let h = &s.sidebar.history;
    let indexes = visible(s)
        .into_iter()
        .take(h.limit)
        .filter(|i| {
            s.projects
                .iter()
                .any(|p| p.id == h.rows[*i].1.session.project_id)
        })
        .collect::<Vec<_>>();
    if indexes.is_empty() {
        return false;
    }
    let current = focus
        .strip_prefix("history-open-")
        .and_then(|i| i.parse::<usize>().ok())
        .and_then(|i| indexes.iter().position(|k| *k == i));
    let next = match event.key {
        Key::Enter if on_input => {
            if !h.rows[indexes[0]].1.session.archived {
                select_hit(s, indexes[0], h.revision, Action::Open, tx);
                return true;
            }
            Some(0)
        }
        Key::Down => Some(current.map_or(0, |i| i + 1)),
        Key::Up => {
            if let Some(i) = current {
                i.checked_sub(1)
            } else {
                Some(indexes.len() - 1)
            }
        }
        _ => return false,
    };
    let key = next
        .and_then(|j| indexes.get(j))
        .map_or_else(|| INPUT.into(), |i| format!("history-open-{i}"));
    tx.focus(&key, false);
    tx.scroll_into_view(key);
    true
}

fn pill(t: &Appearance, key: impl Into<String>, title: &str, active: bool) -> El {
    select(
        button(key, title)
            .h(29.)
            .px(10.)
            .fill(c(t.button))
            .child(label(title, 12., 500., if active { t.text } else { t.muted }).truncate()),
        t,
        active,
    )
}

fn hit(s: &State, index: usize, narrow: bool) -> El {
    let t = &s.theme;
    let h = &s.sidebar.history;
    let (host, entry) = &h.rows[index];
    let row_data = &entry.session;
    let project = s.projects.iter().find(|p| p.id == row_data.project_id);
    let status = FILTERS[status(s, row_data)];
    let subtitle = [
        Some(status),
        Some(project.map_or("Removed project", |p| &p.name)),
        (!host.is_empty()).then_some(host.as_str()),
        row_data.branch.as_deref(),
        row_data.agent.as_deref(),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ");
    let mut details = col()
        .min_w(0.)
        .gap(4.)
        .child(
            row()
                .w_full()
                .center_y()
                .gap(8.)
                .child(
                    label(&row_data.title, 14., 550., t.text)
                        .grow(1.)
                        .min_w(0.)
                        .truncate(),
                )
                .child(label(rows::ago(row_data.last_activity), 12., 400., t.dim)),
        )
        .child(label(subtitle, 12., 400., t.muted).truncate());
    if let Some(text) = &entry.snippet {
        let text = plain_snippet(text);
        if !text.is_empty() && text != row_data.title {
            details = details.child(label(text, 13., 400., t.text).truncate());
        }
    }
    let revision = h.revision;
    let act = |key: &str, title: &str, action: Action| {
        let target = pill(t, format!("history-{key}-{index}"), title, false)
            .on_press(move |s: &mut State, tx: &mut Tx| select_hit(s, index, revision, action, tx));
        if h.busy.is_some() || project.is_none() {
            target.opacity(0.5).inert()
        } else {
            target
        }
    };
    let mut buttons = row().gap(6.).center_y();
    if let Some(path) = &row_data.summary_path {
        details = details.child(label(path, 11., 400., t.dim).truncate());
        buttons = buttons
            .child(act("continue", "Continue", Action::Continue))
            .child(act("summary", "Summary", Action::Summary));
    }
    buttons = buttons.child(act(
        "open",
        if row_data.archived { "Restore" } else { "Open" },
        Action::Open,
    ));
    (if narrow {
        col().child(details)
    } else {
        row().center_y().child(details.grow(1.).shrink())
    })
    .key(format!("history-hit-{index}"))
    .w_full()
    .gap(10.)
    .py(12.)
    .px(10.)
    .border_sides([0., 0., 1., 0.], c(t.divider))
    .hover(c(t.hover))
    .child(buttons)
}

pub(crate) fn render(s: &State, cx: &Cx<State>) -> El {
    let h = &s.sidebar.history;
    let t = &s.theme;
    let narrow = cx
        .window_layout("workspace-page")
        .map_or(cx.window_width(), |r| r[2])
        < 760.;
    let head = row()
        .w_full()
        .center_y()
        .gap(8.)
        .child(
            label("Thread history", 21., 600., t.text)
                .grow(1.)
                .min_w(0.)
                .truncate(),
        )
        .child(
            pill(t, "history-hub", "Hub copies", false)
                .on_press(|s: &mut State, tx: &mut Tx| s.dispatch("hub.history", tx)),
        )
        .child(
            tool(
                "history-refresh",
                "refresh",
                "Refresh history",
                16.,
                t.muted,
            )
            .on_press(reload),
        )
        .child(
            tool("history-close", "x", "Close history", 16., t.muted)
                .on_press(|s: &mut State| s.page.clear()),
        );
    let input = text_input(&h.input, TextStyle::new(14., 400.))
        .key(INPUT)
        .label("Search thread history")
        .single_line()
        .h(35.)
        .px(10.)
        .radius(8.)
        .fill(c(t.background))
        .border(1., c(t.border))
        .color(c(t.text))
        .placeholder("Search threads…", c(t.dim))
        .on_edit(|s: &mut State| &mut s.sidebar.history.input)
        .on_input_change(reload);
    let project = s
        .projects
        .iter()
        .find(|p| Some(&p.id) == h.project.as_ref());
    let search = row()
        .w_full()
        .center_y()
        .gap(8.)
        .child(input.min_w(0.).grow(1.))
        .child(
            pill(
                t,
                "history-project",
                project.map_or("All projects", |p| &p.name),
                h.picker,
            )
            .max_w_frac(0.4)
            .on_press(|s: &mut State| s.sidebar.history.picker = !s.sidebar.history.picker),
        );
    let mut body = crate::style::surface(t)
        .key("page-threads")
        .w_full()
        .h_full()
        .items_center()
        .padding(if narrow { 12. } else { 24. })
        .on_key_preview(nav);
    let mut pane = col()
        .w_full()
        .max_w(1050.)
        .h_full()
        .min_h(0.)
        .gap(10.)
        .child(head)
        .child(
            label(
                "Search titles, prompts and summaries across all projects.",
                13.,
                400.,
                t.muted,
            )
            .wrap(),
        )
        .child(search);
    if h.picker {
        let mut picker = col()
            .key("history-projects")
            .w_full()
            .max_h(180.)
            .gap(3.)
            .scroll(ScrollSpec::default())
            .child(
                pill(
                    t,
                    "history-all-projects",
                    "All projects",
                    h.project.is_none(),
                )
                .on_press(|s: &mut State, tx: &mut Tx| {
                    s.sidebar.history.project = None;
                    reload(s, tx);
                }),
            );
        for p in &s.projects {
            let id = p.id.clone();
            let title = format!("{} · {}", p.name, model::host(s, &id));
            picker = picker.child(
                pill(
                    t,
                    format!("history-project-{id}"),
                    &title,
                    Some(&id) == h.project.as_ref(),
                )
                .w_full()
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    s.sidebar.history.project = Some(id.clone());
                    reload(s, tx);
                }),
            );
        }
        pane = pane.child(picker);
    }
    let mut filters = row().w_full().gap(4.).wrap();
    for (i, title) in FILTERS.iter().enumerate() {
        filters = filters.child(
            pill(t, format!("history-filter-{i}"), title, h.filter == i).on_press(
                move |s: &mut State, tx: &mut Tx| {
                    s.sidebar.history.filter = i;
                    reload(s, tx);
                },
            ),
        );
    }
    pane = pane.child(filters);
    for error in &h.errors {
        pane = pane.child(label(error, 12., 500., t.error).wrap());
    }
    let mut list = col()
        .key(LIST)
        .w_full()
        .min_h(0.)
        .grow(1.)
        .shrink()
        .scroll(ScrollSpec::default());
    let indices = visible(s);
    if indices.is_empty() {
        let text = if h.pending.is_some() || !h.sources.is_empty() {
            "Searching…"
        } else if h.query.is_empty() && h.filter == 0 {
            "No threads yet"
        } else {
            "Nothing matches"
        };
        list = list.child(label(text, 13., 400., t.muted).mt(12.));
    }
    for &index in indices.iter().take(h.limit) {
        list = list.child(hit(s, index, narrow));
    }
    if indices.len() > h.limit {
        list = list.child(
            pill(t, "history-more", "Show more", false)
                .on_press(|s: &mut State| s.sidebar.history.limit += PAGE),
        );
    }
    body = body.child(pane.child(list));
    body
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> (State, Tx) {
        let mut s = State::from_options(crate::Options {
            bundled: true,
            ..Default::default()
        });
        let mut tx = Tx::default();
        s.drain(&mut tx);
        open(&mut s, &mut tx);
        (s, tx)
    }
    #[test]
    fn ranked_results_rotate_hosts_and_expired_queries_never_update_the_current_search() {
        let (mut s, mut tx) = sample();
        let template = s.active().unwrap().clone();
        let hit = |stamp| {
            let mut session = template.clone();
            session.last_activity = stamp;
            SessionHit {
                session,
                snippet: None,
            }
        };
        let mut rows = vec![
            ("Local".into(), Some(vec![hit(20), hit(100)])),
            ("Remote".into(), Some(vec![hit(30), hit(2)])),
        ];
        let stamps = |r: Vec<(String, SessionHit)>| {
            r.into_iter()
                .map(|(_, h)| h.session.last_activity)
                .collect::<Vec<_>>()
        };
        assert_eq!(stamps(merge(&mut rows.clone(), true)), [20, 30, 100, 2]);
        assert_eq!(stamps(merge(&mut rows, false)), [100, 30, 20, 2]);
        let old = s.sidebar.history.revision;
        s.sidebar.history.input = TextEdit::new("new");
        reload(&mut s, &mut tx);
        let new = s.sidebar.history.revision;
        s.sidebar.history.sources.push((String::new(), None));
        finish(&mut s, old, 0, Ok(json!([hit(5)])));
        assert!(s.sidebar.history.rows.is_empty());
        finish(&mut s, new, 0, Ok(json!([hit(4)])));
        assert_eq!(s.sidebar.history.rows[0].1.session.last_activity, 4);
    }

    #[test]
    fn restore_waits_once_and_never_steals_focus_after_the_query_changes() {
        let (mut s, mut tx) = sample();
        let mut row = s.active().unwrap().clone();
        row.id = "hidden".into();
        row.archived = true;
        let revision = s.sidebar.history.revision;
        s.sidebar.history.rows.push((
            String::new(),
            SessionHit {
                session: row.clone(),
                snippet: None,
            },
        ));
        select_hit(&mut s, 0, revision, Action::Open, &mut tx);
        let ticket = s.sequence;
        assert_eq!(s.sidebar.history.busy, Some(ticket));
        select_hit(&mut s, 0, revision, Action::Open, &mut tx);
        assert_eq!(ticket, s.sequence);
        row.archived = false;
        s.sidebar.history.input = TextEdit::new("find something else");
        s.pending.remove(&ticket).unwrap()(&mut s, Ok(json!(row)), &mut tx);
        assert!(s.sidebar.history.busy.is_none());
        assert_eq!(s.page, "threads");
        assert_ne!(s.active.as_deref(), Some("hidden"));
    }
}
