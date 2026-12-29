use super::*;

fn enqueue(s: &mut State, tx: &mut Tx) {
    let ui = &mut s.inspector.workers;
    if !ui.ready() || ui.brief.text.trim().is_empty() {
        return;
    }
    if ui.brief.text.len() > 65536 {
        ui.errors
            .insert("action".into(), "Provide a brief up to 64 KiB.".into());
        return;
    }
    let params =
        json!({"prompt":ui.brief.text,"sameCommit":ui.same_commit,"machine":ui.destination});
    write(s, "workers.enqueue", params, tx);
}

fn editor(s: &State) -> El {
    let t = &s.theme;
    let ui = &s.inspector.workers;
    if !ui.ready() && !ui.writing {
        return panel(t).child(small(
            "Save worker access and refresh the queue before adding or resuming jobs.",
            t,
        ));
    }
    let mut card = panel(t)
        .child(
            text_input(&ui.brief, TextStyle::new(13., 400.).lh(19.))
                .key("workers-brief")
                .label("Task brief")
                .placeholder("Describe an independent task…", c(t.dim))
                .h(78.)
                .padding(10.)
                .fill(c(t.panel))
                .radius(9.)
                .border(1., c(if ui.brief.focused { t.accent } else { t.border }))
                .color(c(t.text))
                .caret(c(t.text), c(t.working).alpha(0.35))
                .on_edit(|s: &mut State| &mut s.inspector.workers.brief),
        )
        .child(
            view::check(
                "workers-commit",
                "Start from this session’s current commit",
                t,
                ui.same_commit,
            )
            .on_press(|s: &mut State| {
                let ui = &mut s.inspector.workers;
                if !ui.writing {
                    ui.same_commit = !ui.same_commit;
                }
            }),
        );
    if ui.same_commit {
        card = card.child(small(
            "Only machines with this commit can run the job. Uncommitted changes stay here.",
            t,
        ));
    }
    let expanded = matches!(ui.picker.as_ref(), Some((_, "destination")));
    let mut bar = row()
        .gap(8.)
        .items_center()
        .child(
            view::selector(
                "workers-destination",
                ui.destination.as_deref().unwrap_or("Automatic"),
                t,
                expanded,
            )
            .w(190.)
            .shrink()
            .on_press(move |s: &mut State| {
                s.inspector.workers.picker = (!expanded).then(|| (String::new(), "destination"));
            }),
        )
        .child(spring());
    if !ui.brief.text.trim().is_empty() && ui.ready() {
        bar = bar.child(button("workers-enqueue", "Queue task", t, true).on_press(enqueue));
    }
    card = card.child(bar);
    if expanded {
        let mut menu = col()
            .key("worker-destinations")
            .role("listbox")
            .label("Destination")
            .max_h(170.)
            .padding(6.)
            .gap(3.)
            .radius(8.)
            .fill(c(t.panel))
            .scroll(ScrollSpec {
                stick_bottom: false,
            });
        for (i, dest) in std::iter::once(None)
            .chain(ui.draft.iter().map(|t| Some(t.machine.clone())))
            .enumerate()
        {
            menu = menu.child(
                button(
                    format!("workers-destination-{i}"),
                    dest.as_deref().unwrap_or("Automatic"),
                    t,
                    dest == ui.destination,
                )
                .on_press(move |s: &mut State| {
                    let ui = &mut s.inspector.workers;
                    if ui.writing {
                        return;
                    }
                    ui.destination = dest.clone();
                    ui.picker = None;
                }),
            );
        }
        card = card.child(menu);
    }
    card
}

fn result(s: &State, job: &str) -> Option<El> {
    let t = &s.theme;
    let ui = &s.inspector.workers;
    let report = ui.report.as_ref().filter(|v| v["job"] == job)?;
    let task = &report["task"];
    let mut card = col()
        .key("worker-result")
        .role("region")
        .label("Worker result")
        .gap(7.)
        .padding(10.)
        .radius(8.)
        .fill(c(t.panel))
        .child(
            row()
                .items_center()
                .gap(8.)
                .child(
                    label(
                        task["title"].as_str().unwrap_or("Worker"),
                        13.,
                        550.,
                        t.text,
                    )
                    .grow(1.)
                    .truncate(),
                )
                .child(small(task["status"].as_str().unwrap_or(""), t))
                .child(
                    button("workers-result-close", "Hide result", t, false)
                        .on_press(|s: &mut State| s.inspector.workers.report = None),
                ),
        );
    if let Some(commit) = task["checkout"]["commit"].as_str() {
        let state = if task["checkout"]["dirty"] == true {
            "Uncommitted changes"
        } else {
            "Clean worktree"
        };
        card = card.child(
            mono(format!("{commit} · {state}"), 11., t.muted)
                .wrap()
                .selectable(true),
        );
    }
    if let Some(answer) = task["result"].as_str() {
        card = card.child(label(answer, 13., 400., t.text).wrap().selectable(true));
    }
    for reason in task["waitingFor"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        card = card.child(label(reason, 12., 450., t.waiting).wrap());
    }
    Some(card)
}

fn inspect(s: &mut State, id: &str, tx: &mut Tx) {
    let ui = &mut s.inspector.workers;
    if !ui.jobs.iter().any(|j| j.job == id) || ui.busy.contains(&(String::new(), "workers.result"))
    {
        return;
    }
    ui.report = None;
    let parent = ui.parent.clone();
    let job = id.to_owned();
    query(
        s,
        "",
        "workers.result",
        json!({"parent":parent,"job":job}),
        move |ui, data| {
            if ui.jobs.iter().any(|j| {
                j.job == job
                    && data["machine"] == j.machine
                    && data["job"] == j.job
                    && data["task"]["id"] == j.session
            }) {
                ui.report = Some(data);
            }
            Ok(())
        },
    );
    tx.request_poll();
}

fn inspect_controls(
    s: &State,
    index: usize,
    id: &str,
    machine: Option<&str>,
    session: Option<&str>,
) -> El {
    let t = &s.theme;
    let ui = &s.inspector.workers;
    let mut bar = row().items_center().gap(7.);
    if ui.jobs.iter().any(|job| job.job == id) {
        let job = id.to_string();
        let title = if ui.report.as_ref().is_some_and(|r| r["job"] == id) {
            "Refresh result"
        } else {
            "Check result"
        };
        bar = bar.child(
            button(format!("worker-check-{index}"), title, t, false)
                .on_press(move |s: &mut State, tx: &mut Tx| inspect(s, &job, tx)),
        );
    }
    if let (Some(host), Some(session)) = (machine, session)
        && let Some(local) = s
            .sessions
            .iter()
            .find(|r| raw_id(s, host, &r.id) == Some(session))
    {
        let id = local.id.clone();
        bar = bar.child(
            button(format!("worker-open-{index}"), "Open session", t, false).on_press(
                move |s: &mut State, tx: &mut Tx| {
                    s.inspector.workers.reset(None);
                    s.open(&id, tx);
                },
            ),
        );
    }
    bar
}

fn job(s: &State, entry: &Entry, index: usize, compact: bool) -> El {
    let ui = &s.inspector.workers;
    let t = &s.theme;
    let machine = entry.machine.as_deref().unwrap_or("Automatic");
    let when =
        chrono::DateTime::from_timestamp_millis(entry.created).map_or_else(String::new, |dt| {
            dt.with_timezone(&chrono::Local)
                .format("%b %-d, %Y · %H:%M")
                .to_string()
        });
    let state = if entry.state == "check" {
        "Check remote session"
    } else {
        entry.state.as_str()
    };
    let mut head = row()
        .items_center()
        .gap(10.)
        .child(label(machine, 14., 600., t.text).shrink().truncate())
        .child(label(
            state,
            12.,
            500.,
            if matches!(entry.state.as_str(), "check" | "paused") {
                t.waiting
            } else {
                t.muted
            },
        ));
    if let Some(base) = &entry.base {
        head = head
            .child(mono(base.chars().take(10).collect::<String>(), 11., t.muted).selectable(true));
    }
    let mut card = panel(t).child(head);
    if let Some(prompt) = &entry.prompt
        && !prompt.is_empty()
    {
        card = card.child(label(prompt, 13., 400., t.text).wrap().selectable(true));
    }
    for previous in &entry.previous {
        let model = if previous.model.is_empty() {
            "Default model"
        } else {
            &previous.model
        };
        card = card.child(small(
            format!(
                "Previously · {} · {} · {} · {model}",
                previous.machine, previous.project_id, previous.agent
            ),
            t,
        ));
    }
    if entry.state == "check" {
        card = card.child(
            label(
                "Launch unconfirmed. Verify the remote receipt before sending this brief again.",
                12.,
                450.,
                t.waiting,
            )
            .wrap(),
        );
    }
    let mut actions = row().items_center().gap(7.);
    let readable = ui.jobs.iter().any(|job| job.job == entry.job);
    let status = entry.state.as_str();
    for (enabled, key, title, method) in [
        (
            status == "paused" && ui.ready(),
            "resume",
            "Resume",
            "workers.resume",
        ),
        (
            matches!(status, "paused" | "pending"),
            "cancel",
            "Cancel task",
            "workers.cancel",
        ),
        (
            matches!(status, "launched" | "check") && !readable && ui.ready(),
            "recover",
            "Verify receipt",
            "workers.reconcile",
        ),
        (
            matches!(status, "launched" | "check"),
            "dismiss",
            "Dismiss",
            "workers.dismiss",
        ),
    ] {
        if enabled && !ui.writing {
            let job = entry.job.clone();
            actions = actions.child(
                button(format!("worker-{key}-{index}"), title, t, key == "resume").on_press(
                    move |s: &mut State, tx: &mut Tx| write(s, method, json!({"job":job}), tx),
                ),
            );
        }
    }
    let details = inspect_controls(
        s,
        index,
        &entry.job,
        entry.machine.as_deref(),
        entry.session.as_deref(),
    );
    card = card.child(if compact {
        col().gap(6.).child(actions).child(details)
    } else {
        row()
            .items_center()
            .child(actions)
            .child(spring())
            .child(details)
    });
    card = card.child(
        mono(format!("{} · {when}", entry.job), 11., t.dim)
            .wrap()
            .selectable(true),
    );
    if let Some(report) = result(s, &entry.job) {
        card = card.child(report);
    }
    card
}

pub(super) fn direct(s: &State) -> El {
    let ui = &s.inspector.workers;
    let t = &s.theme;
    let mut list = col().gap(8.);
    for (index, job) in ui.jobs.iter().enumerate() {
        if ui
            .queue
            .as_ref()
            .is_some_and(|q| q.iter().any(|entry| entry.job == job.job))
        {
            continue;
        }
        let mut card = panel(t)
            .child(
                row()
                    .items_center()
                    .gap(6.)
                    .child(label(&job.machine, 13., 550., t.text))
                    .child(
                        mono(&job.job, 11., t.muted)
                            .grow(1.)
                            .truncate()
                            .selectable(true),
                    ),
            )
            .child(inspect_controls(
                s,
                index,
                &job.job,
                Some(&job.machine),
                Some(&job.session),
            ));
        if let Some(report) = result(s, &job.job) {
            card = card.child(report);
        }
        list = list.child(card);
    }
    list
}

pub(super) fn render(s: &State, compact: bool) -> El {
    let ui = &s.inspector.workers;
    let t = &s.theme;
    let mut body=col().w_full().gap(12.).child(small("Queue a brief for the next available worker. Review paused jobs after restarts or access changes.",t))
        .child(editor(s));
    if let Some(queue) = &ui.queue {
        if queue.is_empty() {
            body = body.child(small("No queued jobs for this chat.", t));
        }
        for (index, entry) in queue.iter().enumerate() {
            body = body.child(job(s, entry, index, compact));
        }
    }
    body
}
