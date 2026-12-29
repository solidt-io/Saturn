use super::*;

#[derive(Default)]
pub(super) struct Workbench {
    catalog: Value,
    history: Value,
    current: Value,
    session: Option<String>,
    prompt: TextEdit,
    serial: u64,
    isolated: bool,
    failure: Option<(String, Option<usize>, String)>,
}

pub(super) fn load(s: &mut State) {
    let owner = s
        .active()
        .filter(|row| s.machine(&row.id).is_empty())
        .map(|r| r.id.clone());
    let m = &mut s.settings.packages;
    let w = &mut m.workflow;
    if w.session != owner {
        w.session = owner.clone();
        w.history = Value::Null;
        w.current = Value::Null;
        w.failure = None;
        w.prompt = TextEdit::default();
    }
    w.serial += 1;
    let (serial, epoch) = (w.serial, m.epoch);
    s.request("", "workflows.list", json!({}), move |s, r, _| {
        let m = &mut s.settings.packages;
        if m.epoch != epoch || m.workflow.serial != serial {
            return;
        }
        match r {
            Ok(data) => m.workflow.catalog = data,
            Err(e) => m.error = Some(e),
        }
    });
    let Some(sid) = owner else { return };
    s.request(
        "",
        "workflows.runs",
        json!({"sessionId":sid}),
        move |s, reply, _| {
            let m = &mut s.settings.packages;
            if m.epoch != epoch || m.workflow.serial != serial {
                return;
            }
            match reply {
                Ok(data) => m.workflow.history = data,
                Err(e) => m.error = Some(e),
            }
        },
    );
}

fn inspect(s: &mut State, run: &str) {
    let m = &mut s.settings.packages;
    let epoch = m.epoch;
    let sid = m.workflow.session.clone();
    s.request("", "workflows.get", json!({"runId":run}), move |s, r, _| {
        if epoch != s.settings.packages.epoch || sid != s.settings.packages.workflow.session {
            return;
        }
        match r {
            Ok(data) => started(s, data),
            Err(e) => s.settings.packages.error = Some(e),
        }
    });
}

pub(super) fn event(s: &mut State, name: &str, data: &Value) {
    let m = &s.settings.packages;
    if m.tab != Tab::Workflows || s.page != "settings" || s.settings.tab != "plugins" {
        return;
    }
    if name == "workflows.runChanged" {
        if m.workflow.session.as_deref() != data["sessionId"].as_str() {
            return;
        }
        if m.workflow.current["runId"] == data["runId"] {
            inspect(s, text(&data["runId"]));
        }
    }
    load(s);
}

pub(super) fn started(s: &mut State, run: Value) {
    let w = &mut s.settings.packages.workflow;
    if w.session.as_deref() != run["sessionId"].as_str() {
        return;
    }
    if w.current["runId"] == run["runId"] && w.current["version"].as_u64() > run["version"].as_u64()
    {
        return;
    }
    w.current = run;
}

pub(crate) fn review_failure(
    s: &mut State,
    session: &str,
    id: &str,
    index: Option<usize>,
    name: &str,
    tx: &mut Tx,
) {
    if s.active.as_deref() != Some(session) || !s.machine(session).is_empty() {
        return;
    }
    open(s, "workflows", tx);
    let w = &mut s.settings.packages.workflow;
    w.failure = Some((id.into(), index, name.into()));
    w.prompt = TextEdit::new(format!(
        "Review the failure in {name} and report the likely cause."
    ));
    w.isolated = true;
}

fn preview(s: &mut State, id: &str, tx: &mut Tx) {
    let w = &s.settings.packages.workflow;
    let Some(session) = &w.session else {
        return;
    };
    if s.active.as_ref() != Some(session) {
        s.settings.packages.error = Some("The active thread changed. Reopen Workflows.".into());
        return;
    }
    let Some(def) = entries(&w.catalog["workflows"]).find(|f| f["id"] == id) else {
        return;
    };
    let mut params = json!({"id":id,"sessionId":session,"prompt":w.prompt.text,
        "worktree":w.isolated || def["isolated"]==true,"revision":w.catalog["revision"]});
    if def["input"] == "failure" {
        let Some((run, index, _)) = &w.failure else {
            return;
        };
        params["testRunId"] = json!(run);
        params["failureIndex"] = json!(index);
    }
    request(
        s,
        tx,
        "workflows.preview",
        params.clone(),
        move |s, data, tx| {
            let mut lines = Vec::new();
            for step in entries(&data["steps"]) {
                let t = &step["target"];
                let summary = match text(&t["kind"]) {
                    "agent" => format!(
                        "{}  ·  {}  ·  {}",
                        text(&t["agent"]),
                        t["model"].as_str().unwrap_or("default"),
                        text(&t["access"])
                    ),
                    "test" => format!("Test suite  ·  {}", text(&t["suite"])),
                    "worker" => format!(
                        "Worker  ·  {}",
                        t["machine"].as_str().unwrap_or("automatic")
                    ),
                    _ => text(&t["reason"]).into(),
                };
                lines.push(format!(
                    "{}.  {}   ·   {summary}",
                    lines.len() + 1,
                    text(&step["id"])
                ));
            }
            let mut detail = format!(
                "Thread   {}\nRepository   {}\n{}\n\n{}\n\n{}",
                text(&data["sessionId"]),
                text(&data["repo"]),
                if data["worktree"] == true {
                    "Isolated worktree"
                } else {
                    "Current checkout"
                },
                lines.join("\n"),
                text(&data["prompt"])
            );
            if let Some(digest) = data["evidence"]["digest"].as_str() {
                detail.push_str(&format!("\n\nPatch   {digest}"));
            }
            params["revision"] = data["revision"].clone();
            params["previewId"] = data["preview"].clone();
            params["requestId"] = json!(uuid::Uuid::new_v4().to_string());
            s.settings.packages.pending = Some(Review {
                title: format!("Start {}?", text(&data["workflow"]["label"])),
                detail,
                method: "workflows.run",
                params,
                destructive: false,
            });
            tx.scroll_to("settings-content", 0., 0.);
        },
    );
}

fn flow(s: &State, definition: &Value) -> El {
    let t = &s.theme;
    let w = &s.settings.packages.workflow;
    let id = text(&definition["id"]).to_owned();
    let mut group = controls::group(t)
        .key(format!("workflow-{id}"))
        .child(label(text(&definition["label"]), 15., 600., t.text).wrap())
        .child(mono(&id, 12., t.dim));
    for (i, item) in entries(&definition["steps"]).enumerate() {
        let origin = &item["source"];
        let name = format!(
            "{}  ·  {}  ·  {}:{}",
            text(&item["action"]),
            text(&origin["package"]),
            text(&origin["file"]),
            origin["line"]
        );
        group = group.child(
            row()
                .w_full()
                .gap(11.)
                .center_y()
                .child(
                    row()
                        .size(26., 26.)
                        .center()
                        .radius(13.)
                        .fill(c(t.selected))
                        .child(label((i + 1).to_string(), 12., 600., t.accent)),
                )
                .child(
                    col()
                        .grow(1.)
                        .min_w(0.)
                        .gap(3.)
                        .child(label(text(&item["id"]), 13., 550., t.text))
                        .child(mono(name, 11.5, t.muted).wrap_anywhere()),
                ),
        );
    }
    if definition["input"] == "failure" && w.failure.is_none() {
        return group.child(
            label(
                "Choose Review failure in the test results to attach a run.",
                12.,
                400.,
                t.dim,
            )
            .wrap(),
        );
    }
    let button = controls::pill(t, &format!("workflow-preview-{id}"), "Preview run", true)
        .on_press(move |s: &mut State, tx: &mut Tx| preview(s, &id, tx));
    group.child(if w.session.is_none() || w.prompt.text.trim().is_empty() {
        button.inert().opacity(0.5)
    } else {
        button
    })
}

fn run_card(s: &State, run: &Value) -> El {
    let t = &s.theme;
    let id = text(&run["runId"]);
    let status = text(&run["status"]);
    let mut panel = controls::group(t)
        .child(label(
            format!("{}  ·  {status}", text(&run["id"])),
            14.,
            600.,
            t.accent,
        ))
        .child(mono(id, 12., t.dim).selectable(true).wrap_anywhere());
    if let Some(error) = run["error"].as_str() {
        panel = panel.child(label(error, 13., 400., t.error).wrap_anywhere());
    }
    for item in entries(&run["steps"]) {
        panel = panel.child(label(
            format!("{}   ·   {}", text(&item["id"]), text(&item["status"])),
            13.,
            500.,
            t.text,
        ));
        if let Some(body) = item["result"].as_str() {
            panel = panel.child(mono(body, 12., t.muted).selectable(true).wrap_anywhere());
        }
    }
    if let Some(patch) = run["evidence"]["patch"].as_str() {
        panel = panel.child(
            mono(patch.chars().take(16_384).collect::<String>(), 12., t.muted)
                .selectable(true)
                .wrap_anywhere(),
        );
    }
    let mut buttons = row().gap(8.);
    for (method, title) in [
        ("workflows.cancel", "Cancel run"),
        ("workflows.resume", "Resume"),
    ] {
        if method == "workflows.resume" && status != "paused"
            || !matches!(
                status,
                "paused" | "queued" | "running" | "waiting" | "dispatching"
            )
        {
            continue;
        }
        let key = id.to_owned();
        buttons = buttons.child(controls::pill(t, method, title, false).on_press(
            move |s: &mut State, tx: &mut Tx| {
                request(s, tx, method, json!({"runId":key}), |s, data, _| {
                    started(s, data);
                    load(s);
                });
            },
        ));
    }
    panel.child(buttons)
}

pub(super) fn render(s: &State, _width: f32) -> El {
    let t = &s.theme;
    let w = &s.settings.packages.workflow;
    let mut body = col().w_full().gap(12.);
    if w.current.is_object() {
        body = body.child(run_card(s, &w.current));
    }
    let mut header = controls::group(t).child(label("Agent workflows", 16., 600., t.text));
    if let Some(sid) = &w.session {
        let title = s
            .sessions
            .iter()
            .find(|r| r.id == *sid)
            .map_or(sid, |row| &row.title);
        header = header.child(label(title, 13., 450., t.muted).wrap()).child(
            text_input(&w.prompt, TextStyle::new(13., 400.))
                .key("workflow-prompt")
                .label("Workflow instructions")
                .h(82.)
                .padding(10.)
                .fill(c(t.code))
                .radius(9.)
                .color(c(t.text))
                .placeholder("What should the agents work on?", c(t.dim))
                .on_edit(|s: &mut State| &mut s.settings.packages.workflow.prompt),
        );
        let on = w.isolated;
        header = header.child(
            controls::pill(
                t,
                "workflow-worktree",
                if on {
                    "Isolated worktree"
                } else {
                    "Use current checkout"
                },
                on,
            )
            .on_press(move |s: &mut State| s.settings.packages.workflow.isolated = !on),
        );
        if let Some((_, _, name)) = &w.failure {
            header = header
                .child(label(format!("Selected failure   {name}"), 13., 500., t.waiting).wrap());
        }
    } else {
        header = header.child(
            label(
                "Open a thread on the primary machine to start a workflow.",
                13.,
                400.,
                t.muted,
            )
            .wrap(),
        );
    }
    body = body.child(header);
    if w.catalog["workflows"] == json!([]) {
        body = body.child(
            label(
                "Enable a package that defines workflows in Features.",
                13.,
                400.,
                t.muted,
            )
            .wrap(),
        );
    }
    for definition in entries(&w.catalog["workflows"]) {
        body = body.child(flow(s, definition));
    }
    if w.history.as_array().is_some_and(|r| !r.is_empty()) {
        body = body.child(label("Recent runs", 15., 600., t.text));
        for record in entries(&w.history) {
            let id = text(&record["runId"]).to_owned();
            let title = format!(
                "{}  ·  {}   ·   {}",
                text(&record["id"]),
                text(&record["status"]),
                storage::when(&record["createdAt"])
            );
            body = body.child(
                controls::pill(t, &format!("run-{id}"), &title, w.current["runId"] == id).on_press(
                    move |s: &mut State, tx: &mut Tx| {
                        inspect(s, &id);
                        tx.request_poll();
                        tx.scroll_to("settings-content", 0., 0.);
                    },
                ),
            );
        }
    }
    body
}
