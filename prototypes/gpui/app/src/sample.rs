use std::{fs, path::Path};

use anyhow::{Context as _, Result};
use async_channel::unbounded;
use saturn_sdk::{
    gpui::{App, Entity, prelude::*},
    store::{Link, Machine, Request, Store},
};
use serde_json::{Value, json};

struct Session {
    title: String,
    items: Vec<Value>,
}

/// A store fed from memory instead of saturnd, for the benchmark and for trying a plugin on a long chat.
pub fn store(path: Option<&Path>, cx: &mut App) -> Result<Entity<Store>> {
    let first = match path {
        Some(p) => read(p)?,
        None => made("10,000 messages", 10_000),
    };
    let mut sessions = vec![first, made("Reconnect reloads the list", 100), made("Two messages", 2)];
    let (requests, inbox) = unbounded::<Request>();
    let (tx, rx) = unbounded();
    cx.background_spawn(async move {
        while let Ok(r) = inbox.recv().await {
            let answer = answer(&mut sessions, &r.method, &r.params);
            let _ = tx.try_send((r.answer)(answer));
        }
    })
    .detach();
    let store = cx.new(|_| Store::new(vec![Machine::new("", "Samples", requests)]));
    store.update(cx, |s, cx| s.link("", Link::Open, None, cx));
    Ok(crate::conn::feed(store, rx, cx))
}

fn answer(sessions: &mut [Session], method: &str, params: &Value) -> Result<Value, String> {
    let at = params["id"].as_str().and_then(|id| id.parse::<usize>().ok());
    Ok(match method {
        "projects.list" => json!([{ "id": "samples", "name": "Samples", "repos": [], "wiki": null, "createdAt": 0 }]),
        "sessions.list" => sessions.iter().enumerate().map(|(i, s)| row(i, &s.title)).collect(),
        "hello" => json!({ "machine": "Samples" }),
        "chat.statuses" => json!([]),
        "chat.get" => {
            let s = at.and_then(|i| sessions.get(i)).ok_or("no such session")?;
            json!({ "sessionId": params["id"], "items": s.items, "busy": false, "approvals": [], "ready": true })
        }
        _ => return Err("The samples have no agent.".into()),
    })
}

fn row(i: usize, title: &str) -> Value {
    json!({
        "id": i.to_string(), "projectId": "samples", "repo": "", "branch": null, "cwd": "", "kind": "agent", "agent": "sample",
        "model": null, "command": [], "title": title, "titleLocked": true, "status": "idle", "exitCode": null, "archived": false,
        "createdAt": 0, "lastActivity": 10 - i, "prompt": null, "settledAt": null, "summaryPath": null, "view": "chat",
        "driver": "claude", "ref": null, "access": "ask", "parentId": null
    })
}

fn item(i: usize, user: bool, text: &str) -> Value {
    json!({ "kind": if user { "user" } else { "assistant" }, "id": format!("m{i}"), "text": text })
}

/// Reads a Claude Code transcript, the same file saturnd reads a chat from.
fn read(path: &Path) -> Result<Session> {
    let raw = fs::read_to_string(path).with_context(|| path.display().to_string())?;
    let mut items = Vec::new();
    for line in raw.lines() {
        let v: Value = serde_json::from_str(line)?;
        let user = v["type"] == "user";
        if !user && v["type"] != "assistant" {
            continue;
        }
        let text = match &v["message"]["content"] {
            Value::String(s) => s.clone(),
            Value::Array(parts) => parts.iter().filter_map(|p| p["text"].as_str()).collect::<Vec<_>>().join("\n\n"),
            _ => String::new(),
        };
        if !text.is_empty() {
            items.push(item(items.len(), user, &text));
        }
    }
    Ok(Session {
        title: path.file_stem().unwrap_or_default().to_string_lossy().into_owned(),
        items,
    })
}

fn made(title: &str, n: usize) -> Session {
    let text = |i: usize| {
        if i.is_multiple_of(2) {
            return format!("Can you look at step {i} and tell me why the session list is reloaded when a machine reconnects?");
        }
        let code = if i % 6 == 1 {
            "```ts\nexport function keep(id: string): boolean {\n  const s = sessions.get(id);\n  return !!s && !s.archived;\n}\n```\n\n"
        } else {
            ""
        };
        format!(
            "The reload in step {i} comes from **reconcile**, which runs once per connection.\n\n- It compares `sessions.list` with the store\n- It keeps rows that did not change\n- It drops tabs whose session is gone\n\n{code}So the fix is to wait until every machine has answered before the tabs are restored."
        )
    };
    Session {
        title: title.to_owned(),
        items: (0..n).map(|i| item(i, i % 2 == 0, &text(i))).collect(),
    }
}
