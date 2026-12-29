use super::*;

#[derive(Clone)]
struct Drag {
    source: Scope,
    id: u64,
}

pub(in crate::pages) fn card(s: &State, item: &Issue, list: bool) -> El {
    let t = &s.theme;
    let id = item.id;
    let hue = match item.stage.as_str() {
        "done" => t.idle,
        "doing" => t.working,
        "review" => t.waiting,
        "ready" => t.accent,
        _ => t.dim,
    };
    let mut meta = line()
        .w_full()
        .gap(6.)
        .child(el().size(9., 9.).radius(6.).fill(c(hue)))
        .child(mono(format!("SAT-{id}"), t.meta_font, t.muted).truncate());
    if let Some(parent) = item.parent {
        meta = meta.child(hint(t, &format!("↳ {parent}")));
    }
    let mut tags = line().gap(4.).clip_x();
    if item.priority != "none" {
        tags = tags.child(chip(
            t,
            &item.priority,
            match item.priority.as_str() {
                "urgent" => t.error,
                "high" => t.waiting,
                _ => t.muted,
            },
        ));
    }
    for tag in &item.labels {
        tags = tags.child(chip(t, tag, t.accent));
    }
    if !item.assignee.is_empty() {
        tags = tags.child(chip(t, &item.assignee, t.idle));
    }
    let progress = s.pages.spaces.team.progress.get(&id).map(|(done, total)| {
        hint(t, &format!("{done}/{total} sub-issues done")).key(format!("shared-progress-{id}"))
    });
    let title = label(&item.title, 13., 500., t.text);
    let node = if list {
        let summary = if let Some(progress) = progress {
            col().min_w(0.).child(title.truncate()).child(progress)
        } else {
            title.truncate()
        };
        line()
            .w_full()
            .h(46.)
            .px(10.)
            .child(meta.w(119.))
            .child(flex(summary))
            .child(tags.max_w_frac(0.43))
    } else {
        col()
            .w_full()
            .padding(11.)
            .gap(8.)
            .child(meta)
            .child(title.wrap())
            .children(progress)
            .child(tags)
    };
    node.key(format!("shared-issue-{id}"))
        .role("button")
        .label(&item.title)
        .focusable(true)
        .radius(9.)
        .border(1., c(t.border))
        .fill(c(t.elevated))
        .hover(c(t.hover))
        .drag_payload(Drag {
            source: Scope::current(s),
            id,
        })
        .on_press(move |s: &mut State, tx: &mut Tx| inspect(s, id, tx))
}

fn board(s: &State) -> El {
    let team = &s.pages.spaces.team;
    let t = &s.theme;
    let mut grid = if team.list {
        scroll("shared-list").padding(14.)
    } else {
        flex(
            row()
                .key("shared-columns")
                .padding(14.)
                .w_full()
                .gap(12.)
                .scroll_x(),
        )
    };
    if team.list && team.visible().next().is_none() {
        let message = if team.board.issues.is_empty() {
            "No issues yet"
        } else {
            "No matching issues"
        };
        return grid.child(hint(t, message).key("shared-empty").padding(14.));
    }
    for (stage, title) in STAGES {
        let items = team.visible().filter(|i| i.stage == stage);
        let count = items.clone().count();
        if team.list && count == 0 {
            continue;
        }
        let header = line()
            .w_full()
            .h(43.)
            .px(11.)
            .child(label(title, 13., 600., t.text))
            .child(chip(t, count.to_string(), t.muted))
            .child(spring())
            .child(
                tool(t, format!("shared-add-{stage}"), "plus", "New issue")
                    .size(23., 23.)
                    .on_press(move |s: &mut State, tx: &mut Tx| create(s, stage, tx)),
            );
        let group = col()
            .key(format!("shared-stage-{stage}"))
            .child(header)
            .on_payload_drop_as(move |s: &mut State, drag: &Drag, _, tx| {
                if s.pages.spaces.valid_source(&drag.source) {
                    move_issue(s, drag.id, stage, tx);
                }
            });
        let content = col()
            .w_full()
            .gap(if team.list { 3. } else { 8. })
            .children(items.map(|i| card(s, i, team.list)));
        grid = grid.child(if team.list {
            group.w_full().child(content)
        } else {
            group
                .w(0.)
                .min_w(210.)
                .grow(1.)
                .h_full()
                .radius(12.)
                .fill(c(t.text).alpha(0.04))
                .child(flex(
                    content
                        .px(8.)
                        .pb(8.)
                        .key(format!("shared-scroll-{stage}"))
                        .scroll(ScrollSpec::default()),
                ))
        });
    }
    grid
}

fn edit(s: &State, d: &Draft) -> El {
    let t = &s.theme;
    let issue = &d.item;
    let team = &s.pages.spaces.team;
    let id = issue.id;
    let mut content = col().w_full().gap(10.).child(
        input(t, "issue-title", "Title", &d.title, |s| &mut draft(s).title)
            .w_full()
            .on_submit(|s: &mut State, tx: &mut Tx| save(s, false, tx)),
    );
    let mut stages = row().key("issue-stages").w_full().gap(3.).scroll_x();
    for (value, name) in STAGES {
        stages = stages.child(
            button(t, format!("issue-{value}"), name, issue.stage == value)
                .on_press(move |s: &mut State| draft(s).item.stage = value.into()),
        );
    }
    let person = if issue.assignee.is_empty() {
        "Unassigned"
    } else {
        &issue.assignee
    };
    let parent = issue
        .parent
        .map(|n| format!("Parent · SAT-{n}"))
        .unwrap_or_else(|| "No parent".into());
    let mut properties = line()
        .w_full()
        .flex_wrap()
        .child(
            button(t, "issue-owner", person, !issue.assignee.is_empty()).on_press(
                |s: &mut State| {
                    let team = &s.pages.spaces.team;
                    let name = cycle(
                        std::iter::once("").chain(team.board.members.iter().map(String::as_str)),
                        &team.draft.as_ref().unwrap().item.assignee,
                    );
                    draft(s).item.assignee = name;
                },
            ),
        )
        .child(
            button(
                t,
                "issue-priority",
                &format!("Priority · {}", issue.priority),
                issue.priority != "none",
            )
            .on_press(|s: &mut State| {
                let d = draft(s);
                d.item.priority = cycle(PRIORITIES, &d.item.priority);
            }),
        )
        .child(
            button(t, "issue-parent", &parent, issue.parent.is_some()).on_press(|s: &mut State| {
                let team = &s.pages.spaces.team;
                let current = &team.draft.as_ref().unwrap().item;
                let mut candidates = std::iter::once(None).chain(
                    team.board
                        .issues
                        .iter()
                        .filter(|item| item.id != current.id)
                        .map(|item| Some(item.id)),
                );
                candidates.find(|p| *p == current.parent);
                let parent = candidates.next().flatten();
                draft(s).item.parent = parent;
            }),
        );
    if let Some(parent) = issue.parent
        && !d.dirty()
    {
        properties = properties.child(
            button(t, "issue-open-parent", "Open parent", false)
                .on_press(move |s: &mut State, tx: &mut Tx| inspect(s, parent, tx)),
        );
    }
    content = content
        .child(stages)
        .child(properties)
        .child(
            input(
                t,
                "issue-labels",
                "Labels, comma separated",
                &d.labels,
                |s| &mut draft(s).labels,
            )
            .w_full(),
        )
        .child(
            area(t, "issue-body", "Description", &d.body, |s| {
                &mut draft(s).body
            })
            .h(106.)
            .w_full(),
        );
    if id != 0 {
        let mut actions = line()
            .w_full()
            .flex_wrap()
            .child(primary(t, "issue-docs", "wiki", "Linked docs").on_press(linked))
            .child(hint(t, &format!("Version {}", issue.version)));
        if !d.dirty() {
            actions = actions.child(
                button(t, "issue-child", "Add sub-issue", false)
                    .on_press(move |s: &mut State, tx: &mut Tx| start(s, "backlog", Some(id), tx)),
            );
        }
        if let Some(action) = issue_action(s, d.read()) {
            actions = actions.child(action);
        }
        if !d.dirty() {
            actions = actions.child(
                tool(t, "issue-reload", "refresh", "Refresh issue").on_press(
                    move |s: &mut State, tx: &mut Tx| {
                        // Load the latest board, then reopen the refreshed issue.
                        refresh(s, id, tx);
                    },
                ),
            );
        }
        content = content.child(actions);
        if !d.dirty() {
            for child in team
                .board
                .issues
                .iter()
                .filter(|item| item.parent == Some(id))
            {
                let target = child.id;
                content = content.child(
                    button(
                        t,
                        format!("issue-child-{target}"),
                        &format!("↳ SAT-{target} · {}", child.title),
                        false,
                    )
                    .on_press(move |s: &mut State, tx: &mut Tx| inspect(s, target, tx)),
                );
            }
        }
        content = content.child(rule(t)).child(
            line()
                .w_full()
                .child(flex(label("Discussion", 13., 600., t.text)))
                .child(
                    button(t, "issue-discussion", "Refresh comments", false)
                        .on_press(move |s: &mut State, tx: &mut Tx| discussion(s, id, tx)),
                ),
        );
        for comment in &team.board.comments {
            content = content
                .child(label(byline(comment), 11.5, 500., t.muted))
                .child(
                    label(
                        comment["body"].as_str().unwrap_or_default(),
                        13.,
                        400.,
                        t.text,
                    )
                    .wrap()
                    .selectable(true),
                );
        }
        content = content.child(
            line()
                .w_full()
                .child(flex(
                    area_with(
                        t,
                        "issue-message",
                        "Add a comment",
                        &d.message,
                        |s| &mut draft(s).message,
                        |field| field.on_submit(post),
                    )
                    .h(64.),
                ))
                .child(primary(t, "issue-post", "check", "Post").on_press(post)),
        );
        if !team.board.activity.is_empty() {
            content = content
                .child(rule(t))
                .child(label("Activity", 13., 600., t.text));
            for item in &team.board.activity {
                content = content.child(
                    label(
                        format!(
                            "{} · {}",
                            byline(item),
                            item["summary"].as_str().unwrap_or_default()
                        ),
                        12.,
                        400.,
                        t.muted,
                    )
                    .wrap(),
                );
            }
        }
    }
    let mut controls = line().w_full().flex_wrap();
    if d.conflict {
        controls = controls.child(
            button(t, "issue-copy", "Save as copy", true)
                .on_press(|s: &mut State, tx: &mut Tx| save(s, true, tx)),
        );
    }
    if let Some(error) = &team.error {
        controls = controls.child(label(error, 12., 500., t.error).wrap().w_full());
    }
    if d.discard {
        controls = controls.child(
            button(t, "issue-keep", "Keep editing", false)
                .on_press(|s: &mut State| draft(s).discard = false),
        );
    }
    controls = controls
        .child(spring())
        .child(
            button(
                t,
                "issue-close",
                if d.discard { "Discard edits" } else { "Cancel" },
                d.discard,
            )
            .on_press(close),
        )
        .child(
            primary(
                t,
                "issue-save",
                "check",
                if id == 0 { "Create issue" } else { "Save" },
            )
            .on_press(|s: &mut State, tx: &mut Tx| save(s, false, tx)),
        );
    let title = if id == 0 {
        "New issue".into()
    } else {
        format!("SAT-{id}")
    };
    if team.busy {
        content = content.inert();
        controls = controls.inert();
    }
    dialog(t, "issue-edit", &title, content, controls, close)
}

fn byline(item: &Value) -> String {
    let author = item["author"].as_str().unwrap_or("Host");
    let date = item["created"]
        .as_i64()
        .and_then(chrono::DateTime::from_timestamp_millis)
        .map(|date| date.format("%d %b %Y · %H:%M UTC").to_string())
        .unwrap_or_default();
    format!("{author} · {date}")
}

pub(in crate::pages::spaces) fn render(
    s: &State,
    narrow: bool,
    toolbar: Option<El>,
    replacement: Option<El>,
) -> El {
    let t = &s.theme;
    let team = &s.pages.spaces.team;
    let mut top = line().w_full().px(14.).py(8.).flex_wrap().child(
        flex(input(
            t,
            "shared-search",
            if narrow {
                "Search issues"
            } else {
                "Search issues, people or labels"
            },
            &team.filters.query,
            |s| &mut s.pages.spaces.team.filters.query,
        ).on_submit(filtered))
        .min_w(120.),
    );
    {
        let name = match team.filters.person.as_deref() {
            None => "Assignee",
            Some("") => "Unassigned",
            Some(name) => name,
        };
        let filtered = team.filters.person.is_some()
            || !team.filters.priority.is_empty()
            || !team.filters.label.is_empty()
            || !team.filters.query.text.is_empty();
        let priority = if team.filters.priority.is_empty() {
            "Priority"
        } else {
            &team.filters.priority
        };
        let label = if team.filters.label.is_empty() {
            "Label"
        } else {
            &team.filters.label
        };
        top = top
            .child(
                button(t, "shared-person", name, team.filters.person.is_some()).on_press(
                    |s: &mut State| {
                        let team = &mut s.pages.spaces.team;
                        let mut people = std::iter::once(None)
                            .chain(std::iter::once(Some("")))
                            .chain(team.board.members.iter().map(|name| Some(name.as_str())));
                        people.find(|name| *name == team.filters.person.as_deref());
                        team.filters.person = people.next().flatten().map(str::to_owned);
                    },
                ),
            )
            .child(
                button(
                    t,
                    "shared-priority",
                    priority,
                    !team.filters.priority.is_empty(),
                )
                .on_press(|s: &mut State| {
                    let filters = &mut s.pages.spaces.team.filters;
                    filters.priority =
                        cycle(std::iter::once("").chain(PRIORITIES), &filters.priority);
                }),
            )
            .child(
                button(t, "shared-label", label, !team.filters.label.is_empty()).on_press(
                    |s: &mut State| {
                        let team = &mut s.pages.spaces.team;
                        let labels = team
                            .board
                            .issues
                            .iter()
                            .flat_map(|issue| issue.labels.iter().map(String::as_str))
                            .collect::<std::collections::BTreeSet<_>>();
                        team.filters.label =
                            cycle(std::iter::once("").chain(labels), &team.filters.label);
                    },
                ),
            );
        if filtered {
            top = top.child(
                tool(t, "shared-clear", "x", "Clear filters")
                    .on_press(|s: &mut State| s.pages.spaces.team.filters = Filters::default()),
            );
        }
    }
    top = top
        .child(
            button(
                t,
                "shared-layout",
                if team.list { "Kanban" } else { "List" },
                false,
            )
            .on_press(|s: &mut State| s.pages.spaces.team.list ^= true),
        )
        .child(tool(t, "shared-refresh", "refresh", "Refresh shared tasks").on_press(load))
        .child(
            primary(
                t,
                "shared-create",
                "plus",
                if narrow { "New" } else { "New issue" },
            )
            .on_press(|s: &mut State, tx: &mut Tx| create(s, "backlog", tx)),
        );
    let mut page = flex(col().w_full()).child(top).child(rule(t));
    if let Some(error) = team.error.as_ref().or(team.sync_error.as_ref()) {
        page = page.child(label(error, 12., 500., t.error).wrap().padding(12.));
    }
    if let Some(toolbar) = toolbar {
        page = page.child(toolbar);
    }
    page = page.child(replacement.unwrap_or_else(|| board(s)));
    if let Some(draft) = &team.draft {
        page = page.child(edit(s, draft));
    }
    page
}
