use async_channel::{Receiver, unbounded};
use gpui::{AppContext as _, Entity, TestAppContext};
use serde_json::{Value, json};

use super::*;
use crate::chat::Kind;

struct Rig {
    store: Entity<Store>,
    inbox: Vec<Receiver<Request>>,
}

fn session(id: &str, at: i64) -> Value {
    json!({
        "id": id, "projectId": "p", "repo": "", "branch": null, "cwd": "/", "kind": "agent", "agent": "claude", "model": null,
        "command": [], "title": id, "titleLocked": true, "status": "idle", "exitCode": null, "archived": false, "createdAt": 0,
        "lastActivity": at, "prompt": null, "settledAt": null, "summaryPath": null, "view": "chat", "driver": "claude",
        "ref": null, "access": "ask", "parentId": null
    })
}

fn with(mut v: Value, key: &str, to: Value) -> Value {
    v[key] = to;
    v
}

fn project(id: &str, remote: &str) -> Value {
    json!({ "id": id, "name": id, "repos": [{ "name": "r", "path": "/r", "remote": remote }], "wiki": null, "createdAt": 0 })
}

fn chat(id: &str, busy: bool) -> Value {
    json!({
        "sessionId": id, "busy": busy, "approvals": [], "ready": true,
        "items": [{ "kind": "assistant", "id": "a", "text": "hi" }, { "kind": "hologram", "id": "b" }]
    })
}

impl Rig {
    fn new(cx: &mut TestAppContext) -> Self {
        let (tx, rx) = unbounded();
        let (tx2, rx2) = unbounded();
        let machines = vec![Machine::new("", "saturnd", tx), Machine::new("thor", "thor", tx2)];
        Self {
            store: cx.new(|_| Store::new(machines)),
            inbox: vec![rx, rx2],
        }
    }

    fn link(&self, machine: &str, link: Link, cx: &mut TestAppContext) {
        self.store.update(cx, |s, cx| s.link(machine, link, None, cx));
    }

    /// Answers the next request, which must be `method`, and returns its params.
    fn answer(&self, machine: usize, method: &str, with: Result<Value, String>, cx: &mut TestAppContext) -> Value {
        let r = self.inbox[machine].try_recv().unwrap_or_else(|_| panic!("no {method}"));
        assert_eq!(r.method, method);
        let change = (r.answer)(with);
        self.store.update(cx, |s, cx| change(s, cx));
        r.params
    }

    fn quiet(&self) -> bool {
        self.inbox.iter().all(|i| i.is_empty())
    }

    fn event(&self, machine: &str, name: &str, data: Value, cx: &mut TestAppContext) {
        let change = Store::event(&machine.to_owned().into(), name, &data).expect("an event the store follows");
        self.store.update(cx, |s, cx| change(s, cx));
    }

    fn load(&self, sessions: Value, cx: &mut TestAppContext) {
        self.link("", Link::Open, cx);
        self.answer(0, "hello", Ok(json!({ "machine": "here" })), cx);
        self.answer(0, "projects.list", Ok(json!([project("p", "git@github.com:a/b.git")])), cx);
        self.answer(0, "sessions.list", Ok(sessions), cx);
        self.answer(0, "chat.statuses", Ok(json!([])), cx);
    }

    /// One session, open, with its chat loaded.
    fn ready(cx: &mut TestAppContext) -> Self {
        let rig = Self::new(cx);
        rig.load(json!([session("s", 1)]), cx);
        rig.answer(0, "chat.get", Ok(chat("s", false)), cx);
        rig
    }

    fn send(&self, text: &'static str, cx: &mut TestAppContext) -> bool {
        self.store.update(cx, |s, cx| s.send(text, cx))
    }

    fn status(&self, busy: bool, cx: &mut TestAppContext) {
        self.event("", "chat.status", json!({ "sessionId": "s", "busy": busy, "approvals": [] }), cx);
    }

    fn chat<R>(&self, cx: &mut TestAppContext, f: impl FnOnce(&Chat) -> R) -> R {
        self.store.read_with(cx, |s, _| f(s.chat().expect("a loaded chat")))
    }
}

#[gpui::test]
fn opens_the_latest_thread(cx: &mut TestAppContext) {
    let rig = Rig::new(cx);
    let list = json!([
        session("old", 1),
        session("new", 5),
        with(session("gone", 9), "status", json!("exited")),
        with(session("child", 8), "parentId", json!("new")),
        with(session("tui", 6), "view", json!("terminal")),
        with(session("shell", 7), "kind", json!("shell")),
        { "id": "from a newer saturnd" },
    ]);
    rig.load(list, cx);
    let asked = rig.answer(0, "chat.get", Ok(chat("new", false)), cx);
    assert_eq!(asked["id"], "new");
    rig.store.read_with(cx, |s, _| {
        assert_eq!(s.machines[0].name, "here");
        let shown: Vec<_> = s.groups()[0].sessions.iter().map(|s| s.id.clone()).collect();
        assert_eq!(shown, ["gone", "tui", "new", "old"]);
        assert_eq!(s.chat().unwrap().items.len(), 1);
    });
}

#[gpui::test]
fn follows_a_streamed_answer(cx: &mut TestAppContext) {
    let rig = Rig::ready(cx);
    let item = json!({ "kind": "tool", "id": "t", "name": "Bash", "summary": "ls", "detail": "ls", "output": null, "status": "running" });
    rig.event("", "chat.item", json!({ "sessionId": "s", "item": item }), cx);
    for part in ["one\n", "two"] {
        rig.event("", "chat.delta", json!({ "sessionId": "s", "itemId": "t", "text": part }), cx);
    }
    rig.event("", "chat.delta", json!({ "sessionId": "other", "itemId": "t", "text": "no" }), cx);
    rig.chat(cx, |c| {
        assert_eq!(c.items.len(), 2);
        assert_eq!(c.items[1].text, "one\ntwo");
        assert!(matches!(c.items[1].kind, Kind::Tool { .. }));
    });
}

#[gpui::test]
fn sends_one_message_at_a_time(cx: &mut TestAppContext) {
    let rig = Rig::ready(cx);
    assert!(rig.send("first", cx));
    assert!(rig.send("second", cx));
    let sent = rig.answer(0, "chat.send", Ok(Value::Null), cx);
    assert_eq!(sent, json!({ "id": "s", "text": "first" }));

    let rig = Rig::ready(cx);
    rig.status(true, cx);
    assert!(rig.send("first", cx));
    assert!(rig.send("second", cx));
    assert!(rig.quiet());
    let second = rig.chat(cx, |c| c.queue[1].id);
    rig.store.update(cx, |s, cx| s.send_now(second, cx));
    rig.answer(0, "chat.interrupt", Ok(Value::Null), cx);
    assert!(rig.quiet());
    rig.status(false, cx);
    rig.status(true, cx);
    assert_eq!(rig.answer(0, "chat.send", Ok(Value::Null), cx)["text"], "second");
    assert!(rig.quiet());
    assert_eq!(rig.chat(cx, |c| c.queue.len()), 1);
}

#[gpui::test]
fn an_unconfirmed_message_waits_for_the_user(cx: &mut TestAppContext) {
    let rig = Rig::ready(cx);
    rig.send("hello", cx);
    rig.answer(0, "chat.send", Err("connection closed".into()), cx);
    rig.status(false, cx);
    assert!(rig.quiet());
    assert!(rig.store.read_with(cx, |s, _| s.problem.is_some()));
    let id = rig.chat(cx, |c| c.queue[0].id);
    rig.store.update(cx, |s, cx| s.send_now(id, cx));
    rig.answer(0, "chat.send", Ok(Value::Null), cx);
    assert!(rig.chat(cx, |c| c.queue.is_empty()));
}

#[gpui::test]
fn loads_again_after_the_connection_was_lost(cx: &mut TestAppContext) {
    let rig = Rig::ready(cx);
    rig.link("", Link::Closed, cx);
    assert!(!rig.send("lost?", cx));
    assert_eq!(rig.chat(cx, |c| (c.items.len(), c.queue.len())), (1, 0));
    rig.load(json!([session("s", 1)]), cx);
    rig.answer(0, "chat.get", Ok(chat("s", true)), cx);
    assert!(rig.chat(cx, |c| c.busy));
    rig.link("", Link::Closed, cx);
    rig.load(json!([session("t", 1)]), cx);
    assert_eq!(rig.answer(0, "chat.get", Ok(chat("t", false)), cx)["id"], "t");
}

#[gpui::test]
fn archiving_the_open_thread_opens_another(cx: &mut TestAppContext) {
    let rig = Rig::new(cx);
    rig.load(json!([session("a", 2), session("b", 1)]), cx);
    rig.answer(0, "chat.get", Ok(chat("a", false)), cx);
    rig.event("", "session.changed", with(session("a", 3), "archived", json!(true)), cx);
    assert_eq!(rig.answer(0, "chat.get", Ok(chat("b", false)), cx)["id"], "b");
    rig.event("", "session.removed", json!({ "id": "b" }), cx);
    rig.store.read_with(cx, |s, _| assert!(s.active().is_none() && s.chat().is_none()));
}

#[gpui::test]
fn one_project_on_two_machines(cx: &mut TestAppContext) {
    let rig = Rig::ready(cx);
    rig.link("thor", Link::Open, cx);
    rig.answer(1, "hello", Ok(json!({ "machine": "other name" })), cx);
    let projects = json!([
        project("q", "https://github.com/A/b"),
        project("x", "https://github.com/a/x"),
        project("wiki", "")
    ]);
    rig.answer(1, "projects.list", Ok(projects), cx);
    rig.answer(
        1,
        "sessions.list",
        Ok(json!([with(session("far", 9), "projectId", json!("q"))])),
        cx,
    );
    let approval = json!({ "id": "1", "title": "Run?", "detail": "" });
    rig.answer(
        1,
        "chat.statuses",
        Ok(json!([{ "sessionId": "far", "busy": true, "approvals": [approval] }])),
        cx,
    );
    rig.store.read_with(cx, |s, _| {
        let groups = s.groups();
        assert_eq!(groups.iter().map(|g| g.name.as_ref()).collect::<Vec<_>>(), ["p", "x"]);
        assert_eq!(groups[0].sessions.iter().map(|s| s.id.as_ref()).collect::<Vec<_>>(), ["far", "s"]);
        assert!(groups[0].sessions[0].waiting);
        assert_eq!(s.machines[1].name, "thor");
        assert_eq!(s.active().unwrap().id, "s");
    });
    rig.store.update(cx, |s, cx| s.open("far", cx));
    assert_eq!(rig.answer(1, "chat.get", Ok(chat("far", true)), cx)["id"], "far");
    rig.store.update(cx, |s, cx| s.approve("1", ApprovalDecision::Allow, cx));
    let said = rig.answer(1, "chat.approve", Ok(Value::Null), cx);
    assert_eq!(said, json!({ "id": "far", "approval": "1", "decision": "allow" }));
}

#[test]
fn repo_keys() {
    for url in [
        "git@github.com:a/b.git",
        "https://github.com/A/b/",
        "ssh://git@github.com:22/a/b",
        "github.com/a/b",
    ] {
        assert_eq!(repo_key(url), "github.com/a/b", "{url}");
    }
}
