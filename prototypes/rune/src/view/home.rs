use super::*;
use rune_ui::ScrollSpec;
use saturn_base::protocol::SessionView;

pub(super) fn project(s: &State) -> Option<&Project> {
    let id = s
        .active()
        .map(|x| x.project_id.as_str())
        .or(s.ui.project.as_deref());
    s.projects
        .iter()
        .find(|p| Some(p.id.as_str()) == id)
        .or_else(|| s.projects.iter().find(|p| p.id != "wiki"))
}

pub(super) fn render(s: &State, _cx: &mut Cx<State>) -> El {
    let t = &s.theme;
    let selected = project(s);
    let name = selected.map_or("Welcome to Saturn", |p| &p.name);
    let sub = selected.map_or_else(
        || "Terminals, agents and tests, grouped by project and branch.".to_string(),
        |p| {
            p.repos
                .iter()
                .map(|r| r.path.as_str())
                .collect::<Vec<_>>()
                .join("   ·   ")
        },
    );
    let head = row()
        .w_full()
        .center_y()
        .gap(12.)
        .child(
            button("home-sidebar", "Toggle sidebar", "toggle_sidebar")
                .w(36.)
                .h(36.)
                .radius(11.)
                .fill(c(t.bubble))
                .child(icon(
                    if selected.is_some() { "folder" } else { "logo" },
                    22.,
                    t.accent,
                )),
        )
        .child(label(name, 23., 600., t.text).truncate());
    let mut body = col()
        .w_full()
        .max_w(840.)
        .px(26.)
        .gap(16.)
        .child(head)
        .child(label(sub, t.sidebar_font, 400., t.muted).wrap());
    let mut actions = row().w_full().gap(10.);
    let choices = if selected.is_some() {
        [
            ("sparkle", "New thread", "new_thread"),
            ("terminal", "New terminal", "new_shell"),
            ("folder", "Add project", "add_project"),
        ]
    } else {
        [
            ("plus", "New project", "new_project"),
            ("folder", "Add folder", "add_project"),
            ("gear", "Settings", "settings"),
        ]
    };
    for (ico, title, key) in choices {
        let link = button(format!("home-{key}"), title, key)
            .w(0.)
            .grow(1.)
            .h(92.)
            .radius(13.)
            .border(1., c(t.border))
            .fill(c(t.panel).alpha(0.7))
            .hover(c(t.hover))
            .child(
                col()
                    .items_center()
                    .gap(9.)
                    .child(icon(ico, 22., t.accent))
                    .child(label(title, 13., 550., t.text)),
            );
        actions = actions.child(link);
    }
    body = body.child(actions);
    if let Some(project) = selected {
        let mut recent = s
            .sessions
            .iter()
            .filter(|x| x.project_id == project.id && x.parent_id.is_none())
            .collect::<Vec<_>>();
        recent.sort_by_key(|s| std::cmp::Reverse(s.last_activity));
        body = body.child(
            row()
                .w_full()
                .center_y()
                .pt(14.)
                .child(label("Recent threads", 16., 600., t.text))
                .child(spring())
                .child(
                    button("home-search", "Search", "search")
                        .px(10.)
                        .gap(6.)
                        .child(icon("search", 14., t.dim))
                        .child(label(&t.search, 13., 400., t.muted)),
                ),
        );
        if recent.is_empty() {
            body = body.child(label(
                "Start the first thread in this project.",
                13.,
                400.,
                t.muted,
            ));
        }
        let mut list = col()
            .w_full()
            .radius(12.)
            .fill(c(t.elevated).alpha(0.68))
            .border(1., c(t.divider))
            .padding(5.);
        for session in recent.into_iter().take(6) {
            let id = &session.id;
            let glyph = if session.view == SessionView::Chat {
                "chat"
            } else {
                "terminal"
            };
            list = list.child(
                button(
                    format!("home-thread-{id}"),
                    &session.title,
                    format!("open:{id}"),
                )
                .w_full()
                .h(48.)
                .px(12.)
                .radius(9.)
                .gap(11.)
                .child(icon(glyph, 16., t.muted))
                .child(
                    label(&session.title, 13., 500., t.text)
                        .w(0.)
                        .min_w(0.)
                        .grow(1.)
                        .truncate(),
                )
                .child(
                    label(
                        session.branch.as_deref().unwrap_or(&session.repo),
                        12.,
                        400.,
                        t.muted,
                    )
                    .max_w(180.)
                    .truncate(),
                )
                .child(icon("chev-r", 13., t.dim)),
            );
        }
        body = body.child(list);
    }
    let footer = row().w_full().gap(6.).child(
        button("home-rune", "Plugins and themes", "plugins")
            .px(12.)
            .gap(7.)
            .child(icon("gear", 14., t.muted))
            .child(label(&t.plugins, 13., 400., t.muted)),
    );
    surface(t)
        .key("project-home")
        .w_full()
        .h_full()
        .items_center()
        .pt(48.)
        .pb(32.)
        .scroll(ScrollSpec::default())
        .child(body.child(footer))
}

pub(super) fn shell(s: &mut State, id: &str, tx: &mut Tx) {
    let Some(project) = s.projects.iter().find(|p| p.id == id) else {
        return;
    };
    let host = s.machine(id).to_owned();
    let created = project.created_at;
    let id = project.id.clone();
    s.request(
        &host.clone(),
        "sessions.create",
        json!({"projectId":id,"kind":"shell"}),
        move |s, result, tx| {
            if !s
                .projects
                .iter()
                .any(|p| p.id == id && p.created_at == created && s.machine(&p.id) == host)
            {
                return;
            }
            let checked = result.and_then(|v| {
                if v["projectId"] != id || v["kind"] != "shell" {
                    Err("The daemon returned an unexpected session for this terminal.".into())
                } else {
                    Ok(v)
                }
            });
            s.open_reply(&host, checked, tx);
        },
    );
    tx.request_poll();
}
