use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use regex::Regex;
use saturn_base::agents::shared_codex_home;
use saturn_base::images::ImageStore;
use saturn_base::protocol::{
    Access, ApprovalDecision, ChatAnswers, ChatApproval, ChatItem, ChatQuestion, Effort, Tone,
    ToolStatus, ToolTime,
};
use serde_json::{Map, Value, json};
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message;

use crate::driver::{
    Done, Driver, DriverHooks, DriverOpts, Json, JsonExt, JsonProcess, LatchSet, McpServer,
    ProcEvent, Prompt, Ready, asks_secret, chat_options, codex_usage, exit_message, id_text,
    js_string, json_process, latch, model_label, obj, stringify, truncate, truthy, write,
};
use crate::log::Items;

const VERSION: &str = "0.1.0";

/// Codex wraps commands as `zsh -lc '…'`; the inner command is what the agent wrote.
pub fn inner_command(cmd: &str) -> String {
    static WRAP: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?s)^\S*(?:sh|zsh|bash) -l?c '(.*)'$").unwrap());
    match WRAP.captures(cmd.trim()) {
        Some(m) => m[1].replace("'\\''", "'"),
        None => cmd.to_string(),
    }
}

fn mcp_output(it: &Json) -> Option<String> {
    if truthy(it.val("error")) {
        return Some(match it.obj("error").str("message") {
            "" => stringify(it.val("error")),
            m => m.into(),
        });
    }
    let r = it.obj("result");
    if let Value::Array(content) = r.val("content") {
        return Some(
            content
                .iter()
                .map(|c| {
                    if obj(c).str("type") == "text" {
                        obj(c).str("text").to_string()
                    } else {
                        format!("[{}]", obj(c).str("type"))
                    }
                })
                .collect::<Vec<_>>()
                .join("\n"),
        );
    }
    truthy(it.val("result")).then(|| stringify(it.val("result")))
}

fn tool_status(status: &Value, ok: bool) -> ToolStatus {
    match status.as_str() {
        Some("inProgress") => ToolStatus::Running,
        Some("completed") if ok => ToolStatus::Done,
        _ => ToolStatus::Error,
    }
}

fn rel(p: &str, cwd: &str) -> String {
    p.strip_prefix(&format!("{cwd}/"))
        .map(String::from)
        .unwrap_or_else(|| p.to_string())
}

fn mcp_images(it: &Json, store: &ImageStore) -> Vec<String> {
    it.obj("result")
        .arr("content")
        .iter()
        .map(obj)
        .filter(|c| c.str("type") == "image")
        .filter_map(|c| store.inline(c.str("mimeType"), c.str("data")))
        .collect()
}

fn picture(images: Option<&ImageStore>, path: &str) -> Vec<String> {
    images.and_then(|s| s.file(path)).into_iter().collect()
}

/// Maps a codex thread item to a chat item, or None for items the chat does not show.
pub fn codex_item(raw: &Value, cwd: &str, images: Option<&ImageStore>) -> Option<ChatItem> {
    let it = obj(raw);
    let id = it.str("id").to_string();
    Some(match it.str("type") {
        "userMessage" => {
            let content: Vec<&Json> = it.arr("content").iter().map(obj).collect();
            let text = content
                .iter()
                .map(|c| match c.str("type") {
                    "text" => c.str("text").to_string(),
                    "localImage" if images.is_none() => format!("[image {}]", c.str("path")),
                    _ => String::new(),
                })
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("\n");
            let ids: Vec<String> = match images {
                Some(store) => content
                    .iter()
                    .filter_map(|c| match c.str("type") {
                        "localImage" => store.file(c.str("path")),
                        "image" if c.str("url").starts_with("data:") => {
                            store.inline("", c.str("url"))
                        }
                        _ => None,
                    })
                    .collect(),
                None => Vec::new(),
            };
            ChatItem::User {
                id,
                text,
                images: (!ids.is_empty()).then_some(ids),
            }
        }
        "agentMessage" | "plan" => ChatItem::Assistant {
            id,
            text: it.str("text").into(),
        },
        "reasoning" => {
            let parts = if !it.arr("summary").is_empty() {
                it.arr("summary")
            } else {
                it.arr("content")
            };
            ChatItem::Reasoning {
                id,
                text: parts.iter().map(js_string).collect::<Vec<_>>().join("\n\n"),
            }
        }
        "commandExecution" => {
            let actions: Vec<&str> = it
                .arr("commandActions")
                .iter()
                .map(|a| obj(a).str("command"))
                .filter(|s| !s.is_empty())
                .collect();
            let cmd = inner_command(it.str("command"));
            let joined = if actions.is_empty() {
                cmd.clone()
            } else {
                actions.join(" && ")
            };
            let exit = it.val("exitCode");
            ChatItem::Tool {
                id,
                name: "Shell".into(),
                summary: joined.split('\n').next().unwrap_or("").into(),
                detail: cmd,
                output: it.val("aggregatedOutput").as_str().map(String::from),
                status: tool_status(
                    it.val("status"),
                    exit.is_null() || exit.as_f64() == Some(0.0),
                ),
                images: vec![],
                time: ToolTime::default(),
            }
        }
        "fileChange" => {
            let changes: Vec<&Json> = it.arr("changes").iter().map(obj).collect();
            ChatItem::Tool {
                id,
                name: "Edit".into(),
                summary: changes
                    .iter()
                    .map(|c| rel(c.str("path"), cwd))
                    .collect::<Vec<_>>()
                    .join(", "),
                detail: changes
                    .iter()
                    .map(|c| format!("{}\n{}", rel(c.str("path"), cwd), c.str("diff")))
                    .collect::<Vec<_>>()
                    .join("\n\n"),
                output: None,
                status: tool_status(it.val("status"), true),
                images: vec![],
                time: ToolTime::default(),
            }
        }
        "mcpToolCall" => {
            static WS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());
            let args = stringify(it.val("arguments"));
            ChatItem::Tool {
                id,
                name: format!("{}.{}", it.str("server"), it.str("tool")),
                summary: truncate(&WS.replace_all(&args, " "), 120),
                detail: args,
                output: mcp_output(it),
                status: tool_status(it.val("status"), !truthy(it.val("error"))),
                images: images.map_or_else(Vec::new, |s| mcp_images(it, s)),
                time: ToolTime::default(),
            }
        }
        "dynamicToolCall" => ChatItem::Tool {
            id,
            name: it.str("tool").into(),
            summary: String::new(),
            detail: stringify(it.val("arguments")),
            output: None,
            status: tool_status(it.val("status"), it.val("success") != &Value::Bool(false)),
            images: vec![],
            time: ToolTime::default(),
        },
        "webSearch" => ChatItem::Tool {
            id,
            name: "Web search".into(),
            summary: it.str("query").into(),
            detail: it.str("query").into(),
            output: None,
            status: ToolStatus::Done,
            images: vec![],
            time: ToolTime::default(),
        },
        "imageView" => ChatItem::Tool {
            id,
            name: "View image".into(),
            summary: rel(it.str("path"), cwd),
            detail: it.str("path").into(),
            output: None,
            status: ToolStatus::Done,
            images: picture(images, it.str("path")),
            time: ToolTime::default(),
        },
        "imageGeneration" => ChatItem::Tool {
            id,
            name: "Generate image".into(),
            summary: truncate(it.str("revisedPrompt"), 120),
            detail: it.str("revisedPrompt").into(),
            output: None,
            status: if truthy(it.val("failure")) {
                ToolStatus::Error
            } else if it.str("savedPath").is_empty() {
                ToolStatus::Running
            } else {
                ToolStatus::Done
            },
            images: picture(images, it.str("savedPath")),
            time: ToolTime::default(),
        },
        "contextCompaction" => ChatItem::Notice {
            id,
            text: "Context compacted".into(),
            tone: Tone::Info,
        },
        _ => return None,
    })
}

/// The messages of a thread from its rollout file, without asking Codex. The rollout's tool items differ from the app-server's, so only messages are read.
pub fn codex_history(file: &Path) -> Vec<ChatItem> {
    let mut out = Vec::new();
    let raw = std::fs::read(file).unwrap_or_default();
    for line in String::from_utf8_lossy(&raw).split('\n') {
        if !line.contains("\"item_completed\"") {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let it = obj(&v).obj("payload").obj("item");
        let text = it
            .arr("content")
            .iter()
            .map(|c| obj(c).str("text"))
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        let id = it.str("id").to_string();
        match it.str("type") {
            "UserMessage" => out.push(ChatItem::User {
                id,
                text,
                images: None,
            }),
            "AgentMessage" => out.push(ChatItem::Assistant { id, text }),
            _ => {}
        }
    }
    out
}

/// Codex takes config overrides per thread, which is how a thread gets an MCP server the shared daemon does not have.
pub fn codex_mcp_config(mcp: Option<&McpServer>) -> Json {
    let mut m = Map::new();
    let Some(mcp) = mcp else { return m };
    let k = format!("mcp_servers.{}", mcp.name);
    m.insert(format!("{k}.command"), json!(mcp.command));
    m.insert(format!("{k}.args"), json!(mcp.args));
    m.insert(format!("{k}.env"), json!(mcp.env));
    m.insert(format!("{k}.tool_timeout_sec"), json!(3600));
    m.insert(format!("{k}.default_tools_approval_mode"), json!("approve"));
    m
}

pub fn codex_access_args(access: Access) -> Vec<String> {
    match access {
        Access::Full => vec!["--dangerously-bypass-approvals-and-sandbox".into()],
        Access::Auto => vec!["--approve-for-me".into()],
        Access::Readonly => vec![
            "--sandbox".into(),
            "read-only".into(),
            "--ask-for-approval".into(),
            "never".into(),
        ],
        Access::Ask => Vec::new(),
    }
}

pub fn codex_resume_argv(
    bin: &str,
    ref_: &str,
    model: Option<&str>,
    access: Access,
) -> Vec<String> {
    let mut v = vec![bin.to_string(), "resume".into(), ref_.to_string()];
    if let Some(m) = model.filter(|m| !m.is_empty()) {
        v.extend(["-m".into(), m.to_string()]);
    }
    v.extend(codex_access_args(access));
    v
}

/// Auto keeps the workspace sandbox but routes what would be asked to Codex's own reviewer instead of the user.
fn codex_policy(access: Access) -> Json {
    let v = match access {
        Access::Full => json!({ "approvalPolicy": "never", "sandbox": "danger-full-access" }),
        Access::Auto => {
            json!({ "approvalPolicy": "on-request", "sandbox": "workspace-write", "approvalsReviewer": "auto_review" })
        }
        Access::Readonly => json!({ "approvalPolicy": "never", "sandbox": "read-only" }),
        Access::Ask => json!({ "approvalPolicy": "on-request", "sandbox": "workspace-write" }),
    };
    obj(&v).clone()
}

enum Wire {
    Ws(mpsc::UnboundedSender<Option<String>>),
    Proc(JsonProcess),
}

impl Wire {
    fn send(&self, m: &Value) {
        match self {
            Wire::Ws(tx) => {
                let _ = tx.send(Some(m.to_string()));
            }
            Wire::Proc(p) => write(p, m),
        }
    }

    fn close(&self) {
        match self {
            Wire::Ws(tx) => {
                let _ = tx.send(None);
            }
            Wire::Proc(p) => {
                p.end();
                p.kill();
            }
        }
    }
}

/// The socket of Codex's shared app-server, which its CLI also uses. None when this Codex has none.
async fn daemon_socket(o: &DriverOpts) -> Option<String> {
    let home = o.env.get("CODEX_HOME");
    // The daemon found through a home that shares state answers with the other home's login.
    if home.is_some_and(|h| shared_codex_home(h).is_some()) {
        return None;
    }
    let mut cmd = tokio::process::Command::new(&o.bin);
    cmd.args(["app-server", "daemon", "start"])
        .current_dir(&o.cwd)
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    if let Some(home) = home {
        cmd.env("CODEX_HOME", home);
    }
    let out = tokio::time::timeout(Duration::from_secs(30), cmd.output())
        .await
        .ok()?
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let line = stdout.trim().split('\n').next_back().unwrap_or("");
    let v: Value = serde_json::from_str(line).ok()?;
    Some(obj(&v).str("socketPath").to_string()).filter(|s| !s.is_empty())
}

async fn connect_ws(sock: &str, events: mpsc::UnboundedSender<ProcEvent>) -> Option<Wire> {
    // A daemon can report its socket before listen() completes. Retry only
    // transient local connection errors, before any RPC has been sent.
    let mut delay = 25;
    let stream = loop {
        match tokio::net::UnixStream::connect(sock).await {
            Ok(stream) => break stream,
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
                ) && delay <= 800 =>
            {
                tokio::time::sleep(Duration::from_millis(delay)).await;
                delay *= 2;
            }
            Err(_) => return None,
        }
    };
    let (ws, _) = tokio_tungstenite::client_async("ws://localhost/", stream)
        .await
        .ok()?;
    let (mut tx, mut rx) = ws.split();
    let (out, mut outq) = mpsc::unbounded_channel::<Option<String>>();
    tokio::spawn(async move {
        while let Some(m) = outq.recv().await {
            match m {
                Some(text) => {
                    if tx.send(Message::text(text)).await.is_err() {
                        break;
                    }
                }
                None => {
                    let _ = tx.close().await;
                    break;
                }
            }
        }
    });
    tokio::spawn(async move {
        while let Some(m) = rx.next().await {
            let text = match m {
                Ok(Message::Text(t)) => t.as_str().to_string(),
                Ok(Message::Binary(b)) => String::from_utf8_lossy(&b).into_owned(),
                Ok(Message::Close(_)) | Err(_) => break,
                Ok(_) => continue,
            };
            if let Ok(v) = serde_json::from_str::<Value>(&text) {
                let _ = events.send(ProcEvent::Message(obj(&v).clone()));
            }
        }
        let _ = events.send(ProcEvent::Exit {
            code: None,
            stderr: "lost the connection to the Codex app-server".into(),
        });
    });
    Some(Wire::Ws(out))
}

/// Codex lets one process write a thread at a time, and its CLI runs threads in a shared app-server that keeps them after the CLI exits.
/// Talking to that same server lets the chat and the terminal take turns on a thread; older Codex without it gets a private app-server.
async fn connect(o: &DriverOpts) -> (Wire, mpsc::UnboundedReceiver<ProcEvent>) {
    if let Some(sock) = daemon_socket(o).await {
        let (events, rx) = mpsc::unbounded_channel();
        if let Ok(Some(w)) =
            tokio::time::timeout(Duration::from_secs(4), connect_ws(&sock, events)).await
        {
            return (w, rx);
        }
    }
    let (p, rx) = json_process(o, &["app-server".to_string()]);
    (Wire::Proc(p), rx)
}

type Reply = oneshot::Sender<Result<Json, String>>;

struct Request {
    rpc: Value,
    /// request_user_input, which is answered with answers rather than a decision.
    ask: bool,
}

/// request_user_input's questions; Codex marks secrets itself only for some of its own prompts.
fn codex_questions(id: String, params: &Json) -> ChatApproval {
    let questions: Vec<ChatQuestion> = params
        .arr("questions")
        .iter()
        .map(|q| {
            let q = obj(q);
            let options = chat_options(q.arr("options"));
            ChatQuestion {
                id: q.str("id").into(),
                header: q.str("header").into(),
                question: q.str("question").into(),
                other: truthy(q.val("isOther")) || options.is_empty(),
                options,
                multi: false,
                secret: truthy(q.val("isSecret"))
                    || asks_secret(&format!("{} {}", q.str("header"), q.str("question"))),
            }
        })
        .collect();
    let title = questions
        .first()
        .map(|q| q.question.clone())
        .unwrap_or_default();
    ChatApproval {
        id,
        title,
        detail: String::new(),
        questions,
    }
}

fn codex_answers(answers: &ChatAnswers) -> Value {
    let by_id: Json = answers
        .iter()
        .filter(|(_, a)| !a.is_empty())
        .map(|(k, a)| (k.clone(), json!({ "answers": a })))
        .collect();
    json!({ "answers": by_id })
}

struct State {
    pending: HashMap<u64, Reply>,
    requests: HashMap<String, Request>,
    thread: String,
    plan_model: Option<String>,
    effort: Option<Effort>,
    turn: Option<String>,
    prediction: Option<String>,
    queue: Vec<Prompt>,
}

struct Shared {
    hooks: DriverHooks,
    cwd: String,
    images: ImageStore,
    wire: Mutex<Option<Wire>>,
    state: Mutex<State>,
    next: AtomicU64,
    stopping: AtomicBool,
    running: AtomicBool,
}

pub struct CodexDriver {
    shared: Arc<Shared>,
    ready: Ready,
    done: Done,
}

impl CodexDriver {
    /// Connects in the background; needs a tokio runtime.
    pub fn new(o: DriverOpts, hooks: DriverHooks) -> Self {
        let shared = Arc::new(Shared {
            hooks,
            cwd: o.cwd.clone(),
            images: o.images.clone(),
            wire: Mutex::new(None),
            state: Mutex::new(State {
                pending: HashMap::new(),
                requests: HashMap::new(),
                thread: String::new(),
                plan_model: None,
                effort: None,
                turn: None,
                prediction: None,
                queue: Vec::new(),
            }),
            next: AtomicU64::new(1),
            stopping: AtomicBool::new(false),
            running: AtomicBool::new(true),
        });
        let (ready_set, ready) = latch();
        let (done_set, done) = latch();
        let s = shared.clone();
        tokio::spawn(async move {
            let r = s.clone().open(o, done_set).await;
            ready_set.set(r);
        });
        Self {
            shared,
            ready,
            done,
        }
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
    fn post(&self, m: &Value) {
        if let Ok(w) = self.wire.lock()
            && let Some(w) = w.as_ref()
        {
            w.send(m);
        }
    }

    /// Posts at once, so calls go out in the order they are made; the answer comes later.
    fn request(&self, method: &str, params: Value) -> oneshot::Receiver<Result<Json, String>> {
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = oneshot::channel();
        if !self.running.load(Ordering::SeqCst) {
            let _ = tx.send(Err("codex is not running".into()));
            return rx;
        }
        if let Ok(mut st) = self.state.lock() {
            st.pending.insert(id, tx);
        }
        self.post(&json!({ "id": id, "method": method, "params": params }));
        rx
    }

    fn report_model(&self, r: &Json, effort: Option<Effort>) {
        let level = effort
            .map(Effort::as_str)
            .unwrap_or_else(|| r.str("reasoningEffort"));
        let label = model_label(r.str("model"), level);
        if !label.is_empty() {
            (self.hooks.model)(label);
        }
    }

    async fn call(&self, method: &str, params: Value) -> Result<Json, String> {
        self.request(method, params)
            .await
            .unwrap_or_else(|_| Err("codex stopped".into()))
    }

    async fn default_effort(&self, model: &str) -> Result<Effort, String> {
        if let Ok(res) = self.call("config/read", json!({ "cwd": self.cwd })).await
            && let Some(effort) = Effort::parse(res.obj("config").str("model_reasoning_effort"))
            && effort != Effort::Default
        {
            return Ok(effort);
        }
        let mut cursor = Value::Null;
        loop {
            let res = self
                .call(
                    "model/list",
                    json!({ "includeHidden": true, "cursor": cursor }),
                )
                .await?;
            if let Some(effort) = res.arr("data").iter().map(obj).find_map(|m| {
                if m.str("model") == model {
                    Effort::parse(m.str("defaultReasoningEffort"))
                } else {
                    None
                }
            }) {
                return Ok(effort);
            }
            if res.str("nextCursor").is_empty() {
                return Err(format!("Codex did not report a default effort for {model}"));
            }
            cursor = res.val("nextCursor").clone();
        }
    }

    async fn open(self: Arc<Self>, o: DriverOpts, done: LatchSet<()>) -> Result<(), String> {
        let (wire, events) = connect(&o).await;
        if let Ok(mut w) = self.wire.lock() {
            *w = Some(wire);
        }
        tokio::spawn(run(self.clone(), events, done));
        if self.stopping.load(Ordering::SeqCst) {
            if let Ok(w) = self.wire.lock()
                && let Some(w) = w.as_ref()
            {
                w.close();
            }
            return Ok(());
        }
        self.call(
            "initialize",
            // request_user_input is still experimental in the app server.
            json!({ "clientInfo": { "name": "saturn", "title": "Saturn", "version": VERSION }, "capabilities": { "experimentalApi": true } }),
        )
        .await?;
        self.post(&json!({ "method": "initialized" }));
        let mut config: Json = o
            .env
            .iter()
            .map(|(k, v)| (format!("shell_environment_policy.set.{k}"), json!(v)))
            .collect();
        config.extend(codex_mcp_config(o.mcp.as_ref()));
        // Without it Codex can only ask the user questions in plan mode.
        config.insert(
            "features.default_mode_request_user_input".into(),
            json!(true),
        );
        if let Some(effort) = o.effort.filter(|e| *e != Effort::Default) {
            config.insert("model_reasoning_effort".into(), json!(effort));
        }
        let mut base = Map::new();
        base.insert("cwd".into(), json!(o.cwd));
        base.extend(codex_policy(o.access));
        if let Some(m) = o.model.as_deref().filter(|m| !m.is_empty()) {
            base.insert("model".into(), json!(m));
        }
        base.insert("config".into(), Value::Object(config));
        let method = if let Some(r) = &o.ref_ {
            base.insert("threadId".into(), json!(r));
            "thread/resume"
        } else {
            "thread/start"
        };
        let res = self.call(method, Value::Object(base)).await?;
        let effort = match o.effort {
            Some(Effort::Default) => Some(self.default_effort(res.str("model")).await?),
            effort => effort,
        };
        let thread = res.obj("thread");
        let id = match thread.str("id") {
            "" => o.ref_.clone().unwrap_or_default(),
            id => id.to_string(),
        };
        self.report_model(&res, effort);
        if o.ref_.is_none() {
            (self.hooks.ref_)(id.clone());
        }
        if let Ok(mut log) = self.hooks.log.lock() {
            let items = if o.ref_.is_some() {
                thread
                    .arr("turns")
                    .iter()
                    .flat_map(|t| obj(t).arr("items").iter())
                    .filter_map(|it| codex_item(it, &self.cwd, Some(&self.images)))
                    .filter(|x| !matches!(x, ChatItem::Reasoning { text, .. } if text.is_empty()))
                    .collect()
            } else if log.ready {
                log.items().to_vec()
            } else {
                Vec::new()
            };
            if o.ref_.is_some() || !log.ready {
                log.reset_history(items);
            } else {
                log.reset(items);
            }
        }
        let queued = self
            .state
            .lock()
            .map(|mut st| {
                st.thread = id;
                if o.plan {
                    st.plan_model = Some(if res.str("model").is_empty() {
                        o.model.clone().unwrap_or_default()
                    } else {
                        res.str("model").to_string()
                    });
                }
                st.effort = effort;
                std::mem::take(&mut st.queue)
            })
            .unwrap_or_default();
        for p in queued {
            self.start_turn(p);
        }
        Ok(())
    }

    fn on_message(&self, m: &Json) {
        if m.has("id") && !m.has("method") {
            let reply = m.val("id").as_f64().and_then(|id| {
                self.state
                    .lock()
                    .ok()
                    .and_then(|mut st| st.pending.remove(&(id as u64)))
            });
            if let Some(p) = reply {
                let r = if truthy(m.val("error")) {
                    Err(match m.obj("error").str("message") {
                        "" => "codex request failed".to_string(),
                        msg => msg.to_string(),
                    })
                } else {
                    Ok(m.obj("result").clone())
                };
                let _ = p.send(r);
            }
            return;
        }
        let params = m.obj("params");
        let method = m.str("method");
        if m.has("id") {
            return self.on_request(m.val("id").clone(), method, params);
        }
        let Ok(mut st) = self.state.lock() else {
            return;
        };
        let Ok(mut log) = self.hooks.log.lock() else {
            return;
        };
        match method {
            "account/rateLimits/updated" => {
                log.plan_limits("codex", json!({"rateLimits":params.val("rateLimits")}))
            }
            "turn/started" => {
                st.prediction = None;
                st.turn = Some(params.obj("turn").str("id").to_string());
                log.set_busy(true);
            }
            // Sent after each model request; a resumed thread may repeat the last one before any turn runs.
            "thread/tokenUsage/updated" if st.turn.is_some() => {
                let usage = params.obj("tokenUsage");
                log.context(
                    usage.obj("last").val("totalTokens").as_u64(),
                    usage.val("modelContextWindow").as_u64(),
                    false,
                );
                if let Some(u) = codex_usage(params.obj("tokenUsage").obj("last")) {
                    (self.hooks.usage)(vec![u]);
                }
            }
            "turn/completed" => {
                let turn = params.obj("turn");
                let err = turn.obj("error").str("message");
                if turn.str("status") == "failed" && !err.is_empty() {
                    log.notice(err, Tone::Error);
                }
                let completed = st.turn.take();
                st.requests.clear();
                log.set_busy(false);
                if log.suggestions
                    && turn.str("status") == "completed"
                    && completed.as_deref() == Some(turn.str("id"))
                    && !turn.str("id").is_empty()
                    && !st.thread.is_empty()
                {
                    // Ignore unsupported-method replies on older servers. Only a
                    // matching prediction notification may populate the draft hint.
                    st.prediction = completed;
                    let id = self.next.fetch_add(1, Ordering::SeqCst);
                    self.post(&json!({"id":id,"method":"thread/prediction/request","params":{"threadId":st.thread,"sourceTurnId":st.prediction}}));
                }
            }
            "thread/prediction/updated"
                if params.str("threadId") == st.thread
                    && st.prediction.as_deref() == Some(params.str("sourceTurnId"))
                    && !self.stopping.load(Ordering::SeqCst) =>
            {
                st.prediction = None;
                let result = params.obj("result");
                if result.str("type") == "completed" {
                    log.suggest(result.str("text"));
                }
            }
            "item/started" | "item/completed" => {
                let Some(mut it) = codex_item(params.val("item"), &self.cwd, Some(&self.images))
                else {
                    return;
                };
                if method == "item/completed"
                    && params.obj("item").str("type") == "contextCompaction"
                {
                    log.context(None, None, true);
                }
                let prev = log.get(it.id()).cloned();
                match (&mut it, &prev) {
                    (
                        ChatItem::Tool {
                            output: out @ None, ..
                        },
                        Some(ChatItem::Tool { output, .. }),
                    ) => *out = output.clone(),
                    (
                        ChatItem::Assistant { text, .. } | ChatItem::Reasoning { text, .. },
                        Some(p),
                    ) if text.is_empty() => {
                        if let ChatItem::User { text: t, .. }
                        | ChatItem::Assistant { text: t, .. }
                        | ChatItem::Reasoning { text: t, .. }
                        | ChatItem::Notice { text: t, .. } = p
                        {
                            *text = t.clone();
                        }
                    }
                    _ => {}
                }
                log.upsert(it);
            }
            "item/agentMessage/delta"
            | "item/plan/delta"
            | "item/reasoning/summaryTextDelta"
            | "item/commandExecution/outputDelta" => {
                let id = params.str("itemId").to_string();
                if log.get(&id).is_none() {
                    if method == "item/commandExecution/outputDelta" {
                        return;
                    }
                    let item = if method == "item/reasoning/summaryTextDelta" {
                        ChatItem::Reasoning {
                            id: id.clone(),
                            text: String::new(),
                        }
                    } else {
                        ChatItem::Assistant {
                            id: id.clone(),
                            text: String::new(),
                        }
                    };
                    log.upsert(item);
                }
                log.append(&id, params.str("delta"));
            }
            "error" => {
                let err = params.obj("error").str("message");
                if params.val("willRetry") != &Value::Bool(true) && !err.is_empty() {
                    log.notice(err, Tone::Error);
                }
            }
            _ => {}
        }
    }

    fn on_request(&self, rpc: Value, method: &str, params: &Json) {
        let id = id_text(&rpc);
        match method {
            "item/commandExecution/requestApproval" => {
                let cmd = inner_command(params.str("command"));
                let title = format!("Run {}", truncate(cmd.split('\n').next().unwrap_or(""), 100));
                let detail = [cmd.as_str(), params.str("reason")].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n\n");
                if let Ok(mut st) = self.state.lock() {
                    st.requests.insert(id.clone(), Request { rpc, ask: false });
                }
                if let Ok(mut log) = self.hooks.log.lock() {
                    log.ask(ChatApproval { id, title, detail, ..Default::default() });
                }
            }
            "item/fileChange/requestApproval" => {
                if let Ok(mut st) = self.state.lock() {
                    st.requests.insert(id.clone(), Request { rpc, ask: false });
                }
                if let Ok(mut log) = self.hooks.log.lock() {
                    let (files, detail) = match log.get(params.str("itemId")) {
                        Some(ChatItem::Tool { summary, detail, .. }) => (summary.clone(), detail.clone()),
                        _ => ("files".to_string(), String::new()),
                    };
                    let detail = [params.str("reason"), detail.as_str()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n\n");
                    log.ask(ChatApproval { id, title: format!("Change {files}"), detail, ..Default::default() });
                }
            }
            "item/tool/requestUserInput" => {
                if let Ok(mut st) = self.state.lock() {
                    st.requests.insert(id.clone(), Request { rpc, ask: true });
                }
                if let Ok(mut log) = self.hooks.log.lock() {
                    log.ask(codex_questions(id, params));
                }
            }
            _ => self.post(&json!({ "id": rpc, "error": { "code": -32601, "message": format!("Saturn does not handle {method}") } })),
        }
    }

    fn on_exit(&self, code: Option<i32>, stderr: &str) {
        if !self.running.swap(false, Ordering::SeqCst) {
            return;
        }
        let pending: Vec<Reply> = self
            .state
            .lock()
            .map(|mut st| st.pending.drain().map(|(_, p)| p).collect())
            .unwrap_or_default();
        for p in pending {
            let _ = p.send(Err("codex stopped".into()));
        }
        let stopping = self.stopping.load(Ordering::SeqCst);
        // A stopped driver may already have a successor writing to the same log.
        if !stopping && let Ok(mut log) = self.hooks.log.lock() {
            log.set_busy(false);
        }
        (self.hooks.exit)(exit_message("codex", stopping, code, stderr));
    }

    fn start_turn(self: &Arc<Self>, p: Prompt) {
        if let Ok(mut log) = self.hooks.log.lock() {
            log.set_busy(true);
        }
        let mut input: Vec<Value> = Vec::new();
        if !p.text.is_empty() {
            input.push(json!({ "type": "text", "text": p.text, "text_elements": [] }));
        }
        input.extend(
            p.images
                .iter()
                .map(|i| json!({ "type": "localImage", "path": i.path })),
        );
        let (thread, effort, plan_model) = self
            .state
            .lock()
            .map(|st| (st.thread.clone(), st.effort, st.plan_model.clone()))
            .unwrap_or_default();
        let mut params = json!({ "threadId": thread, "input": input });
        // Resuming an already loaded shared thread keeps its running configuration.
        if let Some(effort) = effort {
            params["effort"] = json!(effort);
        }
        if let Some(model) = plan_model.filter(|s| !s.is_empty()) {
            let mut settings = json!({"model":model});
            if let Some(e) = effort {
                settings["reasoning_effort"] = json!(e.as_str());
            }
            params["collaborationMode"] = json!({"mode":"plan","settings":settings});
        }
        let rx = self.request("turn/start", params);
        let s = self.clone();
        tokio::spawn(async move {
            if let Err(e) = rx.await.unwrap_or_else(|_| Err("codex stopped".into()))
                && let Ok(mut log) = s.hooks.log.lock()
            {
                log.notice(&e, Tone::Error);
                log.set_busy(false);
            }
        });
    }
}

impl Driver for CodexDriver {
    fn ready(&self) -> Ready {
        self.ready.clone()
    }

    fn done(&self) -> Done {
        self.done.clone()
    }

    fn send(&self, p: Prompt) -> anyhow::Result<()> {
        let s = &self.shared;
        let Ok(mut st) = s.state.lock() else {
            return Ok(());
        };
        if st.thread.is_empty() {
            st.queue.push(p);
            drop(st);
            if let Ok(mut log) = s.hooks.log.lock() {
                log.set_busy(true);
            }
            return Ok(());
        }
        drop(st);
        s.start_turn(p);
        Ok(())
    }

    fn compact(&self) -> anyhow::Result<()> {
        let s = self.shared.clone();
        let thread = s.state.lock().unwrap().thread.clone();
        let rx = s.request("thread/compact/start", json!({"threadId":thread}));
        tokio::spawn(async move {
            if let Err(e) = rx.await.unwrap_or_else(|_| Err("Codex stopped".into()))
                && let Ok(mut log) = s.hooks.log.lock()
            {
                log.notice(&e, Tone::Error);
            }
        });
        Ok(())
    }

    fn interrupt(&self) {
        let s = &self.shared;
        let Some((thread, turn)) = s
            .state
            .lock()
            .ok()
            .and_then(|st| Some((st.thread.clone(), st.turn.clone()?)))
            .filter(|(t, _)| !t.is_empty())
        else {
            return;
        };
        drop(s.request(
            "turn/interrupt",
            json!({ "threadId": thread, "turnId": turn }),
        ));
    }

    fn approve(&self, id: &str, decision: ApprovalDecision) {
        let s = &self.shared;
        let Some(req) = s
            .state
            .lock()
            .ok()
            .and_then(|mut st| st.requests.remove(id))
        else {
            return;
        };
        let result = if req.ask {
            codex_answers(&ChatAnswers::new())
        } else {
            let value = match decision {
                ApprovalDecision::Allow => "accept",
                ApprovalDecision::Always => "acceptForSession",
                ApprovalDecision::Deny => "decline",
            };
            json!({ "decision": value })
        };
        s.post(&json!({ "id": req.rpc, "result": result }));
        if let Ok(mut log) = s.hooks.log.lock() {
            log.answered(id);
        }
    }

    fn answer(&self, id: &str, answers: ChatAnswers) {
        let s = &self.shared;
        let asked = s
            .state
            .lock()
            .ok()
            .and_then(|st| st.requests.get(id).map(|r| r.ask));
        if asked != Some(true) {
            return self.approve(id, ApprovalDecision::Deny);
        }
        let Some(req) = s
            .state
            .lock()
            .ok()
            .and_then(|mut st| st.requests.remove(id))
        else {
            return;
        };
        s.post(&json!({ "id": req.rpc, "result": codex_answers(&answers) }));
        if let Ok(mut log) = s.hooks.log.lock() {
            log.answered(id);
        }
    }

    fn stop(&self) {
        self.shared.stopping.store(true, Ordering::SeqCst);
        if let Ok(w) = self.shared.wire.lock()
            && let Some(w) = w.as_ref()
        {
            w.close();
        }
    }

    fn pid(&self) -> Option<u32> {
        match self.shared.wire.lock().ok()?.as_ref()? {
            Wire::Proc(process) => process.pid(),
            Wire::Ws(_) => None,
        }
    }

    fn alive(&self) -> bool {
        self.shared.running.load(Ordering::SeqCst)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_user_input_is_asked_and_answered_by_id() {
        let params = obj(&json!({ "questions": [
            { "id": "color", "header": "Color", "question": "Which color?", "isOther": true, "options": [{ "label": "Red", "description": "" }] },
            { "id": "pw", "header": "Login", "question": "Password for the box?", "isSecret": true, "options": null },
        ] }))
        .clone();
        let a = codex_questions("7".into(), &params);
        assert_eq!(a.questions[0].id, "color");
        assert!(a.questions[0].other && !a.questions[0].secret);
        assert!(a.questions[1].secret && a.questions[1].other);
        let answers = ChatAnswers::from([
            ("color".to_string(), vec!["Red".to_string()]),
            ("pw".to_string(), vec![]),
        ]);
        assert_eq!(
            codex_answers(&answers),
            json!({ "answers": { "color": { "answers": ["Red"] } } })
        );
    }

    fn tool(
        id: &str,
        name: &str,
        summary: &str,
        detail: &str,
        output: Option<&str>,
        status: ToolStatus,
    ) -> ChatItem {
        ChatItem::Tool {
            id: id.into(),
            name: name.into(),
            summary: summary.into(),
            detail: detail.into(),
            output: output.map(String::from),
            status,
            images: vec![],
            time: ToolTime::default(),
        }
    }

    #[test]
    fn unwraps_the_shell_codex_runs_commands_in() {
        assert_eq!(
            inner_command(r#"/bin/zsh -lc 'echo '\''hi'\'' > a'"#),
            "echo 'hi' > a"
        );
        assert_eq!(inner_command("ls -la"), "ls -la");
    }

    #[test]
    fn maps_thread_items_to_chat_items() {
        let c = |v: Value| codex_item(&v, "/r", None);
        assert_eq!(
            c(
                json!({ "type": "commandExecution", "id": "c1", "command": "bash -lc 'cat a.txt'", "commandActions": [{ "command": "cat a.txt" }], "aggregatedOutput": "hi", "exitCode": 0, "status": "completed" })
            ),
            Some(tool(
                "c1",
                "Shell",
                "cat a.txt",
                "cat a.txt",
                Some("hi"),
                ToolStatus::Done
            ))
        );
        assert!(matches!(
            c(
                json!({ "type": "commandExecution", "id": "c2", "command": "false", "exitCode": 1, "status": "failed" })
            ),
            Some(ChatItem::Tool {
                status: ToolStatus::Error,
                ..
            })
        ));
        assert!(matches!(
            c(json!({ "type": "fileChange", "id": "f1", "changes": [{ "path": "/r/src/a.ts", "kind": "update", "diff": "@@ -1 +1 @@" }], "status": "inProgress" })),
            Some(ChatItem::Tool { name, summary, status: ToolStatus::Running, .. }) if name == "Edit" && summary == "src/a.ts"
        ));
        assert_eq!(
            c(json!({ "type": "reasoning", "id": "r1", "summary": ["a", "b"], "content": [] })),
            Some(ChatItem::Reasoning {
                id: "r1".into(),
                text: "a\n\nb".into()
            })
        );
        assert_eq!(
            c(
                json!({ "type": "userMessage", "id": "u1", "content": [{ "type": "text", "text": "go" }] })
            ),
            Some(ChatItem::User {
                id: "u1".into(),
                text: "go".into(),
                images: None
            })
        );
        assert!(matches!(
            c(json!({ "type": "mcpToolCall", "id": "m1", "server": "notes", "tool": "search", "arguments": { "q": "x" }, "result": { "content": [{ "type": "text", "text": "found" }] }, "status": "completed" })),
            Some(ChatItem::Tool { name, output: Some(o), status: ToolStatus::Done, .. }) if name == "notes.search" && o == "found"
        ));
        assert_eq!(c(json!({ "type": "somethingNew", "id": "x" })), None);
    }

    #[tokio::test]
    async fn connects_when_the_shared_socket_appears_after_startup() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("late.sock");
        let (events, _rx) = mpsc::unbounded_channel();
        let server = async {
            tokio::time::sleep(Duration::from_millis(55)).await;
            let listener = tokio::net::UnixListener::bind(&path).unwrap();
            let (stream, _) = listener.accept().await.unwrap();
            tokio_tungstenite::accept_async(stream).await.unwrap()
        };
        let (wire, _server) = tokio::time::timeout(Duration::from_secs(4), async {
            tokio::join!(connect_ws(path.to_str().unwrap(), events), server)
        })
        .await
        .unwrap();
        assert!(matches!(wire, Some(Wire::Ws(_))));
        wire.unwrap().close();
    }

    #[test]
    fn builds_cli_arguments() {
        assert_eq!(
            codex_resume_argv("codex", "t1", Some("gpt"), Access::Auto),
            ["codex", "resume", "t1", "-m", "gpt", "--approve-for-me"]
        );
        assert_eq!(
            codex_resume_argv("codex", "t1", None, Access::Ask),
            ["codex", "resume", "t1"]
        );
        let mcp = McpServer {
            name: "saturn".into(),
            command: "s".into(),
            args: vec![],
            env: Default::default(),
        };
        assert_eq!(
            codex_mcp_config(Some(&mcp)).get("mcp_servers.saturn.default_tools_approval_mode"),
            Some(&json!("approve"))
        );
        assert_eq!(
            crate::driver::str_(&codex_policy(Access::Auto)["approvalsReviewer"]),
            "auto_review"
        );
    }
}
