use super::*;
use crate::{
    Appearance,
    style::{c, icon, label, mono, spring},
};
use rune_ui::{Cx, El, ScrollSpec, TextStyle, col, el, row, text_input};
use saturn_base::protocol::{ServiceState, SessionStatus};
use std::time::{SystemTime, UNIX_EPOCH};

fn button(key: impl Into<String>, title: impl Into<String>, t: &Appearance) -> El {
    row()
        .key(key.into())
        .label(title.into())
        .role("button")
        .focusable(true)
        .center_y()
        .h(24.)
        .radius(6.)
        .hover(c(t.hover))
}

pub(super) fn link(key: &str, title: &str, t: &Appearance) -> El {
    button(key, title, t)
        .px(4.)
        .child(label(title, 12., 400., t.accent))
}

fn group(s: &State, id: &'static str, name: &str, aside: Option<El>, body: El) -> El {
    let t = &s.theme;
    let closed = s.inspector.closed.contains(id);
    let mut group = col().w_full().pt(4.).pb(8.).px(12.);
    if id != "session" {
        group = group.border_sides([1., 0., 0., 0.], c(t.divider));
    }
    let mut header = row()
        .w_full()
        .center_y()
        .h(28.)
        .child(
            button(format!("inspector-{id}"), name, t)
                .gap(6.)
                .child(icon(if closed { "chev-r" } else { "chev-d" }, 12., t.dim))
                .child(label(name, 12., 600., t.muted))
                .on_press(move |s: &mut State| {
                    let set = &mut s.inspector.closed;
                    if !set.remove(id) {
                        set.insert(id);
                    }
                }),
        )
        .child(spring());
    if let Some(aside) = aside {
        header = header.child(aside);
    }
    group = group.child(header);
    if !closed {
        group = group.child(body.w_full().pt(2.));
    }
    group
}

fn dot(color: u32) -> El {
    el().size(7., 7.).radius(4.).fill(c(color))
}

fn session(s: &State) -> El {
    let t = &s.theme;
    let close = button("inspector-close", "Close inspector", t)
        .w(24.)
        .center()
        .child(icon("x", 14., t.dim))
        .on_press(|s: &mut State, tx: &mut Tx| s.dispatch("inspector", tx));
    let mut body = col().gap(4.);
    if let Some(a) = s.active() {
        let fact = |name: &str| {
            row()
                .w_full()
                .h(17.)
                .gap(8.)
                .center_y()
                .child(label(name, 12., 400., t.muted).w(64.))
        };
        let color = match a.status {
            SessionStatus::Exited => t.stopped,
            SessionStatus::Idle => t.idle,
            SessionStatus::Running => t.working,
        };
        let cwd = if s.sample && a.cwd.is_empty() {
            "saturn"
        } else {
            a.cwd.as_str()
        };
        body = body
            .child(
                fact("Status").child(row().center_y().gap(6.).child(dot(color)).child(label(
                    a.status.as_str(),
                    12.,
                    400.,
                    t.text,
                ))),
            )
            .child(
                fact("Folder").child(mono(cwd, 11.5, t.text).shrink().truncate().selectable(true)),
            );
        if let Some(branch) = &a.branch {
            body = body.child(
                fact("Branch").child(
                    mono(branch, 11.5, t.text)
                        .shrink()
                        .truncate()
                        .selectable(true),
                ),
            );
        }
    } else {
        body = body.child(label("No session selected.", 12., 400., t.muted));
    }
    if workers::available(s){
        body=body.child(link("inspector-workers","Personal workers…",t).on_press(workers::open));
    }
    group(s, "session", "Session", Some(close), body)
}

fn scripts<'a>(
    s: &State,
    kind: &'static str,
    items: impl Iterator<Item = (&'a str, &'a str, ConfigSource)>,
) -> El {
    let t = &s.theme;
    let project = s
        .active()
        .and_then(|a| s.projects.iter().find(|p| p.id == a.project_id));
    let all = s.inspector.show_hidden.contains(kind);
    let mut hidden_count = 0;
    let mut any = false;
    let mut list = col().w_full();
    for (name, cmd, source) in items {
        any = true;
        let key = format!("{kind}:{name}");
        let managed = matches!(
            source,
            ConfigSource::SaturnToml | ConfigSource::SaturnLocalToml
        );
        let hidden = !managed && project.is_some_and(|p| p.hidden.contains(&key));
        if hidden {
            hidden_count += 1;
            if !all {
                continue;
            }
        }
        let title = name.to_owned();
        let launch = button(
            format!("inspector-run-{key}"),
            format!("Run {name} · {cmd}"),
            t,
        )
        .size(20., 20.)
        .center()
        .radius(10.)
        .hover(c(t.offer))
        .child(icon("play", 12., t.working))
        .on_press(move |s: &mut State, tx: &mut Tx| run(s, kind, &title, tx));
        let mut line = row()
            .w_full()
            .gap(6.)
            .h(26.)
            .center_y()
            .hover_group()
            .radius(6.)
            .hover(c(t.hover))
            .child(launch)
            .child(
                label(name, 12., 400., if hidden { t.dim } else { t.text })
                    .grow(1.)
                    .shrink()
                    .truncate(),
            );
        if !managed {
            let action = if hidden { "Show" } else { "Hide" };
            let source = json!(source);
            line = line
                .child(label(source.as_str().unwrap_or_default(), 11., 400., t.dim))
                .child(
                    button(
                        format!("inspector-hide-{key}"),
                        format!("{action} {name} in this project"),
                        t,
                    )
                    .size(22., 22.)
                    .center()
                    .child(icon("eyeoff", 13., t.muted))
                    .group_opacity(if hidden { 1. } else { 0. }, 1.)
                    .on_press(move |s: &mut State, tx: &mut Tx| toggle_hidden(s, &key, tx)),
                );
        }
        list = list.child(line);
    }
    if !any {
        let mut empty = row().center_y().gap(4.);
        if s.inspector.busy.contains("config.repo") {
            empty = empty.child(label("Loading scripts…", 12., 400., t.dim));
        } else if kind == "test" {
            empty = empty
                .child(label("No test scripts found.", 12., 400., t.dim))
                .child(link("inspector-add-test", "Add one", t).on_press(configure));
        } else {
            empty = empty.child(label("No commands found.", 12., 400., t.dim));
        }
        list = list.child(empty);
    }
    if hidden_count > 0 {
        let title = format!(
            "{hidden_count} hidden · {}",
            if all { "Hide" } else { "Show" }
        );
        list = list.child(
            link(&format!("inspector-hidden-{kind}"), &title, t).on_press(move |s: &mut State| {
                let shown = &mut s.inspector.show_hidden;
                if !shown.remove(kind) {
                    shown.insert(kind);
                }
            }),
        );
    }
    list
}

fn counts(run: &TestRun) -> String {
    if run.status == TestStatus::Running {
        return "running".into();
    }
    let mut text = format!("{} passed", run.passed);
    if run.failed != 0 {
        text.push_str(&format!(" · {} failed", run.failed));
    }
    if let Some(end) = run.ended_at {
        let elapsed = end.saturating_sub(run.started_at).max(0);
        text.push_str(&if elapsed < 1000 {
            format!(" · {elapsed}ms")
        } else {
            format!(" · {:.1}s", elapsed as f64 / 1000.)
        });
    }
    text
}

fn result(s: &State, run: &TestRun) -> El {
    let t = &s.theme;
    let (symbol, color) = match run.status {
        TestStatus::Passed => ("✓", t.idle),
        TestStatus::Running => ("…", t.working),
        _ => ("✗", t.error),
    };
    let failed = run.status == TestStatus::Failed;
    let open = s.inspector.expanded.get(&run.id).copied().unwrap_or(failed);
    let id = run.id.clone();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64;
    let age = match now.saturating_sub(run.started_at).max(0) / 60_000 {
        0 => "now".to_owned(),
        m @ 1..60 => format!("{m}m"),
        m @ 60..1440 => format!("{}h", m / 60),
        m => format!("{}d", m / 1440),
    };
    let mut card = col()
        .w_full()
        .radius(8.)
        .fill(c(if failed { t.error_panel } else { t.elevated }))
        .child(
            button(format!("inspector-result-{id}"), &run.name, t)
                .w_full()
                .h(29.)
                .px(8.)
                .gap(8.)
                .child(mono(symbol, 12., color).w(12.))
                .child(label(&run.name, 12., 600., t.text).shrink().truncate())
                .child(label(counts(run), 11., 400., t.muted))
                .child(spring())
                .child(label(age, 11., 400., t.dim))
                .on_press(move |s: &mut State| {
                    s.inspector.expanded.insert(id.clone(), !open);
                }),
        );
    if open {
        let mut details = col()
            .w_full()
            .gap(8.)
            .px(8.)
            .py(6.)
            .border_sides([1., 0., 0., 0.], c(t.divider));
        for (i, f) in run.failures.iter().enumerate() {
            let location = if let Some(file) = &f.file {
                let path = file.clone();
                let line = f.line.unwrap_or(1) as usize;
                button(
                    format!("inspector-location-{}-{i}", run.id),
                    "Open in editor",
                    t,
                )
                .w_full()
                .child(
                    mono(format!("{file}:{line}"), 11.5, t.working)
                        .shrink()
                        .truncate(),
                )
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    crate::editor::open_at(s, path.clone(), line, tx)
                })
            } else {
                label("no location", 11.5, 400., t.dim)
            };
            let mut item = col().w_full().gap(2.).child(location);
            if !f.name.is_empty() {
                item = item.child(label(&f.name, 12., 500., t.text).wrap());
            }
            if !f.message.is_empty() {
                item = item.child(mono(&f.message, 11.5, t.muted).wrap().selectable(true));
            }
            if crate::settings::packages::supported(s) && s.machine(&run.session_id).is_empty(){
                let (sid,id,name)=(run.session_id.clone(),run.id.clone(),f.name.clone());
                item=item.child(button(format!("review-failure-{id}-{i}"),"Review failure",t)
                    .child(label("Review failure",12.,500.,t.accent))
                    .on_press(move|s:&mut State,tx:&mut Tx|crate::settings::packages::review_failure(s,&sid,&id,Some(i),&name,tx)));
            }
            details = details.child(item);
        }
        if run.failures.is_empty() && !run.output.is_empty() {
            let tail = run
                .output
                .lines()
                .skip(run.output.lines().count().saturating_sub(30))
                .collect::<Vec<_>>()
                .join("\n");
            details = details.child(mono(tail, 11., t.muted).wrap().selectable(true));
        }
        card = card.child(details);
    }
    card
}

fn services(s: &State, sv: &ServicesState) -> El {
    let t = &s.theme;
    let mut list = col().gap(5.);
    for item in &sv.services {
        let name = item.name.clone();
        let running = item.state == ServiceState::Running;
        let color = match item.state {
            ServiceState::Running if item.health.as_deref() != Some("unhealthy") => t.idle,
            ServiceState::Running | ServiceState::Dead | ServiceState::Restarting => t.error,
            _ => t.stopped,
        };
        let expanded = s.inspector.service.as_ref() == Some(&name);
        let summary = if item.errors != 0 {
            format!("{} errors", item.errors)
        } else if running {
            let mut parts: Vec<String> = item.ports.first().cloned().into_iter().collect();
            if let Some(mem) = item.mem {
                parts.push(format!("{:.0} MB", mem / 1048576.));
            }
            parts.join(" · ")
        } else {
            json!(item.state).as_str().unwrap_or_default().to_owned()
        };
        list = list.child(
            button(format!("inspector-service-{name}"), &name, t)
                .w_full()
                .gap(6.)
                .child(dot(color))
                .child(label(&name, 12., 500., t.text).truncate().shrink())
                .child(spring())
                .child(mono(
                    summary,
                    11.,
                    if item.errors != 0 { t.error } else { t.dim },
                ))
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    s.inspector.logs.clear();
                    s.inspector.service = (!expanded).then(|| name.clone());
                    if !expanded {
                        logs(s, &name, tx);
                    }
                }),
        );
        if expanded {
            let mut details = col()
                .w_full()
                .gap(4.)
                .padding(8.)
                .radius(6.)
                .fill(c(t.elevated))
                .child(label(&item.status, 12., 400., t.muted).wrap());
            for value in item.image.iter().chain(&item.ports) {
                details = details.child(mono(value, 11., t.dim).wrap().selectable(true));
            }
            if let Some(busy) = &sv.busy {
                details = details.child(label(busy, 12., 400., t.waiting));
            } else {
                let mut buttons = row().gap(4.);
                for (title, op) in [
                    if running {
                        ("Stop", "stop")
                    } else {
                        ("Start", "start")
                    },
                    ("Restart", "restart"),
                    ("Reload logs", "logs"),
                ] {
                    let name = item.name.clone();
                    buttons =
                        buttons.child(link(&format!("inspector-service-{op}"), title, t).on_press(
                            move |s: &mut State, tx: &mut Tx| {
                                if op == "logs" {
                                    logs(s, &name, tx)
                                } else {
                                    action(s, &name, op, tx)
                                }
                            },
                        ));
                }
                if running && !s.sample {
                    let name = item.name.clone();
                    buttons = buttons.child(link("inspector-service-shell","Shell",t)
                        .on_press(move |s:&mut State,tx:&mut Tx|shell(s,&name,tx)));
                }
                details = details.child(buttons);
            }
            if !s.inspector.logs.is_empty() {
                details = details.child(
                    mono(s.inspector.logs.join("\n"), 11., t.muted)
                        .wrap()
                        .selectable(true),
                );
            }
            list = list.child(details);
        }
    }
    if let Some(error) = &sv.error {
        list = list.child(label(error, 12., 400., t.error).wrap());
    }
    group(s, "services", "Docker Compose", None, list)
}

fn editor(s: &State, path: &str, text: &TextEdit) -> El {
    let t = &s.theme;
    let input = text_input(text, TextStyle::new(12., 400.).mono().lh(18.))
        .key(CONFIG)
        .label("saturn.toml")
        .w_full()
        .h(240.)
        .padding(8.)
        .fill(c(t.background))
        .color(c(t.text))
        .radius(6.)
        .border(1., c(if text.focused { t.accent } else { t.border }))
        .caret(c(t.text), c(t.working).alpha(0.35))
        .on_edit_opt(|s: &mut State| s.inspector.edit.as_mut().map(|(_, edit)| edit));
    col()
        .w_full()
        .gap(6.)
        .child(mono(path, 11.5, t.muted).wrap())
        .child(input)
        .child(
            row()
                .gap(6.)
                .child(
                    link("inspector-cancel", "Cancel", t)
                        .on_press(|s: &mut State| s.inspector.edit = None),
                )
                .child(
                    link(
                        "inspector-save",
                        if s.inspector.busy.contains("config.write") {
                            "Saving…"
                        } else {
                            "Save"
                        },
                        t,
                    )
                    .on_press(save),
                ),
        )
}

pub fn render(s: &State, _cx: &mut Cx<State>) -> El {
    let t = &s.theme;
    let pane = &s.inspector;
    let mut panel = col()
        .key("inspector-panel")
        .role("complementary")
        .label("Inspector")
        .w_full()
        .h_full()
        .fill(c(t.side))
        .border_sides([0., 0., 0., 1.], c(t.divider))
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .pt(6.)
        .pb(12.)
        .child(session(s));
    if s.active().is_none() {
        return panel;
    }
    if let Some(list)=tasks::sidebar(s) {
        panel=panel.child(group(s,"tasks","Delegated tasks",None,list));
    }
    let cfg = pane.config.as_ref();
    let refresh = button("inspector-refresh", "Reload scripts", t)
        .size(24., 24.)
        .center()
        .child(icon("refresh", 13., t.muted))
        .on_press(refresh);
    let tests = scripts(
        s,
        "test",
        cfg.into_iter()
            .flat_map(|cfg| &cfg.tests)
            .map(|test| (test.name.as_str(), test.run.as_str(), test.source)),
    );
    let mut body = col().gap(6.).child(tests);
    for run in &pane.runs {
        body = body.child(result(s, run));
    }
    panel = panel.child(group(s, "tests", "Tests", Some(refresh), body));
    if crate::settings::packages::visible(s,"services") {
        let surface="view.services";
        if !crate::view::components::wraps(s,surface){
            panel=panel.child(crate::view::components::decorate(s,surface,rune_ui::el()));
        }else if let Some(sv)=&pane.services && sv.compose.is_some() {
            panel=panel.child(crate::view::components::decorate(s,surface,services(s, sv)));
        }
    }
    let commands = scripts(
        s,
        "command",
        cfg.into_iter()
            .flat_map(|cfg| &cfg.commands)
            .map(|cmd| (cmd.name.as_str(), cmd.run.as_str(), cmd.source)),
    );
    let mut body = col().gap(6.).child(commands);
    if let Some((path, edit)) = &pane.edit {
        body = body.child(editor(s, path, edit));
    } else {
        let title = if cfg.is_some_and(|c| c.has_config) {
            "Edit saturn.toml…"
        } else {
            "Create saturn.toml…"
        };
        body = body.child(link("inspector-configure", title, t).on_press(configure));
    }
    for message in cfg.into_iter().flat_map(|cfg| &cfg.errors) {
        body = body.child(label(message, 12., 400., t.error).wrap());
    }
    panel = panel.child(group(s, "commands", "Commands", None, body));
    for (&method, message) in &pane.errors {
        panel = panel.child(
            row()
                .w_full()
                .gap(4.)
                .center_y()
                .px(12.)
                .py(6.)
                .child(label(message, 12., 400., t.error).wrap().grow(1.).shrink())
                .child(
                    button(format!("inspector-error-{method}"), "Dismiss", t)
                        .size(20., 20.)
                        .center()
                        .child(icon("x", 12., t.muted))
                        .on_press(move |s: &mut State| {
                            s.inspector.errors.remove(method);
                        }),
                ),
        );
    }
    panel
}
