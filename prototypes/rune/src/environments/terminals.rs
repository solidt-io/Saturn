use super::*;

pub(super) struct Remote {
    hub: String,
    name: String,
    session: Session,
}

fn active(session: &Session) -> bool {
    session.view == SessionView::Terminal
        && session.status != SessionStatus::Exited
        && !session.archived
}

pub(super) fn refresh(s: &mut State) {
    // Drop outstanding discovery results, including the second round of
    // sessions.list calls made through each hub.
    let ui = &mut s.environments;
    ui.generation = ui.generation.wrapping_add(1);
    ui.pending = 0;
    ui.remote.clear();
    if s.sample {
        if let Some(mut shell) = s.active().cloned() {
            shell.status = SessionStatus::Running;
            shell.view = SessionView::Terminal;
            shell.title = "Shell · Sample workspace".into();
            shell.id = "sample-relay".into();
            s.environments.remote.insert(
                shell.id.clone(),
                Remote {
                    session: shell,
                    hub: "".into(),
                    name: "odin".into(),
                },
            );
        }
        return;
    }
    let hosts = ui
        .hosts
        .iter()
        .filter(|h| h.online)
        .map(|h| h.key.clone())
        .collect::<Vec<_>>();
    for hub in hosts {
        let address = hub.clone();
        request(
            s,
            &address,
            "hub.environments",
            json!({}),
            move |s, result, _| {
                let Ok(Value::Array(rows)) = result else {
                    return;
                };
                for row in rows {
                    if row["online"] != true {
                        continue;
                    }
                    let Some(name) = row["name"]
                        .as_str()
                        .filter(|name| !name.is_empty())
                        .map(str::to_owned)
                    else {
                        continue;
                    };
                    let via = hub.clone();
                    request(
                        s,
                        &hub,
                        "hub.call",
                        json!({"name":name,"method":"sessions.list","params":{}}),
                        move |s, result, _| {
                            let Ok(Value::Array(sessions)) = result else {
                                return;
                            };
                            for row in sessions {
                                if let Ok(session) = serde_json::from_value::<Session>(row)
                                    && active(&session)
                                {
                                    s.environments
                                        .remote
                                        .entry(session.id.clone())
                                        .or_insert_with(|| Remote {
                                            hub: via.clone(),
                                            name: name.clone(),
                                            session,
                                        });
                                }
                            }
                        },
                    );
                }
            },
        );
    }
}

fn connect(s: &mut State, id: &str, tx: &mut Tx) {
    if s.sessions
        .iter()
        .any(|session| session.id == id && active(session))
        && s.machines
            .iter()
            .any(|m| m.key == s.machine(id) && m.online)
    {
        close(s, tx);
        s.dispatch(&format!("terminal:{id}"), tx);
        return;
    }
    if let Some(entry) = s.environments.remote.get(id) {
        let (hub, name) = (entry.hub.clone(), entry.name.clone());
        s.environments.connected = Some(format!("{name} · {}", entry.session.title));
        terminal::open_via(s, &hub, &name, id, tx);
    }
}

fn entries(s: &State) -> Vec<(&Session, &str, Option<&str>)> {
    let ui = &s.environments;
    let mut list = Vec::new();
    for session in s.sessions.iter().filter(|s| active(s)) {
        if let Some(host) = ui
            .hosts
            .iter()
            .find(|h| h.key == s.machine(&session.id) && h.online)
        {
            list.push((session, host.name.as_str(), None));
        }
    }
    for remote in ui.remote.values() {
        if list
            .iter()
            .any(|(session, ..)| session.id == remote.session.id)
        {
            continue;
        }
        let hub = ui
            .hosts
            .iter()
            .find(|h| h.key == remote.hub)
            .map_or("Hub", |h| h.name.as_str());
        list.push((&remote.session, remote.name.as_str(), Some(hub)));
    }
    list.sort_by(|a, b| {
        b.0.last_activity
            .cmp(&a.0.last_activity)
            .then_with(|| a.0.id.cmp(&b.0.id))
    });
    list
}

pub(super) fn view(s: &State) -> El {
    let t = &s.theme;
    let connected = s.environments.connected.as_deref();
    let mut head = row()
        .w_full()
        .center_y()
        .gap(8.)
        .child(title(connected.unwrap_or("Running terminals"), t))
        .child(spring());
    if connected.is_none() {
        head = head.child(
            button("terminals-refresh", "Refresh", t)
                .px(4.)
                .child(label("Refresh", 13., 400., t.working))
                .on_press(refresh),
        );
    }
    head = head.child(
        pill(
            "terminals-close",
            if connected.is_some() {
                "Detach"
            } else {
                "Close"
            },
            t,
            false,
            true,
        )
        .on_press(close),
    );
    let mut body = col().w_full().gap(12.).child(head);
    if connected.is_some() {
        let shell = terminal::render_via(s)
            .unwrap_or_else(|| label("The connection was closed.", 13., 400., t.muted));
        return body.h_full().child(
            col()
                .w_full()
                .grow(1.)
                .min_h(0.)
                .clip_rounded(8.)
                .child(shell),
        );
    }
    body=body.child(label("Reconnect to a running terminal. Other connected clients share the same shell and input.",12.,400.,t.dim).wrap());
    let rows = entries(s);
    if rows.is_empty() {
        let text = if s.environments.pending > 0 {
            "Checking environments…"
        } else {
            "No running terminals found."
        };
        body = body.child(label(text, 13., 400., t.muted));
    }
    for (session, name, via) in rows {
        let title = format!("{name} · {}", session.title);
        let id = session.id.clone();
        let kind = via.map_or_else(|| "Direct".to_string(), |hub| format!("via {hub}"));
        let item = button(format!("terminals-open-{id}"), &title, t)
            .w_full()
            .h(48.)
            .px(8.)
            .gap(8.)
            .child(
                col()
                    .grow(1.)
                    .min_w(0.)
                    .shrink()
                    .gap(2.)
                    .child(label(&title, 13., 500., t.text).truncate())
                    .child(mono(&session.cwd, 11.5, t.muted).truncate()),
            )
            .child(label(kind, 12., 400., t.muted))
            .on_press(move |s: &mut State, tx: &mut Tx| connect(s, &id, tx));
        body = body.child(item);
    }
    body
}
