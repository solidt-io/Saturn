use super::*;

pub(super) fn ago(time: i64) -> String {
    match (now() - time).max(0) / 60_000 {
        0 => "now".into(),
        m @ 1..60 => format!("{m}m"),
        m @ 60..1440 => format!("{}h", m / 60),
        m => format!("{}d", m / 1440),
    }
}

// Same name-derived HSL hue, saturation (58%) and lightness (64%) as the
// desktop project monogram, including casing from the individual machine.
fn monogram(name: &str) -> El {
    let mut initials = name
        .split(|c: char| !c.is_alphanumeric())
        .filter_map(|s| s.chars().next())
        .take(2)
        .collect::<String>();
    if initials.chars().count() < 2 {
        initials = name.chars().take(2).collect();
    }
    let h = name.chars().fold(0, |sum, c| (sum * 31 + c as u32) % 360) as f32 / 30.;
    let channel = |offset: f32| {
        let k = (h + offset) % 12.;
        ((0.64 - 0.58 * 0.36 * (k - 3.).min(9. - k).clamp(-1., 1.)) * 255.).round() as u32
    };
    let color = channel(0.) << 16 | channel(8.) << 8 | channel(4.);
    label(initials.to_uppercase(), 11., 600., color)
}

fn line(height: f32) -> El {
    row().w_full().h(height).center_y().gap(6.)
}

pub(super) fn draft_entries(s: &State) -> Vec<crate::view::drafts::Entry<'_>> {
    if s.sidebar.filter.is_some() {
        return vec![];
    }
    let query = s.sidebar.input.text.trim().to_lowercase();
    let mut list = crate::view::drafts::visible(s);
    list.retain(|d| {
        s.sidebar
            .host
            .as_ref()
            .is_none_or(|h| h == model::host(s, &d.project.id))
            && (query.is_empty()
                || d.project.name.to_lowercase().contains(&query)
                || d.row.text.to_lowercase().contains(&query))
    });
    list
}

pub(super) fn drafts(s: &State) -> Option<El> {
    let t = &s.theme;
    let list = draft_entries(s);
    if list.is_empty() {
        return None;
    }
    let collapsed = s.sidebar.saved.folded.contains("drafts");
    let title = format!("Drafts ({})", list.len());
    let mut block = col().key("rail-drafts").w_full().gap(2.).child(
        button("rail-drafts-toggle", &title)
            .w_full()
            .h(28.)
            .gap(6.)
            .px(8.)
            .child(icon("pencil", 14., t.muted))
            .child(label(title, 13., 550., t.text))
            .child(spring())
            .child(icon(
                if collapsed { "chev-r" } else { "chev-d" },
                12.,
                t.muted,
            ))
            .on_press(|s: &mut State| toggle(s, "drafts")),
    );
    if !collapsed {
        for (i, d) in list.into_iter().enumerate() {
            let key = d.row.id().to_owned();
            let discard = key.clone();
            let mut context = format!("{} · {}", d.project.name, model::host(s, &d.project.id));
            if d.side.is_some() {
                context.push_str(" · Side chat");
            }
            if d.row.plan {
                context.push_str(" · Plan");
            }
            let text = d
                .row
                .text
                .trim()
                .lines()
                .next()
                .unwrap_or("")
                .chars()
                .take(180)
                .collect::<String>();
            let title = format!("Open draft in {context}");
            let entry = button(format!("rail-draft-open-{i}"), title)
                .min_w(0.)
                .grow(1.)
                .h(42.)
                .px(8.)
                .child(
                    col()
                        .grow(1.)
                        .min_w(0.)
                        .gap(2.)
                        .child(label(context, 11., 500., t.muted).truncate())
                        .child(label(text, 13., 450., t.text).truncate()),
                )
                .on_press(move |s: &mut State, tx: &mut Tx| crate::view::drafts::open(s, &key, tx));
            block = block.child(
                line(42.)
                    .child(intent::hint(s, &format!("rail-draft-open-{i}"), entry))
                    .child(
                        tool(
                            format!("rail-draft-discard-{i}"),
                            "x",
                            format!("Discard draft in {}", d.project.name),
                            14.,
                            t.muted,
                        )
                        .on_press(move |s: &mut State, tx: &mut Tx| {
                            organize::discard(s, &discard, tx)
                        }),
                    ),
            );
        }
    }
    Some(block)
}

fn card(s: &State, session: &Session, children: usize) -> El {
    let t = &s.theme;
    let id = session.id.clone();
    let on = s.page.is_empty() && s.workspace_session().is_some_and(|root| root.id == id);
    let pressing = model::pressing(s, session);
    let status = Activity::of_tab(s, pressing);
    let machine = s.machine(&id);
    let remote =
        !machine.is_empty() || s.sample && sample::host(&session.project_id) != sample::HOSTS[0];
    let online = s.sample || s.machines.iter().any(|m| m.key == machine && m.online);
    let unread = !organize::seen(s, pressing);
    let failed = pressing.status == SessionStatus::Exited
        && pressing.exit_code.is_some_and(|code| code != 0);
    let background = s
        .sidebar
        .org
        .background
        .get(&pressing.id)
        .copied()
        .unwrap_or_default();
    let loud = online && (status != Activity::Idle || unread || failed || background > 0);
    let selected = s.sidebar.org.selected.contains(&id);
    let project = s
        .projects
        .iter()
        .find(|p| p.id == session.project_id)
        .map_or(session.repo.as_str(), |p| p.name.as_str());
    let meta = t.meta_font + 0.5;
    use layout::Field::*;
    let (tabs, terminals) = if s.sample {
        let n = sample::terminals(&id);
        (n + 1, n)
    } else {
        crate::view::sidebar_tabs(s, session)
    };
    let refs = references::lookup(s, session);
    let issue = refs.label();
    let has_draft = crate::chat::has_draft(s, session);
    let layout = s.sidebar.saved.layout.visible(|field| match field {
        Environment | EnvironmentIcon => remote,
        Branch | BranchIcon => session.branch.is_some(),
        Terminals => terminals > 0,
        Subagents => children > 0,
        PullRequest => refs.pull.is_some(),
        Issues => issue.is_some(),
        Agents => session.agent.is_some(),
        _ => true,
    });
    let mut bands = Vec::with_capacity(3);
    for (index, fields) in layout.into_iter().enumerate() {
        let Some(fields) = fields else {
            continue;
        };
        let title = fields.iter().any(|f| f.title());
        let wrap = fields.contains(&Wrap);
        let mut height = if title { 20_f32 } else { 17. };
        if fields.contains(&Terminals) && terminals > 1 {
            height = height.max(34.);
        }
        if remote
            && fields
                .iter()
                .any(|f| matches!(f, Environment | EnvironmentIcon))
        {
            height = height.max(20.);
        }
        let mut band = if wrap {
            row().w_full().min_h(height).center_y().gap(6.)
        } else {
            line(height)
        };
        band = band.key(format!("rail-band-{id}-{index}"));
        if title {
            band = band.pb(2.);
        }
        for field in fields {
            band = match field {
                ProjectIcon => band.child(monogram(project)),
                ProjectName => band.child(label(project, meta, 400., t.muted).truncate()),
                Spacer => band.child(spring()),
                Time => {
                    if let Some(at) = s.sidebar.saved.snoozed.get(&organize::key(s, session)) {
                        use chrono::TimeZone;
                        if let Some(date) = chrono::Local.timestamp_millis_opt(*at).single() {
                            band = band.child(label(
                                date.format("%a %H:%M").to_string(),
                                t.meta_font,
                                500.,
                                t.accent,
                            ));
                        }
                    } else if loud {
                        let caption = if s.sidebar.org.questions.contains(&pressing.id) {
                            "Question"
                        } else if s.waiting.contains(&pressing.id)
                            || crate::settings::packages::mcp::waiting(s, &pressing.id) > 0
                        {
                            "Approval"
                        } else if crate::chat::limited(s, &pressing.id) {
                            "Limit reached"
                        } else if failed {
                            "Failed"
                        } else if background > 0 && status != Activity::Working {
                            "Background"
                        } else if unread && status != Activity::Working {
                            "Done"
                        } else {
                            status.label()
                        };
                        let color = if failed { t.error } else { status.color(t) };
                        band = band
                            .child(dot(t, color))
                            .child(label(caption, meta, 500., color).mr(19.));
                    } else if !on {
                        band = band.child(
                            label(ago(session.last_activity), t.meta_font, 400., t.dim)
                                .group_opacity(1., 0.),
                        );
                    }
                    band
                }
                Title | Wrap => {
                    if has_draft {
                        band = band.child(
                            icon("pencil", 13., t.accent)
                                .key(format!("rail-draft-marker-{id}"))
                                .label("Unsent draft"),
                        );
                    }
                    let text = label(
                        &session.title,
                        t.sidebar_font,
                        if unread {
                            600.
                        } else if on {
                            500.
                        } else {
                            400.
                        },
                        if on || loud { t.text } else { t.muted },
                    );
                    let text = if field == Wrap {
                        text.wrap().max_lines(2)
                    } else {
                        text.truncate()
                    };
                    band = band.child(text.grow(1.));
                    if tabs > 1 {
                        band =
                            band.child(label(format!("{tabs} tabs"), t.meta_font, 400., t.muted));
                    }
                    band
                }
                Environment | EnvironmentIcon if remote => {
                    band = band.child(
                        el().size(20., 20.)
                            .center()
                            .child(icon("laptop", 16., t.muted)),
                    );
                    if field == Environment {
                        band = band.child(
                            label(model::host(s, &session.project_id), meta, 400., t.muted)
                                .truncate()
                                .shrink()
                                .min_w(0.),
                        );
                    }
                    band
                }
                Branch | BranchIcon if session.branch.is_some() => {
                    let mut branch = row()
                        .gap(4.)
                        .center_y()
                        .shrink()
                        .min_w(0.)
                        .clip_x()
                        .child(icon("branch", 13., t.muted));
                    if field == Branch
                        && let Some(name) = &session.branch
                    {
                        branch = branch
                            .child(label(name, meta, 400., t.muted).shrink().min_w(0.).clip_x());
                    }
                    band.child(branch)
                }
                Issues if issue.is_some() => band.child(
                    label(issue.as_deref().unwrap_or_default(), meta, 500., t.accent)
                        .min_w(12.)
                        .shrink()
                        .truncate(),
                ),
                PullRequest => {
                    if let Some(pr) = &refs.pull {
                        let color = match pr.ci {
                            Some(CiState::Success) => t.idle,
                            Some(CiState::Failure) => t.error,
                            Some(CiState::Pending) => t.waiting,
                            None => t.muted,
                        };
                        band = band.child(
                            row()
                                .center_y()
                                .gap(4.)
                                .shrink()
                                .min_w(22.)
                                .clip_x()
                                .child(dot(t, color))
                                .child(
                                    label(format!("PR #{}", pr.number), meta, 400., t.muted)
                                        .truncate(),
                                ),
                        );
                    }
                    band
                }
                Terminals if terminals > 0 => {
                    let mut count = col().gap(2.).child(icon("terminal", 13., t.muted));
                    if terminals > 1 {
                        count = count.child(label(terminals.to_string(), meta, 400., t.muted));
                    }
                    band.child(count)
                }
                Subagents if children > 0 => band.child(
                    row()
                        .center_y()
                        .gap(2.)
                        .child(icon("sparkle", 12., t.muted))
                        .child(label(children.to_string(), meta, 400., t.muted)),
                ),
                Agents => {
                    if let Some(agent) = &session.agent {
                        band = band.child(
                            row()
                                .shrink()
                                .min_w(0.)
                                .max_w_frac(0.42)
                                .clip_x()
                                .child(label(agent, meta, 400., t.dim)),
                        );
                    }
                    band
                }
                _ => band,
            };
        }
        bands.push(band);
    }
    if let Some(text) = search::snippet(s, session) {
        bands.push(
            label(text, meta, 400., t.muted)
                .key(format!("rail-snippet-{id}"))
                .label(text)
                .wrap()
                .max_lines(2),
        );
    }
    let menu_id = id.clone();
    let settle = action(
        tool(
            format!("rail-settle-{id}"),
            "settle",
            format!("Settle {}", session.title),
            14.,
            t.muted,
        )
        .pin(None, Some(6.), Some(6.), None)
        .h(20.),
        format!("settle:{id}"),
    );
    let mut card = col()
        .key(format!("rail-thread-{id}"))
        .role("button")
        .label(&session.title)
        .focusable(true)
        .ml(12.)
        .px(10.)
        .py(t.thread_padding + 1.)
        .gap(1.)
        .radius(t.thread_radius)
        .hover_group()
        .on_secondary_press(move |s: &mut State, p, tx| {
            let many =
                s.sidebar.org.selected.len() > 1 && s.sidebar.org.selected.contains(&menu_id);
            menus::show(
                s,
                if many {
                    Menu::Selection
                } else {
                    Menu::Thread(menu_id.clone())
                },
                p.y,
                tx,
            )
        })
        .on_press(move |s: &mut State, tx: &mut Tx| organize::select(s, &id, tx));
    if !online {
        card = card.opacity(0.55);
    }
    if !on {
        card = card.hover(Color::WHITE.alpha(0.055));
        if session.status == SessionStatus::Running && status == Activity::Waiting {
            card = card.fill(c(t.waiting).alpha(0.09));
        }
    }
    select(
        intent::card(s, session, drag::card(s, session, card)),
        t,
        on || selected,
    )
    .children(bands)
    .child(if on {
        settle
    } else {
        settle.group_opacity(0., 1.)
    })
}

pub(super) fn toggle(s: &mut State, key: &str) {
    let key = organize::section(s, key);
    s.sidebar.dirty = true;
    if !s.sidebar.saved.folded.remove(&key) {
        s.sidebar.saved.folded.insert(key);
    }
}

fn group_head(s: &State, g: &Group<'_>, project: bool) -> El {
    let t = &s.theme;
    let open = !s
        .sidebar
        .saved
        .folded
        .contains(&organize::section(s, &g.key));
    let key = g.key.clone();
    let id = key.clone();
    let mut head = row()
        .w_full()
        .h(30.)
        .pb(2.)
        .mt(3.)
        .mb(3.)
        .pr(2.)
        .gap(2.)
        .center_y()
        .on_secondary_press(move |s: &mut State, p, tx| {
            menus::show(
                s,
                if project {
                    Menu::Project(id.clone())
                } else {
                    Menu::Display
                },
                p.y,
                tx,
            )
        })
        .child(
            tool(
                format!("rail-fold-{key}"),
                if open { "chev-d" } else { "chev-r" },
                format!("{} {}", if open { "Collapse" } else { "Expand" }, g.name),
                12.,
                t.dim,
            )
            .size(16., 20.)
            .on_press(move |s: &mut State| toggle(s, &key)),
        );
    let key = g.key.clone();
    let name = button(format!("rail-project-{key}"), &g.name)
        .grow(1.)
        .shrink()
        .min_w(0.)
        .child(label(&g.name, t.sidebar_font, 600., t.text).truncate());
    if !project {
        return head.child(name.on_press(move |s: &mut State| toggle(s, &key)));
    }
    head = head
        .child(
            row()
                .size(21., 21.)
                .center()
                .radius(6.)
                .mr(6.)
                .fill(c(t.space).alpha(0.15))
                .child(icon("folder", 14., t.accent)),
        )
        .child(action(name, format!("project:{key}")));
    for phase in [Activity::Waiting, Activity::Working] {
        let n = g
            .sessions
            .iter()
            .filter(|session| Activity::of(s, session) == phase)
            .count();
        if n > 0 {
            head = head.child(
                row()
                    .gap(5.)
                    .px(4.)
                    .center_y()
                    .child(dot(t, phase.color(t)))
                    .child(label(n.to_string(), 11., 400., phase.color(t))),
            );
        }
    }
    if g.hosts.len() > 1 {
        head = head.child(
            row()
                .center_y()
                .children(g.hosts.iter().map(|_| icon("laptop", 16., t.dim))),
        );
    } else if let Some(host) = g.hosts.first().filter(|_| !s.machine(&key).is_empty()) {
        head = head
            .child(icon("laptop", 16., t.dim))
            .child(label(*host, 11., 400., t.dim));
    }
    head.child(action(
        tool(
            format!("rail-compose-{key}"),
            "compose",
            format!("New thread in {}", g.name),
            14.,
            t.dim,
        ),
        format!("new_thread:{key}"),
    ))
}

fn reopen(s: &mut State, machine: &str, id: &str) {
    let owner = machine.to_owned();
    s.request(
        machine,
        "sessions.archive",
        json!({"id":id,"archived":false}),
        move |s, result, tx| match result
            .and_then(|v| serde_json::from_value::<Session>(v).map_err(|e| e.to_string()))
        {
            Ok(session) => {
                let id = session.id.clone();
                s.put_session(&owner, session);
                for rows in s.sidebar.archives.values_mut() {
                    rows.retain(|r| r.id != id);
                }
                s.open(&id, tx);
            }
            Err(error) => s.error = Some(error),
        },
    );
}

pub(super) fn group(s: &State, g: &Group<'_>, children: &HashMap<&str, usize>) -> El {
    let t = &s.theme;
    let project = !g.projects.is_empty();
    let mut block = col().w_full().key(format!("rail-group-{}", g.key));
    if !g.key.is_empty() {
        block = block.child(group_head(s, g, project));
        if s.sidebar
            .saved
            .folded
            .contains(&organize::section(s, &g.key))
        {
            return block;
        }
    }
    block = block.children(organize::entries(s, g).into_iter().map(|entry| {
        match entry {
            organize::Entry::Head(folder, key, n) => organize::header(s, folder, key, n),
            organize::Entry::Thread(session) => card(
                s,
                session,
                children
                    .get(session.id.as_str())
                    .copied()
                    .unwrap_or_default(),
            ),
        }
    }));
    if !project {
        return block;
    }
    if g.sessions.is_empty() {
        block = block.child(action(
            button(format!("rail-start-{}", g.key), "Start a thread")
                .h(21.4)
                .pl(36.)
                .child(label("+ Start a thread", t.small_font, 400., t.dim)),
            format!("new_thread:{}", g.key),
        ));
    }
    let mut archived: Vec<_> = s
        .sidebar
        .archives
        .iter()
        .flat_map(|(machine, rows)| {
            rows.iter()
                .filter(|r| g.projects.contains(&r.project_id.as_str()))
                .map(move |r| (machine, r))
        })
        .collect();
    if !archived.is_empty() {
        let key = format!("settled:{}", g.key);
        let visible = s.sidebar.saved.folded.contains(&organize::section(s, &key));
        let label_text = if archived.iter().all(|(_, r)| r.settled_at.is_some()) {
            "settled"
        } else {
            "archived"
        };
        let title = format!("{} {label_text}", archived.len());
        block = block.child(
            button(format!("rail-{key}"), &title)
                .h(18.)
                .pb(2.)
                .pl(36.)
                .gap(3.)
                .child(icon(
                    if visible { "chev-d" } else { "chev-r" },
                    10.,
                    t.muted,
                ))
                .child(label(title, t.meta_font, 400., t.muted))
                .on_press(move |s: &mut State| toggle(s, &key)),
        );
        if visible {
            archived.sort_by_key(|(_, r)| std::cmp::Reverse(r.last_activity));
            for (machine, r) in archived {
                let machine = machine.clone();
                let id = r.id.clone();
                block = block.child(
                    button(format!("rail-archive-{id}"), &r.title)
                        .ml(12.)
                        .px(10.)
                        .h(30.)
                        .gap(6.)
                        .child(
                            label(&r.title, t.sidebar_font, 400., t.muted)
                                .grow(1.)
                                .truncate(),
                        )
                        .child(label(ago(r.last_activity), 11., 400., t.dim))
                        .on_press(move |s: &mut State| reopen(s, &machine, &id)),
                );
            }
        }
    }
    block
}
