use super::*;
use saturn_base::protocol::WikiPage;

const ORCHESTRATOR: &str = "J.A.R.V.I.S";
const INSTRUCTIONS: &str = "Coordinate work across projects, monitor active threads, and flag decisions that need my input.";

#[derive(Default)]
pub(super) struct Edit {
    pub shown: bool,
    id: Option<String>,
    fixed: bool,
    project: String,
    projects: bool,
    orchestrator: bool,
    hours: u64,
    name: TextEdit,
    agent: String,
    model: TextEdit,
    instructions: TextEdit,
    memory: TextEdit,
    wiki: String,
    pages: Vec<WikiPage>,
    searching: bool,
    search: TextEdit,
    ticket: u64,
    task: TextEdit,
}

impl Edit {
    fn toggle(&mut self) {
        self.orchestrator = !self.orchestrator;
        if self.orchestrator {
            if self.name.text.trim().is_empty() {
                self.name = TextEdit::new(ORCHESTRATOR);
            }
            if self.instructions.text.trim().is_empty() {
                self.instructions = TextEdit::new(INSTRUCTIONS);
            }
        }
    }
}

pub(super) fn edit(s: &mut State, id: Option<&str>, tx: &mut Tx) {
    let b = &s.pages.bots;
    let Some(default) = b.models.agents.first() else {
        s.error = Some("Install a chat agent on this machine first.".into());
        return;
    };
    let bot = b
        .list
        .iter()
        .find(|x| x["id"].as_str() == id)
        .unwrap_or(&Value::Null);
    if id.is_some() && bot.is_null() {
        return;
    }
    let field = |key: &str| TextEdit::new(bot[key].as_str().unwrap_or_default());
    let active = s.active().map(|session| &session.project_id);
    let known = bot["projectId"].as_str().filter(|p| !p.is_empty());
    let project = known
        .or_else(|| {
            projects(s)
                .find(|p| Some(&p.id) == active)
                .map(|p| p.id.as_str())
        })
        .or_else(|| projects(s).next().map(|p| p.id.as_str()))
        .unwrap_or_default()
        .to_owned();
    let mut draft = Edit {
        shown: true,
        id: id.map(str::to_owned),
        fixed: id.is_some() && bot["orchestrator"] != true,
        project,
        orchestrator: bot["orchestrator"] == true,
        hours: bot["intervalHours"].as_u64().unwrap_or_default(),
        name: field("name"),
        model: field("model"),
        agent: bot["agent"].as_str().unwrap_or(&default.name).to_owned(),
        instructions: field("instructions"),
        memory: field("memory"),
        wiki: bot["wikiPage"].as_str().unwrap_or_default().to_owned(),
        task: field("task"),
        ..Default::default()
    };
    if id.is_none() && draft.project.is_empty() {
        draft.orchestrator = true;
        draft.name = TextEdit::new(ORCHESTRATOR);
    }
    s.pages.bots.edit = draft;
    s.pages.bots.models.close();
    wiki_pages(s);
    tx.focus("bot-name", false);
}

fn current(s: &State, ticket: u64) -> bool {
    let b = &s.pages.bots;
    b.edit.shown && b.edit.ticket == ticket && route(s, &b.host).as_ref() == Some(&b.route)
}

pub(super) fn wiki_pages(s: &mut State) {
    let host = s.pages.bots.host.clone();
    if host.is_empty() && !crate::settings::packages::native(s, "wiki") {
        return;
    }
    s.pages.next += 1;
    let ticket = s.pages.next;
    s.pages.bots.edit.ticket = ticket;
    if s.sample {
        if let Ok(value) = demo::respond(s, "wiki.pages", &json!({})) {
            s.pages.bots.edit.pages = serde_json::from_value(value).unwrap_or_default();
        }
        return;
    }
    // Wiki is an optional provider. A missing provider does not block bot edits
    // and does not erase the existing selection.
    s.request(
        &host.clone(),
        "wiki.status",
        json!({}),
        move |s, result, _| {
            if !current(s, ticket) {
                return;
            }
            if !result.is_ok_and(|v| v["exists"] == true) {
                s.pages.bots.edit.pages.clear();
                return;
            }
            s.request(&host, "wiki.pages", json!({}), move |s, result, _| {
                if !current(s, ticket) {
                    return;
                }
                if let Ok(pages) = result
                    && let Ok(pages) = serde_json::from_value(pages)
                {
                    s.pages.bots.edit.pages = pages;
                }
            });
        },
    );
}

fn save(s: &mut State, tx: &mut Tx) {
    let b = &s.pages.bots;
    let e = &b.edit;
    if !e.shown || busy(s) || route(s, &b.host).as_ref() != Some(&b.route) {
        return;
    }
    if e.name.text.trim().is_empty()
        || (!e.orchestrator
            && (e.instructions.text.trim().is_empty() || !projects(s).any(|p| p.id == e.project)))
    {
        s.error = Some("Enter a name, project and instructions.".into());
        return;
    }
    if !b.models.agents.iter().any(|a| a.name == e.agent) {
        s.error = Some("Choose an installed chat agent on this machine.".into());
        return;
    }
    if e.hours > 0 && e.task.text.trim().is_empty() {
        s.error = Some("Give the scheduled bot a task.".into());
        return;
    }
    let auto_pin = e.orchestrator && e.id.is_none();
    let params = json!({
        "id":e.id,"projectId":if e.orchestrator{""}else{&e.project},"orchestrator":e.orchestrator,
        "name":e.name.text.trim(),"agent":e.agent,"model":e.model.text.trim(),"instructions":e.instructions.text,
        "memory":e.memory.text,"task":e.task.text,"intervalHours":e.hours,
        "wikiPage":(!e.wiki.is_empty()).then_some(e.wiki.as_str())
    });
    let owner = b.route.clone();
    let host = b.host.clone();
    call(
        s,
        &host.clone(),
        "bots.save",
        params,
        tx,
        move |s, saved, tx| {
            if route(s, &host).as_ref() != Some(&owner) {
                return Ok(());
            }
            if let Some(id) = saved["id"].as_str()
                && (auto_pin || pins::pinned(s, &owner, id))
            {
                pins::pin(s, &owner, &saved);
            }
            if s.pages.bots.route == owner {
                close(s);
                if s.page == "bots" {
                    load(s, tx);
                }
            }
            Ok(())
        },
    );
}

fn pick(s: &mut State, agent: &str, model: &str) {
    let edit = &mut s.pages.bots.edit;
    edit.agent = agent.to_owned();
    edit.model = TextEdit::new(model);
}

fn host(s: &State) -> El {
    let t = &s.theme;
    let e = &s.pages.bots.edit;
    let mut row = line().w_full().child(
        button(t, "bot-orchestrator", "Orchestrator", e.orchestrator).on_press(|s: &mut State| {
            if !s.pages.bots.edit.orchestrator || projects(s).next().is_some() {
                s.pages.bots.edit.toggle();
            }
        }),
    );
    let mut controls = col().w_full().gap(6.);
    if e.orchestrator {
        row = row.child(flex(hint(t, "All projects and connected machines")));
        return controls.child(row).child(label(
            "Can read chats on this machine and connected Hub machines. You confirm each action to start, stop, send messages or answer approvals.",
            12.,500.,t.waiting).wrap());
    }
    let title = project_name(s, &e.project);
    if e.fixed {
        return controls.child(row.child(flex(hint(t, title))));
    }
    controls = controls.child(
        row.child(flex(button(t, "bot-project", title, true).on_press(
            |s: &mut State| {
                s.pages.bots.edit.projects ^= true;
            },
        ))),
    );
    if e.projects {
        let mut list = col()
            .key("bot-projects")
            .max_h(122.)
            .w_full()
            .scroll(ScrollSpec::default());
        for project in projects(s) {
            let id = project.id.clone();
            list = list.child(
                button(
                    t,
                    format!("bot-project-{id}"),
                    &project.name,
                    e.project == id,
                )
                .w_full()
                .on_press(move |s: &mut State| {
                    s.pages.bots.edit.project = id.clone();
                    s.pages.bots.edit.projects = false;
                }),
            );
        }
        controls = controls.child(list);
    }
    controls
}

fn memory(s: &State) -> El {
    let t = &s.theme;
    let e = &s.pages.bots.edit;
    let mut group = col().w_full().gap(6.).child(
        line().w_full().child(hint(t, "Wiki memory")).child(flex(
            button(
                t,
                "bot-wiki",
                if e.wiki.is_empty() {
                    "No linked page"
                } else {
                    &e.wiki
                },
                !e.wiki.is_empty(),
            )
            .on_press(|s: &mut State, tx: &mut Tx| {
                let e = &mut s.pages.bots.edit;
                e.searching = !e.searching;
                e.search.clear();
                if e.searching {
                    tx.focus("bot-wiki-search", false);
                }
            }),
        )),
    );
    if !e.searching {
        return group;
    }
    group = group.child(input(t, "bot-wiki-search", "Find a page", &e.search, |s| {
        &mut s.pages.bots.edit.search
    }));
    let query = e.search.text.trim().to_lowercase();
    let mut pages = col()
        .w_full()
        .max_h(124.)
        .key("bot-wiki-pages")
        .scroll(ScrollSpec::default())
        .child(
            button(t, "bot-wiki-clear", "No linked page", e.wiki.is_empty()).on_press(
                |s: &mut State| {
                    let e = &mut s.pages.bots.edit;
                    e.wiki.clear();
                    e.searching = false;
                },
            ),
        );
    for item in e
        .pages
        .iter()
        .filter(|p| p.path.to_lowercase().contains(&query))
    {
        let path = item.path.clone();
        pages = pages.child(
            button(t, format!("bot-wiki-{path}"), &path, e.wiki == path).on_press(
                move |s: &mut State| {
                    let e = &mut s.pages.bots.edit;
                    e.wiki = path.clone();
                    e.searching = false;
                },
            ),
        );
    }
    if e.pages.is_empty() {
        pages = pages.child(note(t, "No wiki pages available on this machine."));
    }
    group.child(pages)
}

pub(super) fn form(s: &State) -> El {
    let t = &s.theme;
    let b = &s.pages.bots;
    let e = &b.edit;
    let mut body = col()
        .w_full()
        .gap(8.)
        .child(input(t, "bot-name", "Name", &e.name, |s| {
            &mut s.pages.bots.edit.name
        }))
        .child(host(s))
        .child(
            b.models
                .menu(t, "bot", &e.agent, &e.model.text, catalog, pick),
        )
        .child(input(
            t,
            "bot-model",
            "Custom model ID (optional)",
            &e.model,
            |s| &mut s.pages.bots.edit.model,
        ))
        .child(hint(t, "Instructions"))
        .child(
            area(
                t,
                "bot-instructions",
                "What should this bot do?",
                &e.instructions,
                |s| &mut s.pages.bots.edit.instructions,
            )
            .h(75.),
        )
        .child(hint(t, "Private notes"))
        .child(
            area(
                t,
                "bot-memory",
                "Notes sent on every run. Do not include secrets.",
                &e.memory,
                |s| &mut s.pages.bots.edit.memory,
            )
            .h(62.),
        )
        .child(memory(s))
        .child(hint(t, "Default task"))
        .child(
            area(
                t,
                "bot-task",
                "Task to use when you leave a run blank",
                &e.task,
                |s| &mut s.pages.bots.edit.task,
            )
            .h(61.),
        );
    let mut options = line().w_full().gap(2.).scroll_x().key("bot-schedule");
    for (hours, name) in SCHEDULE {
        options = options.child(
            button(t, format!("bot-hours-{hours}"), name, e.hours == hours)
                .on_press(move |s: &mut State| s.pages.bots.edit.hours = hours),
        );
    }
    body = body.child(options);
    if e.hours > 0 {
        body = body.child(note(
            t,
            "Saving enables scheduled runs of the default task.",
        ));
    }
    let mut actions = line().w_full().child(spring());
    if busy(s) {
        body = body.inert();
        actions = actions.child(note(t, "Saving bot…"));
    } else {
        actions = actions
            .child(button(t, "bot-cancel", "Cancel", false).on_press(close))
            .child(primary(t, "bot-save", "check", "Save bot").on_press(save));
    }
    dialog(
        t,
        "bot-editor",
        if e.id.is_some() {
            "Edit bot"
        } else {
            "New bot"
        },
        body,
        actions,
        close,
    )
}
