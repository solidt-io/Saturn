use super::*;
use organize::Action;

pub(super) enum Menu {
    Hosts,
    Sort,
    Display,
    Project(String),
    Thread(String),
    Selection,
    Folder(String),
}
enum Command {
    Host(Option<String>),
    Created(bool),
    Folders(bool),
    Flat,
    Customize,
    Empty,
    Terminals,
    Organize(Vec<String>, Action),
    EditFolder(Vec<String>, organize::Folder),
    RemoveFolder(Vec<String>),
    Open(String),
    Transfer(String),
    Process(String, crate::environments::Process),
    RemoveProject(String),
    Copy(String),
    Link(String),
    Task(String, String),
    Dispatch(String),
}

pub(super) fn show(s: &mut State, menu: Menu, y: f32, tx: &mut Tx) {
    s.sidebar.menu = Some((menu, y));
    tx.focus("rail-menu", false);
}

fn perform(s: &mut State, command: &Command, tx: &mut Tx) {
    s.sidebar.menu = None;
    match command {
        Command::Host(host) => s.sidebar.host = host.clone(),
        Command::Created(created) => {
            s.sidebar.saved.by_created = *created;
            s.sidebar.dirty = true;
        }
        Command::Customize => return layout::open(s, tx),
        Command::Flat => {
            s.sidebar.dirty = true;
            s.sidebar.saved.mode_set = true;
            s.sidebar.saved.mode = if s.sidebar.saved.mode == Mode::Flat {
                Mode::Projects
            } else {
                Mode::Flat
            }
        }
        Command::Terminals => {
            s.sidebar.dirty = true;
            s.sidebar.saved.show_terminals = !s.sidebar.saved.show_terminals;
        }
        Command::Empty => {
            s.sidebar.dirty = true;
            s.sidebar.saved.hide_empty = !s.sidebar.saved.hide_empty;
        }
        Command::Folders(collapse) => {
            let keys: Vec<_> = model::groups(s).0.into_iter().map(|g| g.key).collect();
            s.sidebar.dirty = true;
            for key in keys {
                let key = organize::section(s, &key);
                if *collapse {
                    s.sidebar.saved.folded.insert(key);
                } else {
                    s.sidebar.saved.folded.remove(&key);
                }
            }
        }
        Command::Organize(ids, action) => return organize::run(s, ids, *action, tx),
        Command::EditFolder(ids, folder) => {
            return schedule::open(s, ids.clone(), Some(folder), false, tx);
        }
        Command::RemoveFolder(ids) => return organize::assign(s, ids, None, tx),
        Command::Open(id) => return s.open(id, tx),
        Command::Transfer(id) => return crate::environments::send(s, id, tx),
        Command::Process(id, action) => {
            return crate::environments::confirm_process(s, id, *action, tx);
        }
        Command::RemoveProject(id) => return crate::environments::remove_project(s, id, tx),
        Command::Copy(value) => return tx.copy(value),
        Command::Link(url) => return crate::browser::link(s, url, tx),
        Command::Task(session, id) => return crate::pages::open_task(s, session, id, tx),
        Command::Dispatch(name) => return s.dispatch(name, tx),
    }
    reset(tx);
}

fn actions(s: &State, ids: Vec<String>) -> Vec<(String, Command)> {
    let mut list = vec![];
    let mut add =
        |name: &str, action| list.push((name.to_owned(), Command::Organize(ids.clone(), action)));
    let rows = ids
        .iter()
        .filter_map(|id| organize::find(s, id))
        .collect::<Vec<_>>();
    let saved = &s.sidebar.saved;
    let keys = rows.iter().map(|r| organize::key(s, r)).collect::<Vec<_>>();
    let active = organize::on_screen(s);
    if let [row] = rows.as_slice() {
        if let Some(i) = saved.pinned.iter().position(|k| *k == keys[0]) {
            add("Unpin session", Action::Pin(false));
            if i > 0 {
                add("Move pin up", Action::Move(-1));
            }
            if i + 1 < saved.pinned.len() {
                add("Move pin down", Action::Move(1));
            }
        } else {
            add("Pin session", Action::Pin(true));
        }
        if row.kind == SessionKind::Agent && !active.contains(&row.id) {
            let read = organize::seen(s, row)
                && crate::view::members(s, row)
                    .into_iter()
                    .all(|r| organize::seen(s, r));
            add(
                if read {
                    "Mark as unread"
                } else {
                    "Mark as read"
                },
                Action::Mark(!read),
            );
        }
    } else {
        add("Pin selected", Action::Pin(true));
        add("Unpin selected", Action::Pin(false));
        add("Mark as read", Action::Mark(true));
        if ids.iter().any(|id| !active.contains(id)) {
            add("Mark as unread", Action::Mark(false));
        }
    }
    if !rows.iter().any(|row| organize::needs_response(s, row))
        && keys.iter().any(|k| !saved.snoozed.contains_key(k))
    {
        add("Snooze…", Action::Snooze);
    }
    if keys.iter().any(|k| saved.snoozed.contains_key(k)) {
        add("Wake now", Action::Wake);
    }
    add("Group threads…", Action::Group);
    if keys.iter().any(|k| saved.groups.contains_key(k)) {
        add("Remove from group", Action::Ungroup);
    }
    list
}

fn items(s: &State, menu: &Menu) -> Vec<(String, Command)> {
    let checked = |yes, title: &str| {
        if yes {
            format!("✓  {title}")
        } else {
            title.to_owned()
        }
    };
    let ui = &s.sidebar;
    match menu {
        Menu::Hosts => {
            let hosts = if s.sample {
                sample::HOSTS.to_vec()
            } else {
                s.machines.iter().map(|m| m.name.as_str()).collect()
            };
            let mut list = vec![(
                checked(ui.host.is_none(), "All environments"),
                Command::Host(None),
            )];
            list.extend(hosts.into_iter().map(|h| {
                (
                    checked(ui.host.as_deref() == Some(h), h),
                    Command::Host(Some(h.to_owned())),
                )
            }));
            list
        }
        Menu::Sort => vec![
            (
                checked(ui.saved.by_created, "Newest first"),
                Command::Created(true),
            ),
            (
                checked(!ui.saved.by_created, "Last activity"),
                Command::Created(false),
            ),
        ],
        Menu::Display => vec![
            (
                if model::mode(s) == Mode::Flat {
                    "Group by project"
                } else {
                    "All threads together"
                }
                .into(),
                Command::Flat,
            ),
            ("Customize thread rows…".into(), Command::Customize),
            ("Collapse all".into(), Command::Folders(true)),
            ("Expand all".into(), Command::Folders(false)),
            (
                "Search threads and archives".into(),
                Command::Dispatch("threads".into()),
            ),
            (
                if ui.saved.hide_empty {
                    "Show empty projects"
                } else {
                    "Hide empty projects"
                }
                .into(),
                Command::Empty,
            ),
            (
                if ui.saved.show_terminals {
                    "Hide standalone terminals"
                } else {
                    "Show standalone terminals"
                }
                .into(),
                Command::Terminals,
            ),
            ("Plugins…".into(), Command::Dispatch("plugins".into())),
        ],
        Menu::Project(id) => {
            let mut list = vec![
                (
                    "New thread".into(),
                    Command::Dispatch(format!("new_thread:{id}")),
                ),
                (
                    "Open project".into(),
                    Command::Dispatch(format!("project:{id}")),
                ),
            ];
            if !s.sample
                && let Some(group) = model::groups(s)
                    .0
                    .into_iter()
                    .find(|group| group.key == *id)
            {
                for project in group.projects {
                    if project == "wiki" {
                        continue;
                    }
                    let Some(machine) = s.machines.iter().find(|m| m.key == s.machine(project))
                    else {
                        continue;
                    };
                    list.push((
                        format!("Remove project from {}…", machine.name),
                        Command::RemoveProject(project.into()),
                    ));
                }
            }
            list
        }
        Menu::Selection => {
            let mut ids = ui.org.selected.iter().cloned().collect::<Vec<_>>();
            let order = visible(s);
            ids.sort_by_cached_key(|id| order.iter().position(|k| k == id).unwrap_or(usize::MAX));
            actions(s, ids)
        }
        Menu::Folder(id) => {
            let mut keys = vec![];
            let mut group = None;
            for (key, g) in &ui.saved.groups {
                if g.id == *id {
                    keys.push(key.clone());
                    group = Some(g.clone());
                }
            }
            if let Some(g) = group {
                vec![
                    ("Edit group…".into(), Command::EditFolder(keys.clone(), g)),
                    ("Ungroup all".into(), Command::RemoveFolder(keys)),
                ]
            } else {
                vec![]
            }
        }
        Menu::Thread(id) => {
            let mut list = vec![("Open thread".into(), Command::Open(id.clone()))];
            list.extend(actions(s, vec![id.clone()]));
            if let Some(session) = s.sessions.iter().find(|r| r.id == *id) {
                if session.view == SessionView::Chat {
                    list.push((
                        "Copy thread".into(),
                        Command::Copy(crate::chat::links::uri(s, session)),
                    ));
                }
                if !s.sample && session.view == saturn_base::protocol::SessionView::Chat {
                    list.push(("Send to machine…".into(), Command::Transfer(id.clone())));
                }
                list.push((
                    "Copy thread title".into(),
                    Command::Copy(session.title.clone()),
                ));
                if let Some(branch) = &session.branch {
                    list.push(("Copy branch name".into(), Command::Copy(branch.clone())));
                }
                if !s.sample {
                    let refs = references::lookup(s, session);
                    if let Some(pull) = refs.pull
                        && let Some(url) = pull.url
                    {
                        list.push((
                            format!("Open PR #{}", pull.number),
                            Command::Link(url.to_owned()),
                        ));
                    }
                    for issue in refs.issues {
                        list.push((
                            format!("Open issue #{}", issue.number),
                            Command::Link(issue.url.clone()),
                        ));
                    }
                    for task in refs.tasks {
                        list.push((
                            format!("Open task {}", task.id),
                            Command::Task(id.clone(), task.ref_.clone()),
                        ));
                    }
                    use crate::environments::Process;
                    list.push(("Rename…".into(), Command::Dispatch(format!("rename:{id}"))));
                    let (name, action) = if session.status == SessionStatus::Exited {
                        ("Restart…", Process::Restart)
                    } else {
                        ("Stop thread…", Process::Stop)
                    };
                    list.push((name.into(), Command::Process(id.clone(), action)));
                    list.push((
                        "Archive…".into(),
                        Command::Process(id.clone(), Process::Archive),
                    ));
                }
            }
            list.push(("Settle…".into(), Command::Dispatch(format!("settle:{id}"))));
            list
        }
    }
}

pub(super) fn render(s: &State, menu: &Menu, y: f32, height: f32) -> El {
    let t = &s.theme;
    let items = items(s, menu);
    let y = y.clamp(6., (height - 29. * items.len() as f32 - 18.).max(6.));
    col()
        .key("rail-menu")
        .role("menu")
        .focusable(true)
        .pin(None, Some(y), Some(9.), None)
        .w(224.)
        .max_h((height - 12.).max(40.))
        .scroll(ScrollSpec::default())
        .max_w_frac(0.94)
        .padding(5.)
        .radius(12.)
        .fill(c(t.elevated))
        .border(1., c(t.border))
        .on_any_press(|s: &mut State, _, p, _| {
            if p.x < 0. || p.y < 0. || p.x > p.w || p.y > p.h {
                s.sidebar.menu = None;
            }
        })
        .on_key(|s: &mut State, event, _| {
            if event.key == Key::Escape {
                s.sidebar.menu = None;
                true
            } else {
                false
            }
        })
        .children(items.into_iter().enumerate().map(|(i, (name, command))| {
            button(format!("rail-option-{i}"), &name)
                .h(29.)
                .px(9.)
                .w_full()
                .child(label(name, t.sidebar_font, 400., t.text).truncate())
                .on_press(move |s: &mut State, tx: &mut Tx| perform(s, &command, tx))
        }))
}
