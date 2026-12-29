//! In-memory daemon for the desktop sample. Replies are consumed by exactly
//! the same store and view observers as a live connection. No subprocesses.
use std::collections::BTreeMap;

use crate::{
    chat,
    client::{Reply, Response},
    sidebar,
};
use serde_json::{Value, json};

#[derive(Default)]
pub struct Sample {
    projects: Vec<Value>,
    app: Value,
    // None follows the installed profile. A chosen theme is local to this sample.
    preview_theme: Option<Option<String>>,
    worktrees: Value,
    design: crate::design::Sample,
    sessions: Vec<Value>,
    messages: BTreeMap<String, Vec<Value>>,
    plans: BTreeMap<(String,String),String>,
    images: BTreeMap<String, Value>,
    resume: BTreeMap<String, Value>,
}

impl Sample {
    pub fn new() -> Self {
        let mut sessions = sidebar::sessions();
        sessions.extend(sidebar::settled());
        Self {
            sessions,
            projects: sidebar::projects(),
            app: json!({}),
            worktrees: json!({"cleanup":false,"idleDays":7,"list":[{"projectId":"saturn","repo":"saturn","path":"/sample/worktrees/saturn","branch":"saturn/f-forberedet-llm-wiki-og","sessions":1,"dirty":false,"merged":false,"lastActivity":0}]}),
            messages: BTreeMap::from([("0".to_owned(), chat::transcript())]),
            ..Self::default()
        }
    }

    pub fn call(&mut self, method: &str, params: &Value) -> (Reply, Option<Response>) {
        let result = self.answer(method, params);
        let event = result.as_ref().ok().and_then(|v| {
            let (event, data) = match method {
                "chat.interrupt" => (
                    "chat.status",
                    json!({"sessionId": params["id"], "busy":false,"approvals":[]}),
                ),
                "chat.send" | "chat.plan" => {
                    ("chat.item", json!({"sessionId": params["id"], "item": v}))
                }
                "projects.create" | "projects.add" | "projects.clone" => ("project.changed", v.clone()),
                "sessions.settle" if params["dryRun"] != true => {
                    ("session.removed", json!({"id":params["id"]}))
                }
                "sessions.archive" | "sessions.rename" | "chat.access" | "chat.switch"
                | "chat.effort" | "chat.branch" | "sessions.shellHere" | "sessions.create"
                | "compose.start" | "compose.plan" | "sessions.view" => ("session.changed", v.clone()),
                _ => return None,
            };
            Some(Response::Event(String::new(), event, data))
        });
        (result, event)
    }

    fn session(&mut self, id: &str) -> Result<&mut Value, String> {
        self.sessions
            .iter_mut()
            .find(|row| row["id"] == id)
            .ok_or_else(|| format!("Unknown sample thread {id}"))
    }

    fn user_item(&mut self, id: &str, text: &Value, images: &Value) -> Value {
        let mut item = json!({"id": id, "kind": "user", "text": text});
        if let Some(images) = images.as_array() {
            item["images"] = images
                .iter()
                .map(|image| {
                    let key = format!("image-{}", self.images.len());
                    self.images.insert(key.clone(), image.clone());
                    Value::String(key)
                })
                .collect();
        }
        item
    }

    fn answer(&mut self, method: &str, p: &Value) -> Result<Value, String> {
        let id = p["id"].as_str().unwrap_or_default();
        Ok(match method {
            m if m.starts_with("design.") => return self.design.call(m, p),
            "worktrees.list" | "worktrees.set" => {
                for key in ["cleanup", "idleDays"] {
                    if !p[key].is_null() {
                        self.worktrees[key] = p[key].clone();
                    }
                }
                self.worktrees.clone()
            }
            "plugins.get" | "plugins.set" => {
                let config = saturn_base::paths::paths().config;
                let mut cfg = crate::load_config(&config)
                    .map_err(|e| e.to_string())?
                    .plugins;
                if method == "plugins.set" {
                    // Theme colors are the only plugin data the sample applies.
                    self.preview_theme = Some((p["active"] == true).then(|| id.to_owned()));
                }
                if let Some(theme) = &self.preview_theme {
                    cfg.theme.clone_from(theme);
                }
                let state = saturn_tools::plugins::state(&config, &cfg);
                if p["themePreviews"] == true {
                    json!(saturn_tools::plugins::with_theme_previews(&config, state))
                } else {
                    json!(state)
                }
            }
            "app.get" => self.app.clone(),
            "app.set" => {
                let patch = p["patch"].as_object().ok_or("Missing preferences patch")?;
                for (key, value) in patch {
                    self.app[key] = value.clone();
                }
                self.app.clone()
            }
            "hello" => json!({"machine":"thor"}),
            "projects.list" => self.projects.clone().into(),
            "projects.add" | "projects.create" | "projects.clone" => {
                let repo=p["url"].as_str().unwrap_or_default().trim_end_matches('/').rsplit('/').next().unwrap_or_default().trim_end_matches(".git");
                let fake = format!("/sample/{}", p["name"].as_str().unwrap_or(repo));
                let path = p["paths"][0].as_str().unwrap_or(&fake);
                let name = p["name"].as_str().unwrap_or_else(|| {
                    path.trim_end_matches('/')
                        .rsplit('/')
                        .next()
                        .unwrap_or(path)
                });
                let project = json!({"name":name,"id":format!("project-{}",self.projects.len()),"createdAt":0,"repos":[{"name":name,"path":path}],"wiki":null});
                self.projects.push(project.clone());
                project
            }
            "agents.list" => json!([
                {"name":"codex","run":"codex","models":["gpt-6.3-astra"],"chat":"codex"},
                {"name":"claude","run":"claude","models":["claude-opus-4-7"],"chat":"claude"},
                {"name":"pi","run":"pi","models":[],"chat":"pi"}
            ]),
            "sessions.settle" => {
                let row = self.session(id)?;
                if p["dryRun"] != true {
                    row["archived"] = true.into();
                    row["settledAt"] = row["lastActivity"].clone();
                }
                json!({"path":format!("sample/wiki/{id}.md")})
            }
            "sessions.view" => {
                let row = self.session(id)?;
                row["view"] = p["view"].clone();
                row.clone()
            }
            "sessions.list" => self
                .sessions
                .iter()
                .filter(|s| s["archived"] != true)
                .cloned()
                .collect(),
            "sessions.search" => {
                let query = p["query"].as_str().unwrap_or_default().to_lowercase();
                self.sessions
                    .iter()
                    .filter(|row| {
                        (p["settledOnly"] != true || row["archived"] == true)
                            && row["title"]
                                .as_str()
                                .unwrap_or_default()
                                .to_lowercase()
                                .contains(&query)
                    })
                    .take(p["limit"].as_u64().unwrap_or(500) as usize)
                    .map(|row| json!({"session":row,"snippet":null}))
                    .collect()
            }
            "sessions.rename" | "sessions.archive" | "chat.access" | "chat.switch"
            | "chat.effort" => {
                let row = self.session(id)?;
                let fields: &[&str] = match method {
                    "sessions.rename" => &["title"],
                    "sessions.archive" => &["archived"],
                    "chat.access" => &["access"],
                    "chat.effort" => &["effort"],
                    _ => &["agent", "model"],
                };
                for &key in fields {
                    if !p[key].is_null() {
                        row[key] = p[key].clone();
                    }
                }
                row.clone()
            }
            "compose.preview" => json!({"display":format!("{} {:?} {:?}",p["agent"].as_str().unwrap_or_default(),p["model"].as_str().unwrap_or_default(),p["prompt"].as_str().unwrap_or_default())}),
            "compose.start" | "compose.plan" | "sessions.create" | "sessions.shellHere" | "chat.branch" => {
                let mut row = if id.is_empty() {
                    self.sessions[0].clone()
                } else {
                    self.session(id)?.clone()
                };
                let new_id = format!("sample-{}", self.sessions.len());
                row["id"] = new_id.clone().into();
                row["title"] = p["title"].as_str().unwrap_or("New thread").into();
                for key in [
                    "projectId",
                    "branch",
                    "repo",
                    "parentId",
                    "agent",
                    "model",
                    "access",
                    "view",
                    "effort",
                ] {
                    if !p[key].is_null() {
                        row[key] = p[key].clone();
                    }
                }
                row["lastActivity"] = self
                    .sessions
                    .iter()
                    .filter_map(|row| row["lastActivity"].as_i64())
                    .max()
                    .unwrap_or(0)
                    .saturating_add(1000)
                    .into();
                row["archived"] = false.into();
                row["status"] = "idle".into();
                if method == "sessions.shellHere" || p["kind"] == "shell" {
                    let source = self
                        .session(id)
                        .ok()
                        .and_then(|r| r["title"].as_str())
                        .unwrap_or("Terminal");
                    row["title"] = format!("Shell · {source}").into();
                    row["kind"] = "shell".into();
                    row["view"] = "terminal".into();
                    row["agent"] = Value::Null;
                    row["driver"] = Value::Null;
                    row["status"] = "running".into();
                }
                if method == "chat.branch" {
                    let source = self.messages.get(id).ok_or("Unknown chat")?;
                    let at = source
                        .iter()
                        .position(|m| m["id"] == p["message"])
                        .ok_or("Message not found")?;
                    let count = if !p["fresh"].is_null() {
                        if p["before"] != true {
                            return Err("A fresh chat starts before the first message".into());
                        }
                        if source[..at].iter().any(|m| m["kind"] == "user") {
                            return Err("The first message changed.".into());
                        }
                        if let Some(title) = p["fresh"]["title"].as_str() {
                            row["title"] = title.into();
                        }
                        row["createdAt"] = row["lastActivity"].clone();
                        0
                    } else {
                        at + usize::from(p["before"] != true)
                    };
                    self.messages.insert(new_id, source[..count].to_vec());
                }
                if let Some(prompt) = p["prompt"].as_str() {
                    row["title"] = prompt
                        .lines()
                        .next()
                        .unwrap_or_default()
                        .chars()
                        .take(60)
                        .collect::<String>()
                        .into();
                    row["agent"] = p["agent"].clone();
                    row["driver"] = p["agent"].clone();
                    let first = self.user_item("first", &p["prompt"], &p["images"]);
                    let mut items=vec![first];
                    if method=="compose.plan" {
                        items.push(json!({"id":"sample-plan","kind":"assistant","text":"# Release checklist\n\n## Summary\n\n1. Review the changes.\n2. Test the release.\n3. Prepare the release notes."}));
                    }
                    self.messages.insert(row["id"].as_str().unwrap_or_default().to_owned(),items);
                }
                self.sessions.push(row.clone());
                row
            }
            "chat.statuses" | "chat.limited" => json!([]),
            "chat.get" => {
                self.session(id)?;
                let items = self.messages.entry(id.to_owned()).or_default();
                json!({"sessionId":id, "items":items, "busy":false, "approvals":[], "ready":true})
            }
            "chat.interrupt" => Value::Null,
            "images.get" => self.images.get(id).cloned().ok_or("Unknown image")?,
            "chat.send" | "chat.plan" => {
                self.session(id)?;
                let key = format!("local-{}", self.messages.get(id).map_or(0, Vec::len));
                let next = self.user_item(&key, &p["text"], &p["images"]);
                self.messages
                    .entry(id.to_owned())
                    .or_default()
                    .push(next.clone());
                next
            }
            "chat.resume" => {
                let mode = self
                    .resume
                    .entry(id.to_owned())
                    .or_insert_with(|| json!({"mode":"off"}));
                if p["mode"].is_string() {
                    mode["mode"] = p["mode"].clone();
                }
                mode.clone()
            }
            "chat.suggestions" => json!({"enabled":p["enabled"]}),
            "chat.turns" | "chat.context" if id == "0" => {
                chat::sample_meta(method).unwrap_or_default()
            }
            "chat.savePlan" => {
                self.session(id)?;
                let filename=p["filename"].as_str().ok_or("Missing filename")?;
                let key=(id.to_owned(),filename.to_owned());
                if self.plans.contains_key(&key){return Err("File already exists.".into());}
                self.plans.insert(key,p["text"].as_str().ok_or("Missing text")?.to_owned());
                json!(filename)
            }
            "chat.turns" if self.messages.get(id).is_some_and(|items|items.iter().any(|i|i["id"]=="sample-plan")) => json!([{"id":"sample-plan","plan":true}]),
            "chat.turns" => json!([]),
            "chat.context" => json!({}),
            _ => return Err(format!("{method} needs a connected Saturn daemon.")),
        })
    }
}
