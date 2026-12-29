//! Live session details. Queries are scoped to the visible session. The
//! isolated sample never dispatches commands, writes files or touches Docker.
pub(crate) mod tasks;
pub(crate) mod workers;
mod view;
pub use view::render;

use crate::State;
use rune_ui::{TextEdit, Tx};
use saturn_base::protocol::{
    CommandDef, ConfigSource, RepoConfig, ServicesState, Session, TestDef, TestRun, TestStatus,
};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub struct Inspector {
    tasks: tasks::Tasks,
    workers: workers::Workers,
    session: String,
    generation: u64,
    busy: HashSet<&'static str>,
    stale: HashSet<&'static str>,
    next: f64,
    config: Option<RepoConfig>,
    runs: Vec<TestRun>,
    services: Option<ServicesState>,
    service: Option<String>,
    logs: Vec<String>,
    errors: HashMap<&'static str, String>,
    closed: HashSet<&'static str>,
    expanded: HashMap<String, bool>,
    show_hidden: HashSet<&'static str>,
    edit: Option<(String, TextEdit)>,
    sample_configs: HashMap<(String, String), String>,
}

impl Inspector {
    fn reset(&mut self) {
        *self = Self {
            generation: self.generation.wrapping_add(1),
            tasks: std::mem::take(&mut self.tasks),
            closed: std::mem::take(&mut self.closed),
            sample_configs: std::mem::take(&mut self.sample_configs),
            ..Default::default()
        };
    }

    fn set_runs(&mut self, runs: Vec<TestRun>, tx: &mut Tx) {
        self.expanded
            .retain(|id, _| runs.iter().any(|r| &r.id == id));
        self.runs = runs;
        if self.runs.iter().any(|r| r.status == TestStatus::Running) {
            self.next = tx.clock() + 2.;
            tx.wake_at(self.next);
        }
    }
}

pub fn open(s: &mut State, tx: &mut Tx) {
    let Some(id) = s.active.clone() else {
        close(s, tx);
        return;
    };
    if s.inspector.session != id {
        s.inspector.reset();
        s.inspector.session = id;
    }
    refresh(s, tx);
}

pub fn close(s: &mut State, _tx: &mut Tx) {
    s.inspector.reset();
}

pub(crate) fn services_changed(s: &mut State, machine: &str, data: Value) {
    let Some(active) = s.active() else { return };
    if s.sample || active.id != s.inspector.session || s.machine(&active.id) != machine
        || !crate::settings::packages::native(s, "services")
    {
        return;
    }
    let Ok(state) = serde_json::from_value::<ServicesState>(data) else { return };
    if state.cwd != active.cwd {
        return;
    }
    if s.inspector.busy.contains("services.get") {
        s.inspector.stale.insert("services.get");
    }
    s.inspector.errors.remove("services.get");
    s.inspector.services = Some(state);
}

pub fn tick(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    if !s.inspector.session.is_empty() && !s.sample && now >= s.inspector.next {
        poll(s, tx);
    }
    let dirty=tasks::tick(s, now, tx);
    workers::tick(s,now,tx) || dirty
}

/// One in-flight request per operation. Ignore an old response even if the
/// same session was re-opened before the daemon finished processing it.
fn call(
    s: &mut State,
    method: &'static str,
    params: Value,
    tx: &mut Tx,
    apply: impl FnOnce(&mut State, Value, &mut Tx) -> Result<(), serde_json::Error> + 'static,
) {
    let generation = s.inspector.generation;
    let id = s.inspector.session.clone();
    if id.is_empty() || !s.inspector.busy.insert(method) {
        return;
    }
    // A read already in flight must not replace the result of a later
    // action, even when the daemon finishes executing that action first.
    let invalidated = match method {
        "config.write" => Some("config.repo"),
        "tests.run" => Some("tests.list"),
        "services.action" => Some("services.get"),
        _ => None,
    };
    if let Some(read) = invalidated
        && s.inspector.busy.contains(read)
    {
        s.inspector.stale.insert(read);
    }
    s.inspector.errors.remove(method);
    let finish = move |s: &mut State, result: Result<Value, String>, tx: &mut Tx| {
        if generation != s.inspector.generation {
            return;
        }
        s.inspector.busy.remove(method);
        if s.inspector.stale.remove(method) {
            return;
        }
        if let Err(message) = result.and_then(|v| apply(s, v, tx).map_err(|e| e.to_string())) {
            s.inspector.errors.insert(method, message);
        }
    };
    if s.sample {
        let result = sample(s, method, &params);
        finish(s, result, tx);
    } else {
        let machine = s.machine(&id).to_owned();
        s.request(&machine, method, params, finish);
    }
}

fn refresh(s: &mut State, tx: &mut Tx) {
    let Some(session) = s.active() else { return };
    let params =
        json!({"projectId":session.project_id,"repo":session.repo,"branch":session.branch});
    if !s.inspector.busy.contains("config.write") {
        call(s, "config.repo", params, tx, |s, v, _| {
            s.inspector.config = Some(serde_json::from_value(v)?);
            Ok(())
        });
    }
    poll(s, tx);
}

fn poll(s: &mut State, tx: &mut Tx) {
    let params = json!({"sessionId":s.inspector.session});
    s.inspector.next = tx.clock() + 15.;
    if !s.sample {
        tx.wake_at(s.inspector.next);
    }
    if !s.inspector.busy.contains("tests.run") {
        call(s, "tests.list", params.clone(), tx, |s, v, tx| {
            s.inspector.set_runs(serde_json::from_value(v)?, tx);
            Ok(())
        });
    }
    if crate::settings::packages::native(s,"services") && !s.inspector.busy.contains("services.action") {
        call(s, "services.get", params, tx, |s, v, _| {
            s.inspector.services = serde_json::from_value(v)?;
            Ok(())
        });
    }
}

pub fn show(s:&mut State,section:&str,tx:&mut Tx){
    open(s,tx);
    let id=if section=="services"{"services"}else{"tests"};
    s.inspector.closed.remove(id);
    tx.scroll_to("inspector-panel",0.,0.);
}

pub fn run(s: &mut State, kind: &str, name: &str, tx: &mut Tx) {
    let params = json!({"sessionId":s.inspector.session,"name":name});
    if kind == "test" {
        call(s, "tests.run", params, tx, |s, v, tx| {
            let item: TestRun = serde_json::from_value(v)?;
            let mut runs = std::mem::take(&mut s.inspector.runs);
            runs.retain(|old| old.id != item.id);
            runs.insert(0, item);
            s.inspector.set_runs(runs, tx);
            Ok(())
        });
    } else {
        call(s, "commands.run", params, tx, |s, v, tx| {
            let session: Session = serde_json::from_value(v)?;
            let action = format!("terminal:{}", session.id);
            let machine = s.machine(&s.inspector.session).to_owned();
            s.put_session(&machine, session);
            s.dispatch(&action, tx);
            Ok(())
        });
    }
}

fn toggle_hidden(s: &mut State, key: &str, tx: &mut Tx) {
    let Some(project) = s
        .active()
        .and_then(|a| s.projects.iter().find(|p| p.id == a.project_id))
    else {
        return;
    };
    let mut hidden = project.hidden.clone();
    if hidden.iter().any(|name| name == key) {
        hidden.retain(|name| name != key);
    } else {
        hidden.push(key.to_owned());
    }
    call(
        s,
        "projects.update",
        json!({"id":project.id,"hidden":hidden}),
        tx,
        |s, v, _| {
            let machine = s.machine(&s.inspector.session).to_owned();
            s.put_project(&machine, serde_json::from_value(v)?);
            Ok(())
        },
    );
}

const CONFIG: &str = "inspector-config";
fn configure(s: &mut State, tx: &mut Tx) {
    let Some(session) = s.active() else { return };
    call(
        s,
        "config.suggest",
        json!({"projectId":session.project_id,"repo":session.repo}),
        tx,
        |s, v, tx| {
            let path = serde_json::from_value(v["path"].clone())?;
            let body: String = serde_json::from_value(v["content"].clone())?;
            s.inspector.edit = Some((
                path,
                TextEdit::new(body)
                    .with_line_home_end(true)
                    .with_return_inserts_newline(true),
            ));
            tx.focus(CONFIG, false);
            Ok(())
        },
    );
}

fn save(s: &mut State, tx: &mut Tx) {
    let (Some(session), Some((_, edit))) = (s.active(), s.inspector.edit.as_ref()) else {
        return;
    };
    let snapshot = edit.text.clone();
    call(
        s,
        "config.write",
        json!({"projectId":session.project_id,"repo":session.repo,"content":snapshot}),
        tx,
        move |s, v, _| {
            s.inspector.config = Some(serde_json::from_value(v)?);
            if s.inspector
                .edit
                .as_ref()
                .is_some_and(|(_, edit)| edit.text == snapshot)
            {
                s.inspector.edit = None;
            }
            Ok(())
        },
    );
}

fn shell(s: &mut State, service: &str, tx: &mut Tx) {
    if s.sample || !crate::settings::packages::native(s,"services") {
        return;
    }
    call(s,"services.shell",json!({"sessionId":s.inspector.session,"service":service}),tx,|s,v,tx| {
        let session:Session=serde_json::from_value(v)?;
        let action=format!("terminal:{}",session.id);
        let owner=s.machine(&s.inspector.session).to_owned();
        s.put_session(&owner,session);
        s.dispatch(&action,tx);
        Ok(())
    });
    tx.request_poll();
}

fn logs(s: &mut State, service: &str, tx: &mut Tx) {
    let name = service.to_owned();
    call(
        s,
        "services.logs",
        json!({"sessionId":s.inspector.session,"service":name,"tail":60}),
        tx,
        move |s, v, tx| {
            if s.inspector.service.as_ref() == Some(&name) {
                s.inspector.logs = serde_json::from_value(v["lines"].clone())?;
            } else if let Some(current) = s.inspector.service.clone() {
                logs(s, &current, tx);
            }
            Ok(())
        },
    );
}

fn action(s: &mut State, service: &str, action: &str, tx: &mut Tx) {
    call(
        s,
        "services.action",
        json!({"sessionId":s.inspector.session,"service":service,"action":action}),
        tx,
        |s, v, tx| {
            s.inspector.services = Some(serde_json::from_value(v)?);
            s.inspector.next = tx.clock() + 1.;
            tx.wake_at(s.inspector.next);
            Ok(())
        },
    );
}

fn sample(s: &mut State, method: &str, params: &Value) -> Result<Value, String> {
    let session = s.active().ok_or("Select a session")?;
    let key = (session.project_id.clone(), session.repo.clone());
    let saved = s.inspector.sample_configs.get(&key);
    match method {
        "config.repo" | "config.write" => {
            if method == "config.write" {
                s.inspector.sample_configs.insert(
                    key.clone(),
                    params["content"]
                        .as_str()
                        .ok_or("Missing content")?
                        .to_owned(),
                );
            }
            Ok(json!(RepoConfig {
                path: "saturn.toml".into(),
                has_config: s.inspector.sample_configs.contains_key(&key),
                setup: Vec::new(),
                services: Default::default(),
                errors: Vec::new(),
                tests: ["test", "test:all", "test:rust"]
                    .map(|name| TestDef {
                        name: name.into(),
                        run: format!("bun run {name}"),
                        dir: None,
                        source: ConfigSource::PackageJson,
                        report: None,
                        reporter: None
                    })
                    .into(),
                commands: ["build", "daemon", "desktop", "e2e", "saturn", "typecheck"]
                    .map(|name| CommandDef {
                        name: name.into(),
                        run: format!("bun run {name}"),
                        dir: None,
                        source: ConfigSource::PackageJson
                    })
                    .into(),
            }))
        }
        "config.suggest" => Ok(
            json!({"path":"saturn.toml","content":saved.map(String::as_str).unwrap_or("# Sample checkout · changes are kept in memory\n") }),
        ),
        "tests.list" => Ok(json!([])),
        "services.get" => Ok(Value::Null),
        "projects.update" => {
            let mut p = s
                .projects
                .iter()
                .find(|p| p.id == key.0)
                .cloned()
                .ok_or("Missing project")?;
            p.hidden =
                serde_json::from_value(params["hidden"].clone()).map_err(|e| e.to_string())?;
            Ok(json!(p))
        }
        _ => Err("Open a connected session to run project scripts.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delayed_read_cannot_replace_a_newer_action() {
        let mut s = State::from_options(crate::Options {
            bundled: true,
            ..Default::default()
        });
        let mut tx = Tx::default();
        s.drain(&mut tx);
        open(&mut s, &mut tx);
        // Exercise the asynchronous path with no connection and supply replies in reverse order.
        s.sample = false;
        s.memory = None;
        call(&mut s, "tests.list", json!({}), &mut tx, |_, _, _| {
            panic!("stale read applied");
        });
        call(&mut s, "tests.run", json!({}), &mut tx, |_, _, _| Ok(()));
        assert_eq!(s.replies.len(), 2);
        assert!(s.inspector.stale.contains("tests.list"));
        for reply in &mut s.replies {
            if let crate::client::Response::Answer(_, value) = reply {
                *value = Ok(Value::Null);
            }
        }
        s.replies.make_contiguous().reverse();
        s.drain(&mut tx);
        assert!(s.inspector.busy.is_empty());
        assert!(s.inspector.stale.is_empty());
        assert!(s.inspector.errors.is_empty());
    }

    #[test]
    fn sample_config_and_visibility_are_isolated_and_never_execute() {
        let mut s = State::from_options(crate::Options {
            bundled: true,
            ..Default::default()
        });
        let mut tx = Tx::default();
        s.drain(&mut tx);
        let before = s.sequence;
        open(&mut s, &mut tx);
        let project = s.active().unwrap().project_id.clone();
        toggle_hidden(&mut s, "test:test", &mut tx);
        assert!(
            s.projects
                .iter()
                .find(|p| p.id == project)
                .unwrap()
                .hidden
                .iter()
                .any(|k| k == "test:test")
        );
        configure(&mut s, &mut tx);
        s.inspector
            .edit
            .as_mut()
            .unwrap()
            .1
            .replace_text("# in memory");
        save(&mut s, &mut tx);
        close(&mut s, &mut tx);
        open(&mut s, &mut tx);
        configure(&mut s, &mut tx);
        assert_eq!(s.inspector.edit.as_ref().unwrap().1.text, "# in memory");
        run(&mut s, "test", "test", &mut tx);
        assert!(s.inspector.errors.contains_key("tests.run"));
        assert_eq!(s.sequence, before);
    }
}
