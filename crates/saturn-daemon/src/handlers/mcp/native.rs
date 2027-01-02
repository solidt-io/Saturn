//! Named operations used by both local and bundled MCP publishers. This is
//! the only privileged boundary. Public tool names are never RPC methods.
use super::*;
use saturn_base::protocol::{
    BoardStatus, BoardTask, PlanUsage, Session, Task, TaskStatus, Usage, WikiFile,
};
use serde_json::Map;

const MAX_WAIT: f64 = 3000.0;

pub(super) struct Effect {
    pub receipt: String,
    pub provider: String,
    pub action: String,
    pub args: Value,
    pub session: String,
    pub packages: u64,
    pub check: crate::packages::AgentCheck,
}

pub(super) struct Output {
    pub data: Value,
    pub text: String,
    pub artifact: Option<String>,
}

pub(super) fn format_data(data: &Value) -> String {
    data.as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| data.to_string())
}

impl Output {
    pub fn reply(data: Value) -> Self {
        Self {
            text: format_data(&data),
            data,
            artifact: None,
        }
    }
}

impl Effect {
    pub fn read_only(&self) -> bool {
        matches!(
            self.action.as_str(),
            "agents.wait"
                | "agents.status"
                | "usage.plans"
                | "workers.list"
                | "workers.jobs"
                | "workers.pending"
                | "workers.result"
                | "workflows.status"
                | "sessions.changes"
                | "orchestrator.overview"
                | "orchestrator.read"
        )
    }

    pub async fn preview(&mut self, core: &Core, call_id: &str) -> R<Option<Value>> {
        if self.action == "browser.open" {
            let url = browser::address(&self.args)?;
            self.args["url"] = json!(url);
            return Ok(Some(
                json!({"url":url,"destination":"Local Saturn browser"}),
            ));
        }
        if self.action != "workflows.run" {
            return Ok(None);
        }
        let fields = self
            .args
            .as_object()
            .context("Expected workflow arguments")?;
        ensure!(
            fields.keys().all(|k| matches!(
                k.as_str(),
                "id" | "prompt" | "worktree" | "testRunId" | "failureIndex"
            )),
            "Unknown workflow argument"
        );
        self.args["sessionId"] = json!(self.session);
        self.args["requestId"] = json!(call_id);
        let preview = core
            .handle_workflows("workflows.preview", self.args.clone())
            .await?;
        self.args["revision"] = preview["revision"].clone();
        self.args["previewId"] = preview["preview"].clone();
        Ok(Some(preview))
    }

    pub async fn run(self, core: &Core) -> R<Output> {
        if self.action == "browser.open" {
            return Ok(Output::reply(core.request_browser(&self).await?));
        }
        let mut host = Host {
            core,
            effect: &self,
            raw: None,
        };
        let a = self.args.as_object().context("Expected action arguments")?;
        let text = match self.action.as_str() {
            "workflows.run" | "workflows.status" => {
                let run = if self.action == "workflows.run" {
                    core.handle_workflows("workflows.run", self.args.clone())
                        .await?
                } else {
                    core.handle_workflows("workflows.get", json!({"runId":a.get("runId")}))
                        .await?
                };
                ensure!(
                    run["sessionId"] == self.session,
                    "Unknown workflow run in this session"
                );
                let steps=run["steps"].as_array().into_iter().flatten().map(|s|json!({
                    "id":s["id"],"status":s["status"],"result":s["result"],"dispatchId":s["dispatchId"]
                })).collect::<Vec<_>>();
                let summary = json!({"runId":run["runId"],"id":run["id"],"status":run["status"],
                    "index":run["index"],"steps":steps,"error":run["error"]});
                host.raw = Some(summary.clone());
                summary.to_string()
            }
            n if n.starts_with("command:") => format_data(&host.call(n, self.args.clone()).await?),
            _ => run_action(&mut host, &self.session, &self.action, a).await?,
        };
        let data = host.raw.context("No MCP action result")?;
        let artifact = match self.action.as_str() {
            "agents.delegate" => data["id"].as_str(),
            "workers.start" | "workers.enqueue" => data["job"].as_str(),
            "workflows.run" => data["runId"].as_str(),
            _ => None,
        }
        .map(str::to_owned);
        Ok(Output {
            data,
            text,
            artifact,
        })
    }
}

struct Host<'a> {
    core: &'a Core,
    effect: &'a Effect,
    raw: Option<Value>,
}

impl Host<'_> {
    async fn call(&mut self, method: &str, params: Value) -> R<Value> {
        ensure!(
            self.raw.is_none(),
            "An MCP action can be dispatched only once"
        );
        let target = self.effect;
        let action = target.action.as_str();
        let data = if ["documents.markdown.", "command:", "wiki.", "design."]
            .iter()
            .any(|p| action.starts_with(p))
        {
            let (id, _) = target
                .provider
                .split_once('/')
                .context("Missing publisher")?;
            self.core
                .arc()
                .mcp_provider(
                    target.packages,
                    &target.session,
                    id,
                    action,
                    params,
                    target.check.clone(),
                )
                .await?
        } else if method == "tasks.start" {
            json!(
                self.core
                    .start_delegated_task(p(params)?, Some(target.receipt.clone()))?
            )
        } else if matches!(method, "workers.enqueue" | "workers.start" | "workers.send") {
            self.core
                .workers
                .handle_agent(self.core, method, params, &target.receipt, &target.check)
                .await?
        } else {
            if matches!(method, "tasks.get" | "tasks.send" | "tasks.stop") {
                let sid = params["id"].as_str().context("Expected a child id")?;
                ensure!(
                    self.core.session(sid)?.parent_id.as_deref() == Some(&target.session),
                    "Unknown task in this session"
                );
            }
            self.core
                .arc()
                .handle_client(method, params, &Default::default())
                .await?
        };
        self.raw = Some(data.clone());
        Ok(data)
    }
}

async fn call_as<T: serde::de::DeserializeOwned>(
    c: &mut Host<'_>,
    method: &str,
    params: Value,
) -> anyhow::Result<T> {
    serde_json::from_value(c.call(method, params).await?)
        .map_err(|e| anyhow::anyhow!("unexpected answer to {method}: {e}"))
}

fn status_name(s: TaskStatus) -> &'static str {
    match s {
        TaskStatus::Running => "running",
        TaskStatus::Waiting => "waiting",
        TaskStatus::Done => "done",
        TaskStatus::Failed => "failed",
        TaskStatus::Stopped => "stopped",
    }
}

pub fn task_text(t: &Task) -> String {
    let who = [Some(t.agent.as_str()), t.model.as_deref()]
        .into_iter()
        .flatten()
        .filter(|x| !x.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let head = format!(
        "Task {} ({who}, \"{}\"): {}",
        t.id,
        t.title,
        status_name(t.status)
    );
    match t.status {
        TaskStatus::Waiting => {
            format!(
                "{head}. It waits for the user to approve: {}. The user is shown this in Saturn. Call wait again later.",
                t.waiting_for.join("; ")
            )
        }
        TaskStatus::Running => format!("{head}. Call wait again to keep waiting."),
        _ => match t.result.as_deref().filter(|r| !r.is_empty()) {
            Some(r) => format!("{head}\n\n{r}"),
            None => head,
        },
    }
}

pub fn usage_text(plans: &[PlanUsage]) -> String {
    if plans.is_empty() {
        return "No provider logins were found on this machine.".into();
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let mut lines = Vec::new();
    for p in plans {
        if let Some(billing) = p.billing_notice() {
            lines.push(format!("{}: {billing}", p.label));
        }
        if let Some(e) = &p.error {
            lines.push(format!("{}: could not read ({e})", p.label));
            if p.windows.is_empty() {
                continue;
            }
        }
        let windows = p
            .windows
            .iter()
            .map(|w| {
                use saturn_base::meter::WindowState;
                match w.state_at(now) {
                    WindowState::Expired => return format!("{} window expired", w.label),
                    WindowState::Unavailable => return format!("{} usage unavailable", w.label),
                    WindowState::Current => {}
                }
                let resets = w.resets_at.filter(|t| *t > now).map(|t| {
                    let mins = t.saturating_sub(now).saturating_add(59_999) / 60_000;
                    if mins >= 48 * 60 {
                        format!(
                            ", resets in {}d {}h",
                            mins / (24 * 60),
                            (mins % (24 * 60)) / 60
                        )
                    } else {
                        format!(", resets in {}h {}m", mins / 60, mins % 60)
                    }
                });
                format!("{} {:.0}%{}", w.label, w.used, resets.unwrap_or_default())
            })
            .collect::<Vec<_>>()
            .join("; ");
        if windows.is_empty() {
            lines.push(format!("{}: no usage reported", p.label));
        } else {
            lines.push(format!("{}: {windows}", p.label));
        }
    }
    lines.join("\n")
}

fn s(v: Option<&Value>) -> &str {
    v.and_then(Value::as_str).unwrap_or("")
}

/// Like JS Number(): what a model may send as timeout_seconds.
fn js_number(v: Option<&Value>) -> f64 {
    match v {
        None => f64::NAN,
        Some(Value::Null) => 0.0,
        Some(Value::Bool(b)) => f64::from(u8::from(*b)),
        Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        Some(Value::String(x)) if x.trim().is_empty() => 0.0,
        Some(Value::String(x)) => x.trim().parse().unwrap_or(f64::NAN),
        Some(_) => f64::NAN,
    }
}

fn number(n: f64) -> Value {
    if n.fract() == 0.0 {
        json!(n as i64)
    } else {
        json!(n)
    }
}

async fn orchestrate(
    c: &mut Host<'_>,
    parent: &str,
    name: &str,
    a: &Map<String, Value>,
) -> anyhow::Result<String> {
    let mut p = a.clone();
    p.insert("parent".into(), parent.into());
    let method = match name {
        "orchestrator.overview" => "orchestrator.overview",
        "orchestrator.read" => "orchestrator.read",
        "orchestrator.confirm" => "orchestrator.confirm",
        _ => {
            p.insert(
                "action".into(),
                name.trim_start_matches("orchestrator.").into(),
            );
            "orchestrator.propose"
        }
    };
    Ok(c.call(method, Value::Object(p)).await?.to_string())
}

fn strings(v: Option<&Value>) -> Option<Vec<String>> {
    match v? {
        Value::Array(a) => Some(
            a.iter()
                .filter_map(|x| x.as_str().map(String::from))
                .collect(),
        ),
        Value::String(x) => Some(
            x.split(',')
                .map(|x| x.trim().to_string())
                .filter(|x| !x.is_empty())
                .collect(),
        ),
        _ => None,
    }
}

pub fn board_text(t: &BoardTask, full: bool) -> String {
    let column = match t.column {
        c if c == t.status => c.as_str().to_string(),
        BoardStatus::Blocked => format!("{} (blocked)", t.status.as_str()),
        c => format!(
            "{}, shown in {} by its pull request",
            t.status.as_str(),
            c.as_str()
        ),
    };
    let done = t.subtasks.iter().filter(|s| s.done).count();
    let mut head = format!("{} \"{}\": {column}", t.ref_, t.title);
    if !t.subtasks.is_empty() {
        head.push_str(&format!(", {done}/{} subtasks done", t.subtasks.len()));
    }
    if !t.waiting_on.is_empty() {
        head.push_str(&format!(", waits for {}", t.waiting_on.join(", ")));
    }
    if let Some(pr) = &t.pr {
        head.push_str(&format!(
            ", pull request {}#{} {}",
            pr.repo, pr.number, pr.url
        ));
    }
    if !full {
        return head;
    }
    let subs = t
        .subtasks
        .iter()
        .map(|s| {
            let state = if s.done {
                "done"
            } else if s.review {
                "in review"
            } else if s.session_id.is_some() {
                "sent to an agent"
            } else {
                "open"
            };
            format!("{}. {} ({state})", s.index, s.text)
        })
        .collect::<Vec<_>>()
        .join("\n");
    let mut out = head;
    if !subs.is_empty() {
        out.push_str(&format!("\n\nSubtasks:\n{subs}"));
    }
    out.push_str(&format!("\n\nFile: {}\n\n{}", t.path, t.body));
    out
}

async fn list_tasks(c: &mut Host<'_>, parent: &str) -> anyhow::Result<String> {
    let list: Vec<Task> = call_as(c, "tasks.list", json!({ "parent": parent })).await?;
    Ok(if list.is_empty() {
        "No tasks yet.".into()
    } else {
        list.iter()
            .map(task_text)
            .collect::<Vec<_>>()
            .join("\n\n---\n\n")
    })
}

async fn run_action(
    c: &mut Host<'_>,
    parent: &str,
    name: &str,
    a: &Map<String, Value>,
) -> anyhow::Result<String> {
    let task = s(a.get("task"));
    match name {
        "agents.delegate" => {
            let mut p = Map::new();
            p.insert("parent".into(), parent.into());
            p.insert("agent".into(), s(a.get("agent")).into());
            p.insert("prompt".into(), s(a.get("prompt")).into());
            for k in ["model", "title", "branch"] {
                let v = s(a.get(k));
                if !v.is_empty() {
                    p.insert(k.into(), v.into());
                }
            }
            let t: Task = call_as(c, "tasks.start", Value::Object(p)).await?;
            Ok(task_text(&t))
        }
        "agents.wait" => {
            let n = js_number(a.get("timeout_seconds"));
            let n = if n.is_nan() || n == 0.0 { 600.0 } else { n };
            let wait = MAX_WAIT.min(n.max(1.0));
            Ok(task_text(
                &call_as(c, "tasks.get", json!({ "id": task, "wait": number(wait) })).await?,
            ))
        }
        "agents.status" if !task.is_empty() => Ok(task_text(
            &call_as(c, "tasks.get", json!({ "id": task })).await?,
        )),
        "agents.status" => list_tasks(c, parent).await,
        "sessions.changes" => Ok(format_data(&c.call("sessions.changes",json!({"id":parent,"path":a.get("path")})).await?)),
        "agents.send" => {
            let t: Task = call_as(
                c,
                "tasks.send",
                json!({ "id": task, "text": s(a.get("message")) }),
            )
            .await?;
            Ok(task_text(&t))
        }
        "agents.stop" => Ok(task_text(
            &call_as(c, "tasks.stop", json!({ "id": task })).await?,
        )),
        "usage.plans" => {
            let u: Usage = call_as(c, "usage.get", json!({})).await?;
            Ok(usage_text(&u.plans))
        }
        "agents.switch" => {
            let mut p = Map::new();
            p.insert("id".into(), parent.into());
            p.insert("agent".into(), s(a.get("agent")).into());
            let m = s(a.get("model"));
            if !m.is_empty() {
                p.insert("model".into(), m.into());
            }
            let ses: Session = call_as(c, "chat.switch", Value::Object(p)).await?;
            let who = [Some(ses.agent.as_deref().unwrap_or("the new agent")), ses.model.as_deref()]
                .into_iter()
                .flatten()
                .filter(|x| !x.is_empty())
                .collect::<Vec<_>>()
                .join(" with model ");
            Ok(format!(
                "The conversation now runs on {who}. Your previous thread is kept; the user or the new agent can switch back to it."
            ))
        }
        "workers.list" => Ok(c.call("workers.list",json!({"parent":parent})).await?.to_string()),
        "workers.start" => Ok(c.call("workers.start",json!({"parent":parent,"sameCommit":a.get("sameCommit"),"prompt":a.get("prompt"),"machine":a.get("machine"),"wait":a.get("wait")})).await?.to_string()),
        "workers.enqueue" => Ok(c.call("workers.enqueue", json!({"parent":parent,"sameCommit":a.get("sameCommit"),"prompt":a.get("prompt"),"machine":a.get("machine")})).await?.to_string()),
        "workers.pending" => Ok(c.call("workers.pending", json!({"parent":parent})).await?.to_string()),
        "workers.jobs" => Ok(c.call("workers.jobs",json!({"parent":parent})).await?.to_string()),
        "workers.send" => Ok(c.call("workers.send",json!({"parent":parent,"job":a.get("job"),"prompt":a.get("prompt")})).await?.to_string()),
        "workers.result" => Ok(c.call("workers.result",json!({"parent":parent,"job":a.get("job"),"wait":a.get("wait")})).await?.to_string()),
        "design.history" => Ok(c.call("design.history",json!({"session":parent})).await?.to_string()),
        "design.read" => Ok(c.call("design.read", json!({"session":parent,"revision":a.get("revision")})).await?.to_string()),
        "design.save" | "design.propose" => {
            let mut request=json!({"session":parent});
            for key in ["version","html","css","purposes","components"] {
                if let Some(value)=a.get(key){request[key]=value.clone();}
            }
            if name == "design.propose" {
                let id=c.call("design.propose",request).await?;
                return Ok(format!("Submitted design proposal {id} for review"));
            }
            let doc=c.call("design.save",request).await?;
            Ok(format!("Saved design version {}",doc["version"]))
        }
        "documents.markdown.list" => {
            let p = match s(a.get("project")) {
                "*" => json!({}),
                "" => json!({ "session": parent }),
                x => json!({ "project": x }),
            };
            let list: Vec<BoardTask> = call_as(c, "board.list", p).await?;
            let want = s(a.get("status"));
            let lines: Vec<String> = list
                .iter()
                .filter(|t| want.is_empty() || t.column.as_str() == want)
                .map(|t| board_text(t, false))
                .collect();
            Ok(if lines.is_empty() {
                "No tasks on the board here yet.".into()
            } else {
                lines.join("\n")
            })
        }
        "documents.markdown.get" => {
            let t: BoardTask = call_as(
                c,
                "board.get",
                json!({ "ref": s(a.get("task")), "session": parent }),
            )
            .await?;
            Ok(board_text(&t, true))
        }
        "documents.markdown.create" => {
            let mut p = Map::new();
            p.insert("session".into(), parent.into());
            p.insert("title".into(), s(a.get("title")).into());
            for (from, to) in [
                ("description", "body"),
                ("project", "project"),
                ("status", "status"),
            ] {
                let v = s(a.get(from));
                if !v.is_empty() {
                    p.insert(to.into(), v.into());
                }
            }
            if let Some(v) = strings(a.get("subtasks")) {
                p.insert("subtasks".into(), json!(v));
            }
            if let Some(v) = strings(a.get("blocked_by")) {
                p.insert("blockedBy".into(), json!(v));
            }
            let t: BoardTask = call_as(c, "board.create", Value::Object(p)).await?;
            Ok(format!("Added {}", board_text(&t, false)))
        }
        "documents.markdown.update" => {
            let mut p = Map::new();
            p.insert("session".into(), parent.into());
            p.insert("ref".into(), s(a.get("task")).into());
            for (from, to) in [
                ("title", "title"),
                ("status", "status"),
                ("description", "body"),
            ] {
                if let Some(v) = a.get(from).and_then(Value::as_str) {
                    p.insert(to.into(), v.into());
                }
            }
            if let Some(v) = strings(a.get("blocked_by")) {
                p.insert("blockedBy".into(), json!(v));
            }
            if let Some(v) = strings(a.get("add_subtasks")) {
                p.insert("addSubtasks".into(), json!(v));
            }
            let t: BoardTask = call_as(c, "board.update", Value::Object(p)).await?;
            Ok(format!("Updated {}", board_text(&t, false)))
        }
        "documents.markdown.review" => {
            let t: BoardTask = call_as(
                c,
                "board.review",
                json!({ "session": parent, "note": s(a.get("note")) }),
            )
            .await?;
            Ok(format!(
                "Marked for review. The user ticks it off. {}",
                board_text(&t, false)
            ))
        }
        "wiki.skill" => {
            let f: WikiFile = call_as(c, "wiki.skill", json!({ "name": s(a.get("name")) })).await?;
            Ok(f.text)
        }
        n if n.starts_with("orchestrator.") => orchestrate(c, parent, n, a).await,
        _ => anyhow::bail!("Unknown MCP action {name}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use saturn_base::protocol::UsageWindow;
    fn plan(label: &str, windows: Vec<UsageWindow>, error: Option<String>) -> PlanUsage {
        PlanUsage {
            provider_snapshot: false,
            overage_enabled: None,
            account_key: None,
            provider: label.into(),
            label: label.into(),
            source: "test".into(),
            windows,
            error,
            fetched_at: 0,
        }
    }

    #[test]
    fn usage_text_reports_windows_resets_and_errors() {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;
        let plans = vec![
            plan(
                "Claude",
                vec![
                    UsageWindow {
                        label: "5h".into(),
                        used: 32.0,
                        resets_at: Some(now + 90 * 60_000),
                    },
                    UsageWindow {
                        label: "week".into(),
                        used: 5.0,
                        resets_at: None,
                    },
                ],
                None,
            ),
            plan("Antigravity", vec![], Some("login expired".into())),
        ];
        let text = usage_text(&plans);
        assert!(text.contains("Claude: 5h 32%, resets in 1h 30m; week 5%"));
        assert!(text.contains("Antigravity: could not read (login expired)"));
        assert_eq!(
            usage_text(&[]),
            "No provider logins were found on this machine."
        );
    }

    #[test]
    fn usage_text_distinguishes_expired_windows_and_unverified_billing() {
        let mut provider = plan(
            "Example",
            vec![
                UsageWindow { label: "month".into(), used: 123., resets_at: None },
                UsageWindow { label: "week".into(), used: 94., resets_at: Some(1) },
                UsageWindow { label: "hour".into(), used: -1., resets_at: None },
            ],
            Some("one limit is missing".into()),
        );
        provider.provider_snapshot = true;
        let text = usage_text(std::slice::from_ref(&provider));
        assert!(text.contains("Pay-as-you-go unknown"));
        assert!(text.contains("one limit is missing"));
        assert!(text.contains("month 123%; week window expired; hour usage unavailable"));
        assert!(!text.contains("94%"));
        provider.overage_enabled = Some(false);
        assert!(usage_text(std::slice::from_ref(&provider)).contains("Pay-as-you-go off"));
        provider.overage_enabled = Some(true);
        assert!(usage_text(&[provider]).contains("Extra usage may be billed"));
    }

    #[test]
    fn reads_timeouts_like_number() {
        assert!(js_number(None).is_nan());
        assert_eq!(js_number(Some(&json!("20"))), 20.0);
        assert_eq!(js_number(Some(&json!(null))), 0.0);
        assert_eq!(js_number(Some(&json!(2.5))), 2.5);
        assert_eq!(number(600.0), json!(600));
        assert_eq!(number(2.5), json!(2.5));
    }
}
