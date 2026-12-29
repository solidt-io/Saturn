//! Pi in RPC mode: one long-lived `pi --mode rpc` per chat, with JSON lines on stdin and stdout.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use saturn_base::images::ImageStore;
use saturn_base::protocol::{
    ApprovalDecision, ChatAnswers, ChatApproval, ChatItem, ChatOption, ChatQuestion, Effort,
    TokenUse, Tone, ToolStatus, ToolTime,
};
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};

use crate::driver::{
    Done, Driver, DriverHooks, DriverOpts, Json, JsonExt, JsonProcess, LatchSet, McpServer,
    ProcEvent, Prompt, Ready, asks_secret, exit_message, json_process, latch, model_label, now_ms,
    obj, stringify, truncate, truthy, user_item,
};
use crate::log::{ItemBuffer, Items};

/// The Saturn MCP server, as JSON, for the extension that registers it in Pi.
const MCP_ENV: &str = "SATURN_PI_MCP";

const EXTENSION: &str = include_str!("pi-extension.js");

/// Use the same policy for RPC, fresh terminals and resumed sessions.
pub fn pi_access_args(access: saturn_base::protocol::Access) -> anyhow::Result<Vec<String>> {
    let dir = saturn_base::paths::paths().state;
    // Pi loads .js directly for both --mode rpc and interactive sessions.
    // Keep an older installation's .ts file available to already running clients.
    let file = dir.join("pi-saturn.js");
    if !file
        .symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.len() == EXTENSION.len() as u64)
        || !std::fs::read_to_string(&file).is_ok_and(|c| c == EXTENSION)
    {
        std::fs::create_dir_all(&dir)?;
        let mut tmp = tempfile::NamedTempFile::new_in(&dir)?;
        std::io::Write::write_all(&mut tmp, EXTENSION.as_bytes())?;
        tmp.persist(&file)?;
    }
    Ok(vec![
        "-e".into(),
        file.to_string_lossy().into_owned(),
        "--saturn-access".into(),
        access.as_str().into(),
    ])
}

fn mcp_json(m: &McpServer) -> String {
    json!({ "name": m.name, "command": m.command, "args": m.args, "env": m.env }).to_string()
}

/// Pi's thinking levels; it has no ultra.
pub fn pi_thinking(effort: Option<Effort>) -> Option<&'static str> {
    match effort? {
        Effort::Default | Effort::Ultra | Effort::Persistent => None,
        e => Some(e.as_str()),
    }
}

pub fn pi_resume_argv(bin: &str, ref_: &str, model: Option<&str>) -> Vec<String> {
    let mut v = vec![bin.to_string(), "--session".into(), ref_.to_string()];
    if let Some(m) = model.filter(|m| !m.is_empty()) {
        v.extend(["--model".into(), m.to_string()]);
    }
    v
}

fn rel(p: &str, cwd: &str) -> String {
    p.strip_prefix(&format!("{cwd}/"))
        .map(String::from)
        .unwrap_or_else(|| p.to_string())
}

fn first_line(s: &str, n: usize) -> String {
    truncate(s.trim().split('\n').next().unwrap_or(""), n)
}

fn tool_summary(name: &str, args: &Json, cwd: &str) -> String {
    let path = rel(args.str("path"), cwd);
    match name {
        "bash" => first_line(args.str("command"), 120),
        "read" | "write" | "edit" => path,
        "ls" if path.is_empty() => ".".into(),
        "ls" => path,
        "grep" | "find" if path.is_empty() => args.str("pattern").into(),
        "grep" | "find" => format!("{} in {path}", args.str("pattern")),
        _ => args
            .values()
            .find_map(|v| v.as_str())
            .map(|s| first_line(s, 120))
            .unwrap_or_default(),
    }
}

fn tool_detail(name: &str, args: &Json) -> String {
    match name {
        "bash" => args.str("command").into(),
        "write" => format!("{}\n{}", args.str("path"), args.str("content")),
        "edit" => std::iter::once(args.str("path").to_string())
            .chain(args.arr("edits").iter().map(|e| {
                let e = obj(e);
                format!(
                    "--- old\n{}\n+++ new\n{}",
                    e.str("oldText"),
                    e.str("newText")
                )
            }))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => stringify(&Value::Object(args.clone())),
    }
}

/// The text of a tool result: its text blocks, with other blocks named.
fn result_text(v: &Value) -> String {
    let content = match v {
        Value::String(s) => return s.clone(),
        Value::Object(o) => o.val("content"),
        other => other,
    };
    match content {
        Value::String(s) => s.clone(),
        Value::Array(a) => a
            .iter()
            .map(|c| match obj(c).str("type") {
                "text" => obj(c).str("text").to_string(),
                t => format!("[{t}]"),
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

fn result_images(v: &Value, images: Option<&ImageStore>) -> Vec<String> {
    let Some(store) = images else {
        return Vec::new();
    };
    obj(v)
        .arr("content")
        .iter()
        .map(obj)
        .filter(|c| c.str("type") == "image")
        .filter_map(|c| store.inline(c.str("mimeType"), c.str("data")))
        .collect()
}

fn tool_item(id: &str, name: &str, args: &Json, cwd: &str) -> ChatItem {
    ChatItem::Tool {
        id: id.into(),
        name: name.into(),
        summary: tool_summary(name, args, cwd),
        detail: tool_detail(name, args),
        output: None,
        status: ToolStatus::Running,
        images: vec![],
        time: ToolTime::default(),
    }
}

fn finish_tool(
    items: &mut dyn Items,
    id: &str,
    result: &Value,
    failed: bool,
    store: Option<&ImageStore>,
) {
    let out = result_text(result);
    if let Some(ChatItem::Tool {
        name,
        summary,
        detail,
        ..
    }) = items.get(id).cloned()
    {
        items.upsert(ChatItem::Tool {
            id: id.into(),
            name,
            summary,
            detail,
            output: (!out.is_empty()).then_some(out),
            status: if failed {
                ToolStatus::Error
            } else {
                ToolStatus::Done
            },
            images: result_images(result, store),
            time: ToolTime::default(),
        });
    }
}

fn usage_of(m: &Json) -> Option<TokenUse> {
    let u = m.obj("usage");
    let n = |k: &str| u.val(k).as_f64().map(|f| f.max(0.0) as u64).unwrap_or(0);
    let cost = u.obj("cost").val("total").as_f64().filter(|c| *c > 0.0);
    let t = TokenUse {
        model: Some(m.str("model").to_string()).filter(|s| !s.is_empty()),
        input: n("input"),
        output: n("output"),
        cache_read: n("cacheRead"),
        cache_write: n("cacheWrite"),
        cost,
    };
    (t.input + t.output + t.cache_read + t.cache_write > 0).then_some(t)
}

fn user_text(content: &Value, images: Option<&ImageStore>) -> (String, Vec<String>) {
    let blocks = match content {
        Value::String(s) => return (s.clone(), Vec::new()),
        Value::Array(a) => a,
        _ => return (String::new(), Vec::new()),
    };
    let mut text = Vec::new();
    let mut ids = Vec::new();
    for b in blocks.iter().map(obj) {
        match b.str("type") {
            "text" => text.push(b.str("text").to_string()),
            "image" => match images.and_then(|s| s.inline(b.str("mimeType"), b.str("data"))) {
                Some(id) => ids.push(id),
                None => text.push("[image]".into()),
            },
            _ => {}
        }
    }
    (text.join("\n"), ids)
}

/// Pi's messages as chat items; tool calls are matched with their results by id.
// Live events and replay share an assistant ordinal. Streaming starts can
// omit timestamps and consecutive messages can have the same timestamp.
pub fn pi_items(messages: &[Value], cwd: &str, images: Option<&ImageStore>) -> Vec<ChatItem> {
    let mut out = ItemBuffer::new();
    let mut ordinal = 0;
    for (i, m) in messages.iter().enumerate() {
        let m = obj(m);
        match m.str("role") {
            "user" => {
                let (text, ids) = user_text(m.val("content"), images);
                out.upsert(ChatItem::User {
                    id: format!("m{i}"),
                    text,
                    images: (!ids.is_empty()).then_some(ids),
                });
            }
            "assistant" => {
                ordinal += 1;
                let key = format!("pi-{ordinal}");
                for (j, b) in m.arr("content").iter().map(obj).enumerate() {
                    let id = format!("{key}-{j}");
                    match b.str("type") {
                        "text" if !b.str("text").trim().is_empty() => {
                            out.upsert(ChatItem::Assistant {
                                id,
                                text: b.str("text").into(),
                            })
                        }
                        "thinking" if !b.str("thinking").trim().is_empty() => {
                            out.upsert(ChatItem::Reasoning {
                                id,
                                text: b.str("thinking").into(),
                            })
                        }
                        "toolCall" => out.upsert(tool_item(
                            b.str("id"),
                            b.str("name"),
                            b.obj("arguments"),
                            cwd,
                        )),
                        _ => {}
                    }
                }
                if m.str("stopReason") == "error" && !m.str("errorMessage").is_empty() {
                    out.upsert(ChatItem::Notice {
                        id: format!("m{i}-error"),
                        text: m.str("errorMessage").into(),
                        tone: Tone::Error,
                    });
                }
            }
            "toolResult" => finish_tool(
                &mut out,
                m.str("toolCallId"),
                &Value::Object(m.clone()),
                truthy(m.val("isError")),
                images,
            ),
            "bashExecution" => {
                let code = m.val("exitCode").as_i64();
                out.upsert(ChatItem::Tool {
                    id: format!("m{i}"),
                    name: "bash".into(),
                    summary: first_line(m.str("command"), 120),
                    detail: m.str("command").into(),
                    output: Some(m.str("output").to_string()).filter(|s| !s.is_empty()),
                    status: if code == Some(0) {
                        ToolStatus::Done
                    } else {
                        ToolStatus::Error
                    },
                    images: vec![],
                    time: ToolTime::default(),
                });
            }
            "compactionSummary" => out.upsert(ChatItem::Notice {
                id: format!("m{i}"),
                text: "Context compacted".into(),
                tone: Tone::Info,
            }),
            _ => {}
        }
    }
    out.into_items()
        .into_iter()
        .map(|it| match it {
            ChatItem::Tool {
                id,
                name,
                summary,
                detail,
                output,
                status: ToolStatus::Running,
                images,
                time,
            } => ChatItem::Tool {
                id,
                name,
                summary,
                detail,
                output,
                status: ToolStatus::Error,
                images,
                time,
            },
            other => other,
        })
        .collect()
}

pub fn pi_sessions_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("PI_CODING_AGENT_SESSION_DIR").filter(|d| !d.is_empty()) {
        return PathBuf::from(d);
    }
    let agent = std::env::var_os("PI_CODING_AGENT_DIR")
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| saturn_base::paths::home().join(".pi/agent"));
    agent.join("sessions")
}

/// The session file is `<dir>/--<cwd>--/<timestamp>_<id>.jsonl`.
pub fn pi_session_file(ref_: &str, dir: &Path) -> Option<PathBuf> {
    let suffix = format!("_{ref_}.jsonl");
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter_map(|d| std::fs::read_dir(d.path()).ok())
        .flat_map(|r| r.flatten())
        .map(|f| f.path())
        .find(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().ends_with(&suffix))
        })
}

/// The active branch of a session file: the chain of entries that ends with the last one.
pub fn pi_history(file: &Path, cwd: &str, images: Option<&ImageStore>) -> Vec<ChatItem> {
    let raw = std::fs::read(file).unwrap_or_default();
    let entries: Vec<Json> = String::from_utf8_lossy(&raw)
        .split('\n')
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter_map(|v| match v {
            Value::Object(o) if o.str("type") != "session" => Some(o),
            _ => None,
        })
        .collect();
    let by_id: HashMap<&str, &Json> = entries.iter().map(|e| (e.str("id"), e)).collect();
    let mut chain = Vec::new();
    let mut cur = entries.last();
    while let Some(e) = cur {
        chain.push(e);
        cur = e
            .val("parentId")
            .as_str()
            .and_then(|p| by_id.get(p).copied());
        if chain.len() > entries.len() {
            break;
        }
    }
    let messages: Vec<Value> = chain
        .iter()
        .rev()
        .filter(|e| e.str("type") == "message")
        .map(|e| e.val("message").clone())
        .collect();
    pi_items(&messages, cwd, images)
}

enum Ask {
    Confirm,
    Select(Vec<String>),
    Text,
}

type Reply = oneshot::Sender<Result<Value, String>>;

#[derive(Default)]
struct State {
    pending: HashMap<String, Reply>,
    asks: HashMap<String, Ask>,
    open: bool,
    queue: Vec<Prompt>,
    early: Vec<ChatItem>,
    /// Counts assistant messages, so each content block gets an id of its own.
    msg: u64,
    label: String,
}

struct Shared {
    hooks: DriverHooks,
    name: String,
    cwd: String,
    images: ImageStore,
    proc: JsonProcess,
    state: Mutex<State>,
    next: AtomicU64,
    stopping: AtomicBool,
    running: AtomicBool,
    stderr: Mutex<String>,
}

pub struct PiDriver {
    shared: Arc<Shared>,
    ready: Ready,
    done: Done,
}

impl PiDriver {
    /// Starts Pi at once and loads the conversation in the background; needs a tokio runtime.
    pub fn new(o: DriverOpts, hooks: DriverHooks) -> anyhow::Result<Self> {
        let mut args: Vec<String> = vec!["--mode".into(), "rpc".into()];
        if let Some(m) = o.model.as_deref().filter(|m| !m.is_empty()) {
            args.extend(["--model".into(), m.into()]);
        }
        if let Some(level) = pi_thinking(o.effort) {
            args.extend(["--thinking".into(), level.into()]);
        }
        if let Some(r) = &o.ref_ {
            args.extend(["--session-id".into(), r.clone()]);
        }
        let mut env = o.env.clone();
        args.extend(pi_access_args(o.access)?);
        if let Some(m) = &o.mcp {
            env.insert(MCP_ENV.into(), mcp_json(m));
        }
        args.extend(o.args.iter().cloned());
        let (proc, events) = json_process(&DriverOpts { env, ..o.clone() }, &args);
        let shared = Arc::new(Shared {
            hooks,
            name: o.label.clone().unwrap_or_else(|| "pi".into()),
            cwd: o.cwd.clone(),
            images: o.images.clone(),
            proc,
            state: Mutex::new(State::default()),
            next: AtomicU64::new(1),
            stopping: AtomicBool::new(false),
            running: AtomicBool::new(true),
            stderr: Mutex::new(String::new()),
        });
        let (ready_set, ready) = latch();
        let (done_set, done) = latch();
        tokio::spawn(run(shared.clone(), events, done_set));
        let s = shared.clone();
        tokio::spawn(async move {
            let r = s.clone().open(o.ref_).await;
            ready_set.set(r);
        });
        Ok(Self {
            shared,
            ready,
            done,
        })
    }
}

async fn run(s: Arc<Shared>, mut events: mpsc::UnboundedReceiver<ProcEvent>, done: LatchSet<()>) {
    while let Some(e) = events.recv().await {
        match e {
            ProcEvent::Message(m) => s.on_message(&m),
            ProcEvent::Exit { code, stderr } => {
                s.on_exit(code, &stderr);
                break;
            }
        }
    }
    done.set(());
}

impl Shared {
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn log_do(&self, f: impl FnOnce(&mut crate::log::ChatLog)) {
        if let Ok(mut log) = self.hooks.log.lock() {
            f(&mut log);
        }
    }

    fn request(&self, cmd: Value) -> oneshot::Receiver<Result<Value, String>> {
        let id = format!("s{}", self.next.fetch_add(1, Ordering::SeqCst));
        let (tx, rx) = oneshot::channel();
        if !self.running.load(Ordering::SeqCst) {
            let _ = tx.send(Err(self.gone()));
            return rx;
        }
        self.state().pending.insert(id.clone(), tx);
        let mut cmd = cmd;
        cmd["id"] = json!(id);
        self.proc.write(&cmd);
        rx
    }

    async fn call(&self, cmd: Value) -> Result<Value, String> {
        self.request(cmd).await.unwrap_or_else(|_| Err(self.gone()))
    }

    fn gone(&self) -> String {
        let err = self.stderr.lock().map(|e| e.clone()).unwrap_or_default();
        exit_message(&self.name, false, None, &err)
            .unwrap_or_else(|| format!("{} stopped", self.name))
    }

    fn report_model(&self, model: &str, thinking: &str) {
        let effort = if thinking == "off" { "" } else { thinking };
        let label = model_label(model, effort);
        let mut st = self.state();
        if label.is_empty() || st.label == label {
            return;
        }
        st.label = label.clone();
        drop(st);
        (self.hooks.model)(label);
    }

    async fn open(self: Arc<Self>, ref_: Option<String>) -> Result<(), String> {
        let state = self.call(json!({ "type": "get_state" })).await?;
        let state = obj(&state);
        let sid = state.str("sessionId");
        if !sid.is_empty() && ref_.as_deref() != Some(sid) {
            (self.hooks.ref_)(sid.to_string());
        }
        let model = state.obj("model");
        self.log_do(|log| log.context(None, model.val("contextWindow").as_u64(), false));
        let name = match model.str("name") {
            "" => model.str("id"),
            n => n,
        };
        self.report_model(name, state.str("thinkingLevel"));
        let history = if ref_.is_some() {
            let res = self.call(json!({ "type": "get_messages" })).await?;
            let messages = obj(&res).arr("messages");
            self.state().msg = messages
                .iter()
                .filter(|m| obj(m).str("role") == "assistant")
                .count() as u64;
            Some(pi_items(messages, &self.cwd, Some(&self.images)))
        } else {
            None
        };
        let (queue, early) = {
            let mut st = self.state();
            st.open = true;
            (std::mem::take(&mut st.queue), std::mem::take(&mut st.early))
        };
        self.log_do(|log| {
            let mut items = match history {
                Some(h) => h,
                None if log.ready => log.items().to_vec(),
                None => Vec::new(),
            };
            for it in early {
                if !items.iter().any(|x| x.id() == it.id()) {
                    items.push(it);
                }
            }
            if ref_.is_some() {
                log.reset_history(items);
            } else {
                log.reset(items);
            }
            if !queue.is_empty() {
                log.set_busy(true);
            }
        });
        for p in queue {
            self.prompt(p);
        }
        Ok(())
    }

    /// Steering is ignored while Pi is idle and queues the message while it works, so every prompt can carry it.
    fn prompt(self: &Arc<Self>, p: Prompt) {
        let images: Vec<Value> = p
            .images
            .iter()
            .filter_map(|i| self.images.read(&i.id).ok())
            .map(|u| json!({ "type": "image", "data": u.data, "mimeType": u.media_type }))
            .collect();
        let mut cmd = json!({ "type": "prompt", "message": p.text, "streamingBehavior": "steer" });
        if !images.is_empty() {
            cmd["images"] = Value::Array(images);
        }
        let rx = self.request(cmd);
        let s = self.clone();
        tokio::spawn(async move {
            let r = rx.await.unwrap_or_else(|_| Err(s.gone()));
            let handled = r
                .as_ref()
                .is_ok_and(|d| obj(d).str("disposition") == "handled");
            s.log_do(|log| match r {
                Err(e) => {
                    log.notice(&e, Tone::Error);
                    log.set_busy(false);
                }
                Ok(_) if handled => log.set_busy(false),
                Ok(_) => {}
            });
        });
    }

    fn on_message(self: &Arc<Self>, m: &Json) {
        match m.str("type") {
            "response" => {
                let reply = self.state().pending.remove(m.str("id"));
                if let Some(r) = reply {
                    let _ = r.send(if m.val("success") == &Value::Bool(true) {
                        Ok(m.val("data").clone())
                    } else {
                        Err(match m.str("error") {
                            "" => format!("{} refused {}", self.name, m.str("command")),
                            e => e.to_string(),
                        })
                    });
                }
            }
            "extension_ui_request" => self.on_ui(m),
            _ => self.on_event(m),
        }
    }

    fn on_event(&self, m: &Json) {
        let msg = format!("pi-{}", self.state().msg);
        let Ok(mut log) = self.hooks.log.lock() else {
            return;
        };
        match m.str("type") {
            "agent_start" => log.set_busy(true),
            "agent_settled" => log.set_busy(false),
            "message_start" if m.obj("message").str("role") == "assistant" => {
                let mut state = self.state();
                state.msg += 1;
            }
            "message_update" => {
                let e = m.obj("assistantMessageEvent");
                let id = format!("{msg}-{}", e.val("contentIndex"));
                let (delta, end, thinking) = match e.str("type") {
                    "text_delta" => (true, false, false),
                    "text_end" => (false, true, false),
                    "thinking_delta" => (true, false, true),
                    "thinking_end" => (false, true, true),
                    _ => return,
                };
                let text = if delta {
                    e.str("delta")
                } else {
                    e.str("content")
                };
                let item = |t: String| {
                    if thinking {
                        ChatItem::Reasoning {
                            id: id.clone(),
                            text: t,
                        }
                    } else {
                        ChatItem::Assistant {
                            id: id.clone(),
                            text: t,
                        }
                    }
                };
                if end {
                    if !text.trim().is_empty() {
                        log.upsert(item(text.into()));
                    }
                } else if !text.is_empty() {
                    if log.get(&id).is_none() {
                        log.upsert(item(String::new()));
                    }
                    log.append(&id, text);
                }
            }
            "message_end" => {
                let msg_ = m.obj("message");
                if msg_.str("role") != "assistant" {
                    return;
                }
                for (j, b) in msg_.arr("content").iter().map(obj).enumerate() {
                    let id = format!("{msg}-{j}");
                    match b.str("type") {
                        "text" if !b.str("text").trim().is_empty() => {
                            log.upsert(ChatItem::Assistant {
                                id,
                                text: b.str("text").into(),
                            })
                        }
                        "thinking" if !b.str("thinking").trim().is_empty() => {
                            log.upsert(ChatItem::Reasoning {
                                id,
                                text: b.str("thinking").into(),
                            })
                        }
                        _ => {}
                    }
                }
                if msg_.str("stopReason") == "error" && !msg_.str("errorMessage").is_empty() {
                    log.notice(msg_.str("errorMessage"), Tone::Error);
                }
                drop(log);
                if let Some(u) = usage_of(msg_) {
                    self.log_do(|log| {
                        log.context(
                            Some(u.input + u.output + u.cache_read + u.cache_write),
                            None,
                            false,
                        )
                    });
                    (self.hooks.usage)(vec![u]);
                }
                self.report_model(msg_.str("model"), msg_.str("thinkingLevel"));
            }
            "tool_execution_start" => log.upsert(tool_item(
                m.str("toolCallId"),
                m.str("toolName"),
                m.obj("args"),
                &self.cwd,
            )),
            "tool_execution_update" => {
                let id = m.str("toolCallId");
                if let Some(ChatItem::Tool {
                    name,
                    summary,
                    detail,
                    ..
                }) = log.get(id).cloned()
                {
                    let out = result_text(m.val("partialResult"));
                    log.upsert(ChatItem::Tool {
                        id: id.into(),
                        name,
                        summary,
                        detail,
                        output: (!out.is_empty()).then_some(out),
                        status: ToolStatus::Running,
                        images: vec![],
                        time: ToolTime::default(),
                    });
                }
            }
            "tool_execution_end" => {
                let id = m.str("toolCallId");
                if log.get(id).is_none() {
                    log.upsert(tool_item(id, m.str("toolName"), m.obj("args"), &self.cwd));
                }
                finish_tool(
                    &mut *log,
                    id,
                    m.val("result"),
                    truthy(m.val("isError")),
                    Some(&self.images),
                );
            }
            "auto_retry_end" if m.val("success") == &Value::Bool(false) => {
                log.notice(m.str("finalError"), Tone::Error);
            }
            "compaction_end" => {
                if truthy(m.val("result")) {
                    log.context(None, None, true);
                    log.notice("Context compacted", Tone::Info);
                } else if !m.str("errorMessage").is_empty() {
                    log.notice(m.str("errorMessage"), Tone::Error);
                }
            }
            "extension_error" => {
                log.notice(
                    &format!("{}: {}", m.str("extensionPath"), m.str("error")),
                    Tone::Error,
                );
            }
            _ => {}
        }
    }

    /// Extensions such as permission gates ask through dialogs; they become approvals in the chat.
    fn on_ui(self: &Arc<Self>, m: &Json) {
        let id = m.str("id").to_string();
        let full = m.str("title");
        let (title, rest) = full.split_once('\n').unwrap_or((full, ""));
        let detail = [rest, m.str("message")]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n");
        let question = |options: Vec<ChatOption>| ChatQuestion {
            id: "value".into(),
            header: String::new(),
            question: title.into(),
            other: options.is_empty(),
            secret: options.is_empty() && asks_secret(full),
            options,
            multi: false,
        };
        let (ask, questions) = match m.str("method") {
            "confirm" => (Ask::Confirm, Vec::new()),
            "select" => {
                let opts: Vec<String> = m
                    .arr("options")
                    .iter()
                    .filter_map(|o| o.as_str().map(String::from))
                    .collect();
                let q = question(
                    opts.iter()
                        .map(|o| ChatOption {
                            label: o.clone(),
                            description: String::new(),
                        })
                        .collect(),
                );
                (Ask::Select(opts), vec![q])
            }
            "input" | "editor" => (Ask::Text, vec![question(Vec::new())]),
            "notify" => {
                let tone = if m.str("notifyType") == "error" {
                    Tone::Error
                } else {
                    Tone::Info
                };
                self.log_do(|log| log.notice(m.str("message"), tone));
                return;
            }
            _ => return,
        };
        self.state().asks.insert(id.clone(), ask);
        self.log_do(|log| {
            log.ask(ChatApproval {
                id: id.clone(),
                title: title.into(),
                detail,
                questions,
            })
        });
        // Pi answers a dialog with a timeout itself when it runs out.
        if let Some(ms) = m.val("timeout").as_f64().filter(|t| *t > 0.0) {
            let weak = Arc::downgrade(self);
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(ms as u64)).await;
                if let Some(s) = weak.upgrade()
                    && s.state().asks.remove(&id).is_some()
                {
                    s.log_do(|log| log.answered(&id));
                }
            });
        }
    }

    fn reply(&self, id: &str, body: Value) {
        if self.state().asks.remove(id).is_none() {
            return;
        }
        let mut m = body;
        m["type"] = json!("extension_ui_response");
        m["id"] = json!(id);
        self.proc.write(&m);
        self.log_do(|log| log.answered(id));
    }

    fn on_exit(&self, code: Option<i32>, stderr: &str) {
        if !self.running.swap(false, Ordering::SeqCst) {
            return;
        }
        if let Ok(mut e) = self.stderr.lock() {
            *e = stderr.to_string();
        }
        let stopping = self.stopping.load(Ordering::SeqCst);
        let why = exit_message(&self.name, stopping, code, stderr)
            .unwrap_or_else(|| format!("{} stopped", self.name));
        let (pending, asks): (Vec<Reply>, Vec<String>) = {
            let mut st = self.state();
            (
                st.pending.drain().map(|(_, r)| r).collect(),
                st.asks.drain().map(|(k, _)| k).collect(),
            )
        };
        for p in pending {
            let _ = p.send(Err(why.clone()));
        }
        // A stopped driver may already have a successor writing to the same log.
        if !stopping {
            self.log_do(|log| {
                for a in &asks {
                    log.answered(a);
                }
                log.set_busy(false);
            });
        }
        (self.hooks.exit)(exit_message(&self.name, stopping, code, stderr));
    }
}

impl Driver for PiDriver {
    fn ready(&self) -> Ready {
        self.ready.clone()
    }

    fn done(&self) -> Done {
        self.done.clone()
    }

    fn send(&self, p: Prompt) -> anyhow::Result<()> {
        let s = &self.shared;
        let seq = s.next.fetch_add(1, Ordering::SeqCst);
        let item = user_item(&format!("local-{}-{seq}", now_ms()), &p);
        let open = {
            let mut st = s.state();
            if !st.open {
                st.early.push(item.clone());
                st.queue.push(p.clone());
            }
            st.open
        };
        s.log_do(|log| {
            log.upsert(item);
            log.set_busy(true);
        });
        if open {
            s.prompt(p);
        }
        Ok(())
    }

    fn compact(&self) -> anyhow::Result<()> {
        let s = self.shared.clone();
        s.log_do(|log| log.set_busy(true));
        tokio::spawn(async move {
            let result = s.call(json!({"type":"compact"})).await;
            s.log_do(|log| {
                if let Err(e) = result {
                    log.notice(&e, Tone::Error);
                }
                log.set_busy(false);
            });
        });
        Ok(())
    }

    /// Queued steering would run after an abort, so it goes first.
    fn interrupt(&self) {
        let s = &self.shared;
        let asks: Vec<String> = {
            let mut st = s.state();
            st.queue.clear();
            st.asks.keys().cloned().collect()
        };
        for a in asks {
            s.reply(&a, json!({ "cancelled": true }));
        }
        drop(s.request(json!({ "type": "clear_queue" })));
        drop(s.request(json!({ "type": "abort" })));
    }

    fn approve(&self, id: &str, decision: ApprovalDecision) {
        let s = &self.shared;
        let allow = decision != ApprovalDecision::Deny;
        let body = match s.state().asks.get(id) {
            None => return,
            Some(Ask::Confirm) => json!({ "confirmed": allow }),
            Some(Ask::Select(o)) if allow && !o.is_empty() => json!({ "value": o[0] }),
            Some(_) => json!({ "cancelled": true }),
        };
        s.reply(id, body);
    }

    fn answer(&self, id: &str, answers: ChatAnswers) {
        let s = &self.shared;
        let value = answers.get("value").and_then(|v| v.first()).cloned();
        let body = match (s.state().asks.get(id), value) {
            (None, _) => return,
            (Some(Ask::Confirm), _) => return self.approve(id, ApprovalDecision::Allow),
            (_, Some(v)) => json!({ "value": v }),
            (_, None) => json!({ "cancelled": true }),
        };
        s.reply(id, body);
    }

    fn stop(&self) {
        let s = &self.shared;
        s.stopping.store(true, Ordering::SeqCst);
        s.proc.end();
        s.proc.kill();
    }

    fn pid(&self) -> Option<u32> {
        self.shared.proc.pid()
    }

    fn alive(&self) -> bool {
        self.shared.running.load(Ordering::SeqCst)
    }
}

/// `pi --list-models` prints a table of provider and model; Pi takes them as `provider/model`.
pub fn parse_pi_models(text: &str) -> Vec<String> {
    text.lines()
        .skip_while(|l| !l.trim_start().starts_with("provider"))
        .skip(1)
        .filter_map(|l| {
            let mut w = l.split_whitespace();
            Some(format!("{}/{}", w.next()?, w.next()?))
        })
        .collect()
}

/// Every model Pi knows, local ones included. Listing takes a second, so it is kept for a few minutes.
pub async fn pi_models(bin: &str) -> Vec<String> {
    type Cache = Mutex<HashMap<String, (std::time::Instant, Vec<String>)>>;
    static CACHE: std::sync::LazyLock<Cache> = std::sync::LazyLock::new(Default::default);
    const KEEP: Duration = Duration::from_secs(300);
    if let Some((at, list)) = CACHE.lock().ok().and_then(|c| c.get(bin).cloned())
        && at.elapsed() < KEEP
    {
        return list;
    }
    let mut cmd = tokio::process::Command::new(bin);
    cmd.arg("--list-models")
        .env_clear()
        .envs(saturn_base::env::inherited_env())
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    let list = match tokio::time::timeout(Duration::from_secs(20), cmd.output()).await {
        Ok(Ok(out)) if out.status.success() => {
            parse_pi_models(&String::from_utf8_lossy(&out.stdout))
        }
        _ => return Vec::new(),
    };
    if let Ok(mut c) = CACHE.lock() {
        c.insert(bin.to_string(), (std::time::Instant::now(), list.clone()));
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_models_as_provider_and_id() {
        let out = "provider        model                context\nmimir-halogen   halogen-qwen3.8   262.1K\nopenai-codex    gpt-6.1-sol       500K\n";
        assert_eq!(
            parse_pi_models(out),
            ["mimir-halogen/halogen-qwen3.8", "openai-codex/gpt-6.1-sol"]
        );
        assert!(parse_pi_models("No models available\n").is_empty());
    }

    #[test]
    fn reads_the_active_branch_of_a_session_file() {
        let dir = tempfile::tempdir().unwrap();
        let sessions = dir.path().join("--home-x--");
        std::fs::create_dir_all(&sessions).unwrap();
        let file = sessions.join("2026-11-30T10-00-00-000Z_abc.jsonl");
        let lines = [
            json!({ "type": "session", "version": 3, "id": "abc", "cwd": "/w" }),
            json!({ "type": "message", "id": "1", "parentId": null, "message": { "role": "user", "content": "first" } }),
            json!({ "type": "message", "id": "2", "parentId": "1", "message": { "role": "assistant", "content": [{ "type": "text", "text": "abandoned" }] } }),
            json!({ "type": "message", "id": "3", "parentId": "1", "message": { "role": "assistant", "content": [
                { "type": "text", "text": "kept" },
                { "type": "toolCall", "id": "t1", "name": "edit", "arguments": { "path": "/w/src/a.rs", "edits": [{ "oldText": "a", "newText": "b" }] } },
                { "type": "toolCall", "id": "t2", "name": "read", "arguments": { "path": "/w/b.rs" } }
            ] } }),
            json!({ "type": "message", "id": "4", "parentId": "3", "message": { "role": "toolResult", "toolCallId": "t1", "toolName": "edit", "content": [{ "type": "text", "text": "ok" }], "isError": false } }),
        ];
        let text: Vec<String> = lines.iter().map(Value::to_string).collect();
        std::fs::write(&file, text.join("\n")).unwrap();

        assert_eq!(pi_session_file("abc", dir.path()), Some(file.clone()));
        assert_eq!(pi_session_file("nope", dir.path()), None);
        let items = pi_history(&file, "/w", None);
        assert_eq!(items.len(), 4);
        assert!(matches!(&items[0], ChatItem::User { text, .. } if text == "first"));
        assert!(matches!(&items[1], ChatItem::Assistant { text, .. } if text == "kept"));
        assert!(
            matches!(&items[2], ChatItem::Tool { summary, detail, output: Some(o), status: ToolStatus::Done, .. }
            if summary == "src/a.rs" && detail == "/w/src/a.rs\n--- old\na\n+++ new\nb" && o == "ok")
        );
        // A call without a result did not finish.
        assert!(matches!(
            &items[3],
            ChatItem::Tool {
                status: ToolStatus::Error,
                ..
            }
        ));
    }
}
