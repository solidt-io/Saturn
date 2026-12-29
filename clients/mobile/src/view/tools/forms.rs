use super::*;
use crate::tools::Form;

const TASK_STAGES: &[&str] = &[
    "backlog",
    "ready",
    "doing",
    "blocked",
    "review",
    "ci",
    "mergeable",
    "done",
];
const ISSUE_STAGES: &[&str] = &["backlog", "ready", "doing", "review", "done"];
const PRIORITIES: &[&str] = &["urgent", "high", "medium", "low", ""];
const URGENCY: &[&str] = &["urgent", "high", "normal", "low", "none"];

fn options(items: &[&str]) -> Vec<(String, String)> {
    items
        .iter()
        .map(|v| {
            (
                (*v).into(),
                if v.is_empty() {
                    "None".into()
                } else {
                    (*v).into()
                },
            )
        })
        .collect()
}

fn projects(s: &State) -> Vec<(String, String)> {
    s.current()
        .into_iter()
        .flat_map(|m| m.projects.values())
        .filter(|p| !matches!(p.id.as_str(), "wiki" | "orchestrator"))
        .map(|p| (p.id.clone(), p.name.clone()))
        .collect()
}

fn edit(form: &Form, t: Ink, name: &'static str, caption: &str, large: bool) -> El {
    let Some(value) = form.fields.get(name) else {
        return el();
    };
    let input = text_input(value, TextStyle::new(16., 400.))
        .key(format!("field-{name}"))
        .label(caption.to_owned())
        .color(t.text)
        .fill(t.panel)
        .radius(11.)
        .padding(12.)
        .w_full()
        .on_edit_opt(move |s: &mut State| s.tools.form.as_mut()?.fields.get_mut(name));
    let input = if large {
        input.wrap().h(115.)
    } else {
        input.single_line().h(48.)
    };
    col().w_full().gap(5.).child(muted(caption, t)).child(input)
}

fn choose(
    form: &Form,
    t: Ink,
    key: &'static str,
    caption: &str,
    values: Vec<(String, String)>,
) -> El {
    let mut list = choices(&format!("choices-{key}"));
    for (i, (value, label)) in values.into_iter().enumerate() {
        list = list.child(button(
            &format!("choice-{key}-{i}"),
            &label,
            t,
            form.get(key) == value,
            move |s, _| {
                if let Some(form) = &mut s.tools.form {
                    if key == "agent" && form.get(key) != value {
                        form.set("model", "");
                    }
                    form.set(key, &value);
                }
            },
        ));
    }
    col().w_full().gap(4.).child(muted(caption, t)).child(list)
}

fn task(s: &State, t: Ink, mut view: El, form: &Form) -> El {
    if form.original["ref"].is_null() {
        view = view.child(choose(form, t, "project", "Project", projects(s)));
    } else {
        view = view.child(hint(field(&form.original, "ref"), t));
    }
    view.child(edit(form, t, "title", "Title", false))
        .child(edit(form, t, "body", "Description", true))
        .child(choose(form, t, "status", "Status", options(TASK_STAGES)))
        .child(choose(form, t, "priority", "Priority", options(PRIORITIES)))
        .child(choose(
            form,
            t,
            "workType",
            "Type",
            options(&["task", "feature", "improvement", "bug"]),
        ))
        .child(edit(form, t, "module", "Area", false))
        .child(edit(
            form,
            t,
            "labels",
            "Labels, separated by commas",
            false,
        ))
        .child(edit(form, t, "due", "Due date · YYYY-MM-DD", false))
        .child(edit(
            form,
            t,
            "blockedBy",
            "Blocked by · task references",
            false,
        ))
        .child(edit(
            form,
            t,
            "subtasks",
            "Add subtasks, one per line",
            true,
        ))
}

fn issue(s: &State, t: Ink, view: El, form: &Form) -> El {
    let members = std::iter::once(("".into(), "Unassigned".into()))
        .chain(
            rows(&s.tools.data["members"])
                .iter()
                .filter_map(Value::as_str)
                .map(|name| (name.into(), name.into())),
        )
        .collect();
    let mut panel = view
        .child(edit(form, t, "title", "Title", false))
        .child(edit(form, t, "body", "Description", true))
        .child(choose(form, t, "stage", "Stage", options(ISSUE_STAGES)))
        .child(choose(form, t, "priority", "Priority", options(URGENCY)))
        .child(choose(form, t, "assignee", "Assigned to", members))
        .child(edit(
            form,
            t,
            "labels",
            "Labels, separated by commas",
            false,
        ));
    if let Some(id) = form.original["id"].as_u64().filter(|id| *id != 0) {
        panel = panel.child(button(
            "issue-child",
            "New subissue",
            t,
            false,
            move |s, _| {
                if s.tools.form.as_ref().is_some_and(Form::changed) {
                    s.tools.error =
                        Some("Save or discard this draft before adding a subissue.".into());
                } else {
                    s.edit_form(Kind::Issue, json!({"parent":id}));
                }
            },
        ));
    }
    panel
}

fn comment(s: &State, t: Ink, mut view: El, form: &Form) -> El {
    view = view.child(rule(t)).child(title("Conversation", t));
    for (index, row) in rows(&s.tools.detail["comments"]).iter().enumerate() {
        view = view.child(
            card(t)
                .key(format!("issue-comment-{index}"))
                .child(hint(
                    format!("{} · {}", field(row, "author"), date(&row["created"])),
                    t,
                ))
                .child(line(field(row, "body"), 15., t.text).selectable(true)),
        );
    }
    view = view
        .child(edit(form, t, "comment", "New comment", true))
        .child(button("issue-comment", "Post comment", t, false, |s, _| {
            s.tools.confirm = Some(Confirm::Comment)
        }))
        .child(title("Activity", t));
    for (index, row) in rows(&s.tools.detail["activity"]).iter().enumerate() {
        view = view.child(
            muted(
                format!(
                    "{} · {} · {}",
                    date(&row["created"]),
                    field(row, "author"),
                    field(row, "summary")
                ),
                t,
            )
            .key(format!("issue-activity-{index}")),
        );
    }
    view
}

fn bot(s: &State, t: Ink, mut view: El, form: &Form) -> El {
    if form.original["id"].is_null() {
        view = view.child(choose(
            form,
            t,
            "role",
            "Role",
            options(&["bot", "orchestrator"]),
        ));
    }
    if form.get("role") == "orchestrator" {
        view = view.child(line(
            "Orchestrators can see chats on this machine and connected Hub environments.",
            14.,
            t.amber,
        ));
    } else if form.original["id"].is_null() {
        view = view.child(choose(form, t, "project", "Project", projects(s)));
    } else {
        view = view.child(hint(format!("Project · {}", form.get("project")), t));
    }
    let agents = s
        .current()
        .into_iter()
        .flat_map(crate::agents::catalog)
        .filter(|a| a.available())
        .map(|a| (a.id.to_owned(), a.label().to_owned()))
        .collect();
    let selected = s
        .current()
        .and_then(|m| crate::agents::find(m, form.get("agent")));
    let schedule = [
        ("0", "Manual"),
        ("1", "Hourly"),
        ("6", "Every 6 h"),
        ("24", "Daily"),
        ("168", "Weekly"),
    ]
    .into_iter()
    .map(|(key, label)| (key.into(), label.into()))
    .collect();
    view = view
        .child(edit(form, t, "name", "Bot name", false))
        .child(choose(form, t, "agent", "Agent", agents))
        .child(crate::view::models::refresh(s, t));
    if let Some(agent) = selected.filter(|a| a.available()) {
        let models = agent
            .models()
            .map(|id| (id.to_owned(), agent.title(id)))
            .collect::<Vec<_>>();
        if !models.is_empty() {
            view = view.child(choose(form, t, "model", "Model", models).key("bot-models"));
        }
    } else {
        let reason = selected
            .and_then(|a| a.message())
            .unwrap_or("Choose another chat agent on this machine.");
        view = view.child(line(format!("Unavailable · {reason}"), 14., t.amber));
    }
    view.child(edit(form,t,"model","Model override",false))
        .child(edit(form,t,"instructions","Instructions",true))
        .child(edit(form,t,"memory","Memory shared with each run",true))
        .child(edit(form,t,"task","Default task",true))
        .child(choose(form,t,"schedule","Schedule",schedule))
        .child(muted("Scheduled runs use your agent plan while the server is online, even with the phone disconnected.",t))
}

pub(super) fn editor(s: &State, t: Ink, view: El, form: &Form) -> El {
    if form.kind == Kind::Run
        && let Some(v) = &s.capture.voice
    {
        return view.child(crate::view::capture::controls(s, v, t, 680.));
    }
    let (mut panel, action) = match form.kind {
        Kind::Task => (task(s, t, view, form), "Save task"),
        Kind::Issue => (issue(s, t, view, form), "Save issue"),
        Kind::Bot => (bot(s, t, view, form), "Save bot"),
        Kind::Project => (
            view.child(edit(form, t, "name", "Project name", false)),
            "Create project",
        ),
        Kind::Run => (
            view.child(title(field(&form.original, "name"), t))
                .child(edit(form, t, "task", "Task to run", true)),
            "Run bot",
        ),
    };
    if form.kind == Kind::Run && cfg!(any(target_os = "ios", target_os = "android", test)) {
        panel = panel.child(button("bot-dictate", "Dictate task", t, false, |s, tx| {
            tx.blur();
            s.voice_offer();
        }));
    }
    panel = panel.child(button("form-save", action, t, true, |s, tx| {
        tx.blur();
        s.save_form(false);
    }));
    if form.kind == Kind::Issue && form.original["id"].as_u64().is_some_and(|id| id > 0) {
        panel = comment(s, t, panel, form);
    }
    if form.kind == Kind::Bot && form.original["id"].as_str().is_some() {
        panel = panel.child(button("bot-delete", "Delete bot", t, false, |s, _| {
            s.tools.confirm = Some(Confirm::RemoveBot)
        }));
    }
    panel.child(button("form-cancel", "Cancel", t, false, |s, tx| {
        tx.blur();
        s.tools_back();
    }))
}

pub(super) fn bots(s: &State, t: Ink, mut view: El) -> El {
    view = view.child(button("bot-new", "New bot", t, true, |s, _| {
        s.edit_form(Kind::Bot, Value::Null)
    }));
    let bots = rows(&s.tools.data);
    for (i, bot) in bots.iter().take(s.tools.limit).enumerate() {
        let edit = bot.clone();
        let run = bot.clone();
        let role = if bot["orchestrator"] == true {
            "Orchestrator"
        } else {
            field(bot, "projectId")
        };
        let hours = bot["intervalHours"].as_u64().unwrap_or_default();
        let mut tile = card(t)
            .child(title(field(bot, "name"), t))
            .child(hint(format!("{role} · {}", field(bot, "agent")), t))
            .child(muted(
                if hours == 0 {
                    "Manual".into()
                } else {
                    format!("Every {hours} h · next {}", date(&bot["nextRun"]))
                },
                t,
            ));
        if let Some(error) = bot["lastError"].as_str() {
            tile = tile.child(line(error, 14., t.red));
        }
        if let Some(machine) = s.machine.as_ref() {
            if cfg!(any(target_os = "android", target_os = "ios", test))
                && let Some(id) =
                    rows(&bot["threads"])
                        .iter()
                        .filter_map(Value::as_str)
                        .find(|id| {
                            s.current()
                                .and_then(|m| m.sessions.get(*id))
                                .is_some_and(|session| {
                                    session.view == "chat"
                                        && !session.archived
                                        && session
                                            .fields
                                            .get("settledAt")
                                            .is_none_or(Value::is_null)
                                })
                        })
            {
                let target = machine.session(id);
                tile = tile.child(button(
                    &format!("bot-voice-{i}"),
                    "Talk in active chat",
                    t,
                    false,
                    move |s, _| {
                        s.open(target.clone());
                        s.capture.open_voice = Some(target.clone());
                    },
                ));
            }
            for (j, id) in rows(&bot["threads"])
                .iter()
                .filter_map(Value::as_str)
                .take(4)
                .enumerate()
            {
                let target = machine.session(id);
                let name = s
                    .current()
                    .and_then(|m| m.sessions.get(id))
                    .map_or("Open conversation", |thread| &thread.title);
                tile = tile.child(
                    press(format!("bot-thread-{i}-{j}"), name, t, move |s, _| {
                        s.open(target.clone())
                    })
                    .child(hint(name, t)),
                );
            }
        }
        view = view.child(
            tile.child(
                choices(&format!("bot-{i}"))
                    .child(button(
                        &format!("bot-run-{i}"),
                        "Run",
                        t,
                        true,
                        move |s, _| s.edit_form(Kind::Run, run.clone()),
                    ))
                    .child(button(
                        &format!("bot-edit-{i}"),
                        "Edit",
                        t,
                        false,
                        move |s, _| s.edit_form(Kind::Bot, edit.clone()),
                    )),
            ),
        );
    }
    more(s, t, bots.len(), view)
}

fn task_tile(index: usize, item: &Value, shared: bool, t: Ink) -> El {
    let id = if shared {
        format!("SAT-{}", item["id"])
    } else {
        field(item, "ref").to_owned()
    };
    let stage = field(item, if shared { "stage" } else { "status" });
    let detail = [
        stage,
        field(item, "priority"),
        field(item, "module"),
        field(item, "assignee"),
        field(item, "due"),
    ]
    .into_iter()
    .filter(|s| !s.is_empty() && *s != "none")
    .collect::<Vec<_>>()
    .join(" · ");
    let action = item.clone();
    entry(
        &format!("board-item-{index}"),
        field(item, "title"),
        &format!("{id} · {detail}"),
        t,
        move |s, _| {
            s.edit_form(
                if shared { Kind::Issue } else { Kind::Task },
                action.clone(),
            );
        },
    )
}

pub(super) fn board(s: &State, t: Ink, mut view: El, width: f32) -> El {
    let tools = &s.tools;
    let shared = tools.screen == Screen::Issues;
    let (label, key, stages, items, kind) = if shared {
        (
            "New issue",
            "stage",
            ISSUE_STAGES,
            rows(&tools.data["issues"]),
            Kind::Issue,
        )
    } else {
        (
            "New task",
            "status",
            TASK_STAGES,
            rows(&tools.data),
            Kind::Task,
        )
    };
    if shared {
        if tools.data["issues"].as_array().is_none() {
            return view.child(muted(
                "Shared issues require a configured Hub or team connection.",
                t,
            ));
        }
        view = view.child(hint(field(&tools.data, "organization"), t));
    }
    let mut bar = choices("task-actions")
        .child(button("board-new", label, t, true, move |s, _| {
            s.edit_form(kind, Value::Null)
        }))
        .child(button(
            "board-group",
            if tools.grouped { "List" } else { "Board" },
            t,
            false,
            |s, _| s.tools.grouped ^= true,
        ));
    if !shared {
        bar = bar.child(button("project-new", "New project", t, false, |s, _| {
            s.edit_form(Kind::Project, Value::Null)
        }));
    }
    view = view
        .child(bar)
        .child(search(s, t, "Search title, description or label"));
    if !shared {
        let mut options = vec![("".into(), "All projects".into())];
        options.extend(projects(s));
        view = view.child(filter(s, t, "project", options));
    }
    let scope = tools.filter("project");
    let matches_project = |row: &Value| shared || scope.is_empty() || row["projectId"] == scope;
    for (facet, caption) in if shared {
        vec![
            ("assignee", "Everyone"),
            ("label", "All labels"),
            ("priority", "Any priority"),
        ]
    } else {
        vec![("area", "All areas")]
    } {
        let mut values = BTreeSet::new();
        for row in items.iter().filter(|row| matches_project(row)) {
            if facet == "label" {
                values.extend(rows(&row["labels"]).iter().filter_map(Value::as_str));
            } else {
                let name = field(row, if facet == "area" { "module" } else { facet });
                if !name.is_empty() {
                    values.insert(name);
                }
            }
        }
        let mut options = vec![("".into(), caption.into())];
        if facet == "assignee" {
            options.push(("-".into(), "Unassigned".into()));
        }
        options.extend(values.into_iter().map(|name| (name.into(), name.into())));
        if options.len() > 1 {
            view = view.child(filter(s, t, facet, options));
        }
    }
    let mut options = vec![("".into(), "Every stage".into())];
    options.extend(stages.iter().map(|name| ((*name).into(), (*name).into())));
    view = view.child(filter(s, t, "stage", options));
    let query = tools.query.text.trim().to_lowercase();
    let mut matching = items
        .iter()
        .enumerate()
        .filter(|(_, r)| {
            let wanted =
                |key: &str, v: &str| tools.filter(key).is_empty() || tools.filter(key) == v;
            let assignee = field(r, "assignee");
            matches_project(r)
                && wanted("stage", field(r, key))
                && wanted("area", field(r, "module"))
                && wanted("assignee", if assignee.is_empty() { "-" } else { assignee })
                && wanted("priority", field(r, "priority"))
                && (tools.filter("label").is_empty()
                    || rows(&r["labels"])
                        .iter()
                        .any(|label| label == tools.filter("label")))
                && (query.is_empty()
                    || [
                        field(r, "title"),
                        field(r, "body"),
                        assignee,
                        field(r, "ref"),
                        field(r, "module"),
                        &names(&r["labels"]),
                        &format!("sat-{}", r["id"]),
                    ]
                    .join(" ")
                    .to_lowercase()
                    .contains(&query))
        })
        .collect::<Vec<_>>();
    if shared {
        matching.sort_by_key(|(_, r)| {
            URGENCY
                .iter()
                .position(|v| *v == field(r, "priority"))
                .unwrap_or(5)
        });
    }
    let count = matching.len();
    matching.truncate(tools.limit);
    if tools.grouped {
        let mut lanes = row().key("board-lanes").scroll_x().w_full().gap(10.);
        for stage in stages {
            if !tools.filter("stage").is_empty() && tools.filter("stage") != *stage {
                continue;
            }
            let filtered = matching
                .iter()
                .filter(|(_, r)| field(r, key) == *stage)
                .collect::<Vec<_>>();
            if filtered.is_empty() {
                continue;
            }
            let mut lane = col()
                .w((width - 66.).clamp(215., 332.))
                .gap(8.)
                .child(hint(format!("{stage} · {}", filtered.len()), t));
            for (i, item) in filtered {
                lane = lane.child(task_tile(*i, item, shared, t));
            }
            lanes = lanes.child(lane);
        }
        view = view.child(lanes);
    } else {
        for (i, item) in matching {
            view = view.child(task_tile(i, item, shared, t));
        }
    }
    more(s, t, count, view)
}
