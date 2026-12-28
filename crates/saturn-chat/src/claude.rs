use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

use regex::Regex;
use saturn_base::images::ImageStore;
use saturn_base::protocol::{
    Access, ApprovalDecision, ChatAnswers, ChatApproval, ChatDriver, ChatItem, ChatQuestion, Tone,
    ToolStatus, ToolTime,
};
use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::detect::claude_home;
use crate::driver::{
    Done, Driver, DriverHooks, DriverOpts, Json, JsonExt, JsonProcess, LatchSet, McpServer,
    ProcEvent, Prompt, Ready, asks_secret, chat_options, claude_usage, exit_message, js_string,
    json_process, latch, model_label, now_ms, obj, str_, truncate, truthy, user_item, write,
};
use crate::log::{ItemBuffer, Items};

pub fn projects_dir() -> PathBuf {
    claude_home().join("projects")
}

/// Claude Code keeps one JSONL transcript per session under a folder named after the cwd; the session id is unique, so search for it.
pub fn claude_transcript(ref_: &str, root: &Path) -> Option<PathBuf> {
    let rd = std::fs::read_dir(root).ok()?;
    let mut dirs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    dirs.sort();
    dirs.into_iter()
        .map(|d| d.join(format!("{ref_}.jsonl")))
        .find(|f| f.exists())
}

fn short(text: &str, max: usize) -> String {
    let line = text
        .split('\n')
        .find(|l| !l.trim().is_empty())
        .map(str::trim)
        .unwrap_or("");
    if line.chars().count() > max {
        format!("{}…", truncate(line, max - 1))
    } else {
        line.to_string()
    }
}

fn rel(p: &str, cwd: &str) -> String {
    p.strip_prefix(&format!("{cwd}/"))
        .map(String::from)
        .unwrap_or_else(|| p.to_string())
}

pub fn tool_summary(name: &str, input: &Json, cwd: &str) -> String {
    let path = [
        input.str("file_path"),
        input.str("notebook_path"),
        input.str("path"),
    ]
    .into_iter()
    .find(|s| !s.is_empty())
    .unwrap_or("");
    match name {
        "Bash" => return short(input.str("command"), 120),
        "Read" | "Write" | "Edit" | "MultiEdit" | "NotebookEdit" => return rel(path, cwd),
        "Grep" | "Glob" => {
            return format!(
                "{}{}",
                input.str("pattern"),
                if path.is_empty() {
                    String::new()
                } else {
                    format!(" in {}", rel(path, cwd))
                }
            );
        }
        "WebFetch" => return input.str("url").into(),
        "WebSearch" => return input.str("query").into(),
        "Task" | "Agent" => return input.str("description").into(),
        "TodoWrite" => return "Update the plan".into(),
        _ => {}
    }
    input
        .values()
        .find_map(|v| v.as_str())
        .map(|s| short(s, 120))
        .unwrap_or_default()
}

fn tool_detail(name: &str, input: &Json) -> String {
    match name {
        "Bash" => input.str("command").into(),
        "Edit" => format!(
            "{}\n--- old\n{}\n+++ new\n{}",
            input.str("file_path"),
            input.str("old_string"),
            input.str("new_string")
        ),
        "Write" => format!("{}\n{}", input.str("file_path"), input.str("content")),
        _ => serde_json::to_string_pretty(input).unwrap_or_default(),
    }
}

fn result_text(content: &Value, pictured: bool) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(a) => a
            .iter()
            .filter(|c| !pictured || obj(c).str("type") != "image")
            .map(|c| match obj(c).str("type") {
                "text" => obj(c).str("text").to_string(),
                "image" => "[image]".into(),
                _ => String::new(),
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// Commands and their output in a CLI transcript are wrapped in tags; they are not something the user said.
fn hidden_user_text(text: &str) -> bool {
    static TAG: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^\s*<(command-|local-command-|system-reminder|task-notification)").unwrap()
    });
    TAG.is_match(text) || text.starts_with("Caveat: ")
}

/// Claude Code records a stop as a user message, though the user did not write it.
fn interrupted(text: &str) -> bool {
    static STOP: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^\s*\[Request interrupted by user[^\]]*\]\s*$").unwrap());
    STOP.is_match(text)
}

/// Turns Claude Code messages (live stream-json, or lines of a transcript file) into chat items.
pub struct ClaudeReader {
    cwd: String,
    images: Option<ImageStore>,
    done: HashMap<String, usize>,
    streamed: HashMap<String, usize>,
    blocks: HashMap<i64, String>,
    msg_id: String,
    seq: u64,
}

fn next(counts: &mut HashMap<String, usize>, key: String) -> String {
    let n = counts.entry(key.clone()).or_insert(0);
    let id = format!("{key}:{n}");
    *n += 1;
    id
}

impl ClaudeReader {
    pub fn new(cwd: &str, images: Option<ImageStore>) -> Self {
        Self {
            cwd: cwd.into(),
            images,
            done: HashMap::new(),
            streamed: HashMap::new(),
            blocks: HashMap::new(),
            msg_id: String::new(),
            seq: 0,
        }
    }

    fn fallback_id(&mut self, m: &Json) -> String {
        match m.str("uuid") {
            "" => {
                let id = format!("u{}", self.seq);
                self.seq += 1;
                id
            }
            u => u.into(),
        }
    }

    fn image(&self, block: &Json) -> Option<String> {
        let src = block.obj("source");
        if block.str("type") != "image" || src.str("type") != "base64" {
            return None;
        }
        self.images
            .as_ref()?
            .inline(src.str("media_type"), src.str("data"))
    }

    /// What the user sent while a turn ran: Claude Code writes it as an attachment, not as a user message.
    fn queued(&mut self, items: &mut dyn Items, m: &Json) {
        let a = m.obj("attachment");
        if a.str("type") != "queued_command" || a.str("commandMode") != "prompt" {
            return;
        }
        let mut images = Vec::new();
        let text = match a.val("prompt") {
            Value::String(s) => s.clone(),
            Value::Array(blocks) => {
                images.extend(blocks.iter().filter_map(|b| self.image(obj(b))));
                blocks
                    .iter()
                    .map(obj)
                    .filter(|b| b.str("type") == "text")
                    .map(|b| b.str("text"))
                    .collect::<Vec<_>>()
                    .join("\n")
            }
            _ => return,
        };
        if hidden_user_text(&text) || text.is_empty() && images.is_empty() {
            return;
        }
        let id = self.fallback_id(m);
        items.upsert(ChatItem::User {
            id,
            text,
            images: (!images.is_empty()).then_some(images),
        });
    }

    pub fn message(&mut self, items: &mut dyn Items, m: &Json) {
        if m.val("isSidechain") == &Value::Bool(true)
            || m.val("isMeta") == &Value::Bool(true)
            // What a transcript marks isMeta, such as a skill's text, is isSynthetic in the live stream.
            || m.val("isSynthetic") == &Value::Bool(true)
            || truthy(m.val("parent_tool_use_id"))
        {
            return;
        }
        if m.str("type") == "system" && m.str("subtype") == "compact_boundary" {
            items.upsert(ChatItem::Notice {
                id: self.fallback_id(m),
                text: "Context compacted".into(),
                tone: Tone::Info,
            });
            return;
        }
        if m.str("type") == "attachment" {
            return self.queued(items, m);
        }
        let msg = m.obj("message");
        let content = msg.val("content");
        if m.str("type") == "user" {
            // The CLI replays the generated summary as a synthetic user message.
            if m.val("isCompactSummary") == &Value::Bool(true)
                || (m.val("isSynthetic") == &Value::Bool(true) && content.is_string())
            {
                return;
            }
            let stop = match content {
                Value::String(t) => interrupted(t),
                Value::Array(a) => {
                    !a.is_empty()
                        && a.iter().all(|c| {
                            obj(c).str("type") == "text" && interrupted(obj(c).str("text"))
                        })
                }
                _ => false,
            };
            if stop {
                let id = self.fallback_id(m);
                items.upsert(ChatItem::Notice {
                    id,
                    text: "Stopped".into(),
                    tone: Tone::Info,
                });
                return;
            }
            if let Value::String(text) = content {
                if !hidden_user_text(text) {
                    let id = self.fallback_id(m);
                    items.upsert(ChatItem::User {
                        id,
                        text: text.clone(),
                        images: None,
                    });
                }
                return;
            }
            let Value::Array(blocks) = content else {
                return;
            };
            let mut texts: Vec<String> = Vec::new();
            let mut images: Vec<String> = Vec::new();
            for raw in blocks {
                let c = obj(raw);
                match c.str("type") {
                    "tool_result" => {
                        if let Some(ChatItem::Tool {
                            id,
                            name,
                            summary,
                            detail,
                            ..
                        }) = items.get(c.str("tool_use_id")).cloned()
                        {
                            let status = if c.val("is_error") == &Value::Bool(true) {
                                ToolStatus::Error
                            } else {
                                ToolStatus::Done
                            };
                            let images: Vec<String> = c
                                .arr("content")
                                .iter()
                                .filter_map(|b| self.image(obj(b)))
                                .collect();
                            items.upsert(ChatItem::Tool {
                                id,
                                name,
                                summary,
                                detail,
                                output: Some(result_text(c.val("content"), !images.is_empty())),
                                status,
                                images,
                                time: ToolTime::default(),
                            });
                        }
                    }
                    "text" if !hidden_user_text(c.str("text")) => texts.push(c.str("text").into()),
                    "image" => images.extend(self.image(c)),
                    _ => {}
                }
            }
            if texts.is_empty() && images.is_empty() {
                return;
            }
            let id = self.fallback_id(m);
            items.upsert(ChatItem::User {
                id,
                text: texts.join("\n"),
                images: (!images.is_empty()).then_some(images),
            });
            return;
        }
        let Value::Array(blocks) = content else {
            return;
        };
        if m.str("type") != "assistant" {
            return;
        }
        let id = if msg.str("id").is_empty() {
            m.str("uuid")
        } else {
            msg.str("id")
        };
        for raw in blocks {
            let c = obj(raw);
            match c.str("type") {
                "text" if !c.str("text").is_empty() => {
                    let iid = next(&mut self.done, format!("{id}:text"));
                    items.upsert(ChatItem::Assistant {
                        id: iid,
                        text: c.str("text").into(),
                    });
                }
                "thinking" if !c.str("thinking").is_empty() => {
                    let iid = next(&mut self.done, format!("{id}:think"));
                    items.upsert(ChatItem::Reasoning {
                        id: iid,
                        text: c.str("thinking").into(),
                    });
                }
                "tool_use" => {
                    let name = c.str("name");
                    let input = c.obj("input");
                    let (output, status, images) = match items.get(c.str("id")) {
                        Some(ChatItem::Tool {
                            output,
                            status,
                            images,
                            ..
                        }) => (output.clone(), *status, images.clone()),
                        _ => (None, ToolStatus::Running, Vec::new()),
                    };
                    items.upsert(ChatItem::Tool {
                        id: c.str("id").into(),
                        name: name.into(),
                        summary: tool_summary(name, input, &self.cwd),
                        detail: tool_detail(name, input),
                        output,
                        status,
                        images,
                        time: ToolTime::default(),
                    });
                }
                _ => {}
            }
        }
    }

    /// Partial message events, so text appears while it is written. The finished message replaces it under the same id.
    pub fn stream(&mut self, items: &mut dyn Items, m: &Json) {
        if truthy(m.val("parent_tool_use_id")) {
            return;
        }
        let ev = m.obj("event");
        let index = ev.val("index").as_i64().unwrap_or(-1);
        match ev.str("type") {
            "message_start" => {
                self.msg_id = ev.obj("message").str("id").into();
                self.blocks.clear();
            }
            "content_block_start" => {
                let b = ev.obj("content_block");
                let (key, reasoning) = match b.str("type") {
                    "text" => ("text", false),
                    "thinking" => ("think", true),
                    _ => return,
                };
                let id = next(&mut self.streamed, format!("{}:{key}", self.msg_id));
                self.blocks.insert(index, id.clone());
                if items.get(&id).is_none() {
                    items.upsert(if reasoning {
                        ChatItem::Reasoning {
                            id,
                            text: String::new(),
                        }
                    } else {
                        ChatItem::Assistant {
                            id,
                            text: String::new(),
                        }
                    });
                }
            }
            "content_block_delta" => {
                let Some(id) = self.blocks.get(&index) else {
                    return;
                };
                let d = ev.obj("delta");
                let text = match d.str("type") {
                    "text_delta" => d.str("text"),
                    "thinking_delta" => d.str("thinking"),
                    _ => "",
                };
                items.append(id, text);
            }
            _ => {}
        }
    }
}

/// The conversation in a transcript file; an unreadable file reads as empty.
pub fn claude_history(file: &Path, cwd: &str, images: Option<&ImageStore>) -> Vec<ChatItem> {
    let mut buf = ItemBuffer::new();
    let mut reader = ClaudeReader::new(cwd, images.cloned());
    let raw = std::fs::read(file).unwrap_or_default();
    for line in String::from_utf8_lossy(&raw).split('\n') {
        if line.trim().is_empty() {
            continue;
        }
        if let Ok(Value::Object(m)) = serde_json::from_str::<Value>(line) {
            buf.clock = chrono::DateTime::parse_from_rfc3339(m.str("timestamp"))
                .ok()
                .map(|t| t.timestamp_millis());
            reader.message(&mut buf, &m);
        }
    }
    buf.into_items()
        .into_iter()
        .filter(|it| !matches!(it, ChatItem::Reasoning { text, .. } if text.is_empty()))
        .collect()
}

const ASK: &str = "AskUserQuestion";

/// AskUserQuestion's input as questions; the id is the index, since Claude wants the answers keyed by the question's text.
fn claude_questions(id: String, input: &Json) -> ChatApproval {
    let questions: Vec<ChatQuestion> = input
        .arr("questions")
        .iter()
        .enumerate()
        .map(|(i, q)| {
            let q = obj(q);
            ChatQuestion {
                id: i.to_string(),
                header: q.str("header").into(),
                question: q.str("question").into(),
                options: chat_options(q.arr("options")),
                multi: truthy(q.val("multiSelect")),
                other: true,
                secret: asks_secret(&format!("{} {}", q.str("header"), q.str("question"))),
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

/// The input Claude gets back for AskUserQuestion: what it asked, plus the answers by question text.
fn claude_answers(input: &Json, answers: &ChatAnswers) -> Value {
    let mut by_text = Json::new();
    for (i, q) in input.arr("questions").iter().enumerate() {
        if let Some(a) = answers.get(&i.to_string()).filter(|a| !a.is_empty()) {
            by_text.insert(obj(q).str("question").into(), json!(a.join(", ")));
        }
    }
    let mut out = input.clone();
    out.insert("answers".into(), Value::Object(by_text));
    Value::Object(out)
}

pub fn claude_mcp_args(mcp: Option<&McpServer>) -> Vec<String> {
    let Some(mcp) = mcp else { return Vec::new() };
    let config = json!({ "mcpServers": { &mcp.name: { "type": "stdio", "command": mcp.command, "args": mcp.args, "env": mcp.env } } });
    vec![
        "--mcp-config".into(),
        config.to_string(),
        format!("--allowedTools=mcp__{}", mcp.name),
    ]
}

pub fn claude_access_args(access: Access) -> Vec<String> {
    match access {
        Access::Full => vec!["--dangerously-skip-permissions".into()],
        Access::Auto => vec!["--permission-mode".into(), "auto".into()],
        Access::Readonly => vec![
            "--tools".into(),
            "Read,Glob,Grep".into(),
            "--strict-mcp-config".into(),
        ],
        Access::Ask => Vec::new(),
    }
}

pub fn claude_resume_argv(
    bin: &str,
    ref_: &str,
    model: Option<&str>,
    access: Access,
) -> Vec<String> {
    let mut v = vec![bin.to_string(), "--resume".into(), ref_.to_string()];
    if let Some(m) = model.filter(|m| !m.is_empty()) {
        v.extend(["--model".into(), m.to_string()]);
    }
    v.extend(claude_access_args(access));
    v
}

struct Shared {
    hooks: DriverHooks,
    proc: JsonProcess,
    images: ImageStore,
    state: Mutex<State>,
    stopping: AtomicBool,
    interrupted: AtomicBool,
    running: AtomicBool,
    seq: AtomicU64,
}

struct State {
    reader: ClaudeReader,
    requests: HashMap<String, Json>,
}

pub struct ClaudeDriver {
    shared: Arc<Shared>,
    ready: Ready,
    done: Done,
}

impl ClaudeDriver {
    /// Starts the CLI; needs a tokio runtime.
    pub fn new(o: DriverOpts, hooks: DriverHooks) -> Self {
        let transcript = o
            .ref_
            .as_deref()
            .and_then(|r| claude_transcript(r, &projects_dir()));
        let ref_ = o
            .ref_
            .clone()
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        if o.ref_.is_none() {
            (hooks.ref_)(ref_.clone());
        }
        if let Ok(mut log) = hooks.log.lock() {
            let items = match &transcript {
                Some(t) => claude_history(t, &o.cwd, Some(&o.images)),
                None if log.ready => log.items().to_vec(),
                None => Vec::new(),
            };
            if transcript.is_some() || !log.ready {
                log.reset_history(items);
            } else {
                log.reset(items);
            }
        }
        let mut args: Vec<String> = [
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
            "--permission-prompt-tool",
            "stdio",
        ]
        .map(String::from)
        .to_vec();
        args.extend([
            if transcript.is_some() {
                "--resume"
            } else {
                "--session-id"
            }
            .to_string(),
            ref_,
        ]);
        if let Some(m) = o.model.as_deref().filter(|m| !m.is_empty()) {
            args.extend(["--model".into(), m.to_string()]);
        }
        if o.suggestions {
            args.extend(["--prompt-suggestions".into(), "true".into()]);
        }
        args.extend(claude_access_args(o.access));
        if o.plan {
            args.extend(["--permission-mode".into(), "plan".into()]);
        }
        args.extend(crate::driver::effort_args(
            Some(ChatDriver::Claude),
            o.effort,
        ));
        args.extend(claude_mcp_args(o.mcp.as_ref()));
        let mut po = o.clone();
        if o.mcp.is_some() {
            // A task can take long; without this Claude gives up on an MCP call that waits for one.
            po.env = std::iter::once(("MCP_TOOL_TIMEOUT".to_string(), "3600000".to_string()))
                .chain(o.env.clone())
                .collect();
        }
        let (proc, events) = json_process(&po, &args);
        let shared = Arc::new(Shared {
            hooks,
            proc,
            images: o.images.clone(),
            state: Mutex::new(State {
                reader: ClaudeReader::new(&o.cwd, Some(o.images.clone())),
                requests: HashMap::new(),
            }),
            stopping: AtomicBool::new(false),
            interrupted: AtomicBool::new(false),
            running: AtomicBool::new(true),
            seq: AtomicU64::new(0),
        });
        let (ready_set, ready) = latch();
        ready_set.set(Ok(()));
        let (done_set, done) = latch();
        shared.ask_settings();
        tokio::spawn(run(shared.clone(), events, done_set));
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
    /// The applied settings name the model an alias resolved to and the effort from flags, env or settings files.
    fn ask_settings(&self) {
        let n = self.seq.fetch_add(1, Ordering::SeqCst);
        write(
            &self.proc,
            &json!({ "type": "control_request", "request_id": format!("settings-{n}"), "request": { "subtype": "get_settings" } }),
        );
    }

    fn on_message(&self, m: &Json) {
        let Ok(mut st) = self.state.lock() else {
            return;
        };
        let Ok(mut log) = self.hooks.log.lock() else {
            return;
        };
        match m.str("type") {
            "rate_limit_event" => log.plan_limits("claude", m.val("rate_limit_info").clone()),
            "stream_event" => {
                // Claude starts a turn by itself when something it left in the background ends.
                if m.obj("event").str("type") == "message_start"
                    && !truthy(m.val("parent_tool_use_id"))
                    && !self.stopping.load(Ordering::SeqCst)
                {
                    let u = m.obj("event").obj("message").obj("usage");
                    let used = [
                        "input_tokens",
                        "cache_read_input_tokens",
                        "cache_creation_input_tokens",
                    ]
                    .iter()
                    .filter_map(|k| u.val(k).as_u64())
                    .sum::<u64>();
                    if used > 0 {
                        log.context(Some(used), None, false);
                    }
                    log.set_busy(true);
                }
                st.reader.stream(&mut *log, m)
            }
            "user" | "assistant" => st.reader.message(&mut *log, m),
            "system" if m.str("subtype") == "compact_boundary" => {
                log.context(None, None, true);
                st.reader.message(&mut *log, m);
            }
            "system" if m.str("subtype") == "background_tasks_changed" => {
                log.set_background(m.arr("tasks").len())
            }
            "prompt_suggestion" if !self.stopping.load(Ordering::SeqCst) => {
                log.suggest(m.str("suggestion"))
            }
            "result" => {
                let sub = m.val("subtype");
                let asked = self.interrupted.swap(false, Ordering::SeqCst);
                if !asked && m.val("is_error") == &Value::Bool(true)
                    || (m.has("subtype") && sub.as_str() != Some("success"))
                {
                    let errors = m
                        .arr("errors")
                        .iter()
                        .map(js_string)
                        .collect::<Vec<_>>()
                        .join("\n");
                    let why = [m.str("result").to_string(), errors, str_(sub).to_string()]
                        .into_iter()
                        .find(|s| !s.is_empty())
                        .unwrap_or_default();
                    static INTERRUPT: LazyLock<Regex> =
                        LazyLock::new(|| Regex::new(r"(?i)interrupt").unwrap());
                    if !why.is_empty() && !INTERRUPT.is_match(&why) {
                        log.notice(&why, Tone::Error);
                    }
                }
                let limits = m.obj("modelUsage");
                if limits.len() == 1 {
                    log.context(
                        None,
                        limits
                            .values()
                            .next()
                            .and_then(|v| v.get("contextWindow"))
                            .and_then(Value::as_u64),
                        false,
                    );
                }
                let used = claude_usage(m.obj("model_usage_since_last_result"));
                if !used.is_empty() {
                    (self.hooks.usage)(used);
                }
                st.requests.clear();
                log.set_busy(false);
                // /model or /effort may have changed them during the turn.
                self.ask_settings();
            }
            "control_response" => {
                let res = m.obj("response");
                if res.str("request_id").starts_with("settings-") && res.str("subtype") == "success"
                {
                    let applied = res.obj("response").obj("applied");
                    let label = model_label(applied.str("model"), applied.str("effort"));
                    if !label.is_empty() {
                        (self.hooks.model)(label);
                    }
                }
            }
            "control_request" => {
                let req = m.obj("request");
                let id = m.str("request_id").to_string();
                if req.str("subtype") == "can_use_tool" && req.str("tool_name") == ASK {
                    st.requests.insert(id.clone(), req.clone());
                    log.ask(claude_questions(id, req.obj("input")));
                } else if req.str("subtype") == "can_use_tool" {
                    st.requests.insert(id.clone(), req.clone());
                    let name = if req.str("display_name").is_empty() {
                        req.str("tool_name")
                    } else {
                        req.str("display_name")
                    };
                    let input = req.obj("input");
                    let title = match req.str("title") {
                        "" => format!("{name}: {}", tool_summary(req.str("tool_name"), input, "")),
                        t => t.into(),
                    };
                    let detail = match req.str("description") {
                        "" => tool_detail(req.str("tool_name"), input),
                        d => d.into(),
                    };
                    log.ask(ChatApproval {
                        id,
                        title,
                        detail,
                        ..Default::default()
                    });
                } else {
                    write(
                        &self.proc,
                        &json!({ "type": "control_response", "response": { "subtype": "error", "request_id": id, "error": format!("Saturn does not handle {}", req.str("subtype")) } }),
                    );
                }
            }
            _ => {}
        }
    }

    fn on_exit(&self, code: Option<i32>, stderr: &str) {
        self.running.store(false, Ordering::SeqCst);
        let stopping = self.stopping.load(Ordering::SeqCst);
        // A stopped driver may already have a successor writing to the same log.
        if !stopping && let Ok(mut log) = self.hooks.log.lock() {
            log.set_busy(false);
            log.set_background(0);
        }
        (self.hooks.exit)(exit_message("claude", stopping, code, stderr));
    }
}

impl Driver for ClaudeDriver {
    fn ready(&self) -> Ready {
        self.ready.clone()
    }

    fn done(&self) -> Done {
        self.done.clone()
    }

    fn send(&self, p: Prompt) -> anyhow::Result<()> {
        let s = &self.shared;
        let mut images: Vec<Value> = Vec::new();
        for i in &p.images {
            let data = s.images.read(&i.id)?.data;
            images.push(json!({ "type": "image", "source": { "type": "base64", "media_type": i.media_type, "data": data } }));
        }
        if let Ok(mut log) = s.hooks.log.lock() {
            log.upsert(user_item(
                &format!(
                    "local-{}-{}",
                    now_ms(),
                    s.seq.fetch_add(1, Ordering::SeqCst)
                ),
                &p,
            ));
            log.set_busy(true);
        }
        let content = if images.is_empty() {
            Value::String(p.text)
        } else {
            if !p.text.is_empty() {
                images.push(json!({ "type": "text", "text": p.text }));
            }
            Value::Array(images)
        };
        write(
            &s.proc,
            &json!({ "type": "user", "message": { "role": "user", "content": content } }),
        );
        Ok(())
    }

    fn compact(&self) -> anyhow::Result<()> {
        let s = &self.shared;
        if let Ok(mut log) = s.hooks.log.lock() {
            log.set_busy(true);
        }
        write(
            &s.proc,
            &json!({ "type": "user", "message": { "role": "user", "content": "/compact" } }),
        );
        Ok(())
    }

    fn interrupt(&self) {
        self.shared.interrupted.store(true, Ordering::SeqCst);
        let n = self.shared.seq.fetch_add(1, Ordering::SeqCst);
        write(
            &self.shared.proc,
            &json!({ "type": "control_request", "request_id": format!("int-{n}"), "request": { "subtype": "interrupt" } }),
        );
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
        let response = match decision {
            ApprovalDecision::Deny if req.str("tool_name") == ASK => {
                json!({ "behavior": "deny", "message": "The user skipped these questions. Go on with your best judgment, or ask in plain text if you cannot." })
            }
            ApprovalDecision::Deny => {
                json!({ "behavior": "deny", "message": "The user declined this. Ask how to proceed instead of retrying." })
            }
            _ => {
                let mut r = json!({ "behavior": "allow", "updatedInput": req.obj("input") });
                if decision == ApprovalDecision::Always && req.is_arr("permission_suggestions") {
                    r["updatedPermissions"] = req.val("permission_suggestions").clone();
                }
                r
            }
        };
        write(
            &s.proc,
            &json!({ "type": "control_response", "response": { "subtype": "success", "request_id": id, "response": response } }),
        );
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
            .and_then(|st| st.requests.get(id).map(|r| r.str("tool_name") == ASK));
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
        let input = claude_answers(req.obj("input"), &answers);
        write(
            &s.proc,
            &json!({ "type": "control_response", "response": { "subtype": "success", "request_id": id, "response": { "behavior": "allow", "updatedInput": input } } }),
        );
        if let Ok(mut log) = s.hooks.log.lock() {
            log.answered(id);
        }
    }

    fn stop(&self) {
        self.shared.stopping.store(true, Ordering::SeqCst);
        self.shared.proc.end();
        self.shared.proc.kill();
    }

    fn pid(&self) -> Option<u32> {
        self.shared.proc.pid()
    }

    fn alive(&self) -> bool {
        self.shared.running.load(Ordering::SeqCst)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ask_user_question_is_asked_and_answered_by_question_text() {
        let input = m(json!({ "questions": [
            { "question": "Which color?", "header": "Color", "multiSelect": true, "options": [{ "label": "Red", "description": "warm" }, { "label": "Blue", "description": "" }] },
            { "question": "Your GitHub token?", "header": "Token", "options": [] },
        ] }));
        let a = claude_questions("r1".into(), &input);
        assert_eq!(a.title, "Which color?");
        assert_eq!(a.questions[0].options.len(), 2);
        assert!(a.questions[0].multi && !a.questions[0].secret);
        assert!(a.questions[1].secret);
        let answers = ChatAnswers::from([
            ("0".to_string(), vec!["Red".to_string(), "Blue".to_string()]),
            ("1".to_string(), vec![]),
        ]);
        let out = claude_answers(&input, &answers);
        assert_eq!(out["answers"], json!({ "Which color?": "Red, Blue" }));
        assert_eq!(out["questions"], input["questions"]);
    }

    fn m(v: Value) -> Json {
        v.as_object().cloned().unwrap_or_default()
    }

    fn ev(event: Value) -> Json {
        m(json!({ "type": "stream_event", "event": event, "parent_tool_use_id": null }))
    }

    #[test]
    fn shows_a_stop_as_a_notice_not_as_something_the_user_wrote() {
        let mut buf = ItemBuffer::new();
        let mut r = ClaudeReader::new("/repo", None);
        r.message(&mut buf, &m(json!({ "type": "user", "uuid": "a", "message": { "content": [{ "type": "text", "text": "[Request interrupted by user for tool use]" }] } })));
        r.message(&mut buf, &m(json!({ "type": "user", "uuid": "b", "message": { "content": "[Request interrupted by user]" } })));
        assert_eq!(
            buf.items(),
            [
                ChatItem::Notice {
                    id: "a".into(),
                    text: "Stopped".into(),
                    tone: Tone::Info
                },
                ChatItem::Notice {
                    id: "b".into(),
                    text: "Stopped".into(),
                    tone: Tone::Info
                },
            ]
        );
    }

    #[test]
    fn shows_what_was_sent_while_a_turn_ran() {
        let mut buf = ItemBuffer::new();
        let mut r = ClaudeReader::new("/repo", None);
        let queued = |id: &str, mode: &str, prompt: Value| {
            m(
                json!({ "type": "attachment", "uuid": id, "attachment": { "type": "queued_command", "commandMode": mode, "prompt": prompt } }),
            )
        };
        r.message(&mut buf, &queued("a", "prompt", json!("also this")));
        r.message(&mut buf, &queued("b", "task-notification", json!("done")));
        r.message(
            &mut buf,
            &queued(
                "c",
                "prompt",
                json!([{ "type": "text", "text": "and that" }]),
            ),
        );
        let user = |id: &str, text: &str| ChatItem::User {
            id: id.into(),
            text: text.into(),
            images: None,
        };
        assert_eq!(buf.items(), [user("a", "also this"), user("c", "and that")]);
    }

    #[test]
    fn replaces_streamed_text_with_the_finished_message_under_the_same_id() {
        let mut buf = ItemBuffer::new();
        let mut r = ClaudeReader::new("/repo", None);
        r.stream(
            &mut buf,
            &ev(json!({ "type": "message_start", "message": { "id": "m1" } })),
        );
        r.stream(&mut buf, &ev(json!({ "type": "content_block_start", "index": 0, "content_block": { "type": "thinking" } })));
        r.stream(&mut buf, &ev(json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "thinking_delta", "thinking": "hm" } })));
        r.stream(&mut buf, &ev(json!({ "type": "content_block_start", "index": 1, "content_block": { "type": "text" } })));
        r.stream(&mut buf, &ev(json!({ "type": "content_block_delta", "index": 1, "delta": { "type": "text_delta", "text": "Hel" } })));
        assert!(
            matches!(buf.items(), [ChatItem::Reasoning { .. }, ChatItem::Assistant { text, .. }] if text == "Hel")
        );
        r.message(&mut buf, &m(json!({ "type": "assistant", "message": { "id": "m1", "content": [{ "type": "thinking", "thinking": "hmm" }, { "type": "text", "text": "Hello" }] } })));
        assert_eq!(
            buf.items(),
            [
                ChatItem::Reasoning {
                    id: "m1:think:0".into(),
                    text: "hmm".into()
                },
                ChatItem::Assistant {
                    id: "m1:text:0".into(),
                    text: "Hello".into()
                }
            ]
        );
    }

    #[test]
    fn pairs_tool_calls_with_their_results_and_hides_what_the_user_did_not_write() {
        let mut buf = ItemBuffer::new();
        let mut r = ClaudeReader::new("/repo", None);
        r.message(&mut buf, &m(json!({ "type": "user", "uuid": "u1", "message": { "content": "<command-name>/clear</command-name>" } })));
        r.message(
            &mut buf,
            &m(json!({ "type": "user", "uuid": "u2", "message": { "content": "Fix it" } })),
        );
        r.message(&mut buf, &m(json!({ "type": "assistant", "message": { "id": "m1", "content": [{ "type": "tool_use", "id": "t1", "name": "Edit", "input": { "file_path": "/repo/src/a.ts", "old_string": "a", "new_string": "b" } }] } })));
        assert!(
            matches!(buf.get("t1"), Some(ChatItem::Tool { summary, status: ToolStatus::Running, output: None, .. }) if summary == "src/a.ts")
        );
        r.message(&mut buf, &m(json!({ "type": "user", "message": { "content": [{ "type": "tool_result", "tool_use_id": "t1", "content": [{ "type": "text", "text": "ok" }] }] } })));
        r.message(&mut buf, &m(json!({ "type": "assistant", "isSidechain": true, "message": { "id": "m2", "content": [{ "type": "text", "text": "subagent" }] } })));
        r.message(&mut buf, &m(json!({ "type": "assistant", "parent_tool_use_id": "t9", "message": { "id": "m3", "content": [{ "type": "text", "text": "nested" }] } })));
        assert!(matches!(
            buf.items(),
            [ChatItem::User { .. }, ChatItem::Tool { .. }]
        ));
        assert!(
            matches!(buf.get("t1"), Some(ChatItem::Tool { output: Some(o), status: ToolStatus::Done, .. }) if o == "ok")
        );
    }

    #[test]
    fn reads_a_transcript_file_and_skips_lines_it_does_not_know() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("s.jsonl");
        let lines = [
            json!({ "type": "summary", "summary": "x" }),
            json!({ "type": "user", "uuid": "u1", "message": { "role": "user", "content": "hi" } }),
            json!({ "type": "assistant", "uuid": "a1", "message": { "id": "m1", "content": [{ "type": "thinking", "thinking": "" }, { "type": "text", "text": "hello" }] } }),
        ];
        std::fs::write(
            &f,
            lines
                .iter()
                .map(|l| l.to_string())
                .collect::<Vec<_>>()
                .join("\n")
                + "\nnot json\n",
        )
        .unwrap();
        assert_eq!(
            claude_history(&f, "/repo", None),
            [
                ChatItem::User {
                    id: "u1".into(),
                    text: "hi".into(),
                    images: None
                },
                ChatItem::Assistant {
                    id: "m1:text:0".into(),
                    text: "hello".into()
                }
            ]
        );
    }

    #[test]
    fn hides_the_text_a_skill_loads() {
        for mark in ["isSynthetic", "isMeta"] {
            let mut buf = ItemBuffer::new();
            let mut r = ClaudeReader::new("/repo", None);
            r.message(&mut buf, &m(json!({ "type": "assistant", "message": { "id": "m1", "content": [{ "type": "tool_use", "id": "t1", "name": "Skill", "input": { "skill": "on-behalf" } }] } })));
            r.message(&mut buf, &m(json!({ "type": "user", "message": { "content": [{ "type": "tool_result", "tool_use_id": "t1", "content": "Launching skill: on-behalf" }] } })));
            r.message(&mut buf, &m(json!({ "type": "user", "uuid": "u1", mark: true, "message": { "content": [{ "type": "text", "text": "Base directory for this skill: /s" }] } })));
            assert!(matches!(
                buf.items(),
                [ChatItem::Tool {
                    status: ToolStatus::Done,
                    ..
                }]
            ));
        }
    }

    #[test]
    fn times_tool_calls_by_the_transcript() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("s.jsonl");
        let lines = [
            json!({ "type": "assistant", "timestamp": "1970-01-01T00:00:01.000Z", "message": { "id": "m1", "content": [{ "type": "tool_use", "id": "t1", "name": "Bash", "input": { "command": "ls" } }] } }),
            json!({ "type": "user", "timestamp": "1970-01-01T00:00:03.500Z", "message": { "content": [{ "type": "tool_result", "tool_use_id": "t1", "content": "ok" }] } }),
        ];
        std::fs::write(&f, lines.map(|l| l.to_string()).join("\n")).unwrap();
        let items = claude_history(&f, "/repo", None);
        let [ChatItem::Tool { time, .. }] = items.as_slice() else {
            panic!("no tool")
        };
        assert_eq!((time.started_at, time.ended_at), (Some(1000), Some(3500)));
    }

    #[test]
    fn summarises_tools_by_what_they_touch() {
        assert_eq!(
            tool_summary("Bash", &m(json!({ "command": "pnpm test\nmore" })), "/r"),
            "pnpm test"
        );
        assert_eq!(
            tool_summary(
                "Grep",
                &m(json!({ "pattern": "foo", "path": "/r/src" })),
                "/r"
            ),
            "foo in src"
        );
        assert_eq!(
            tool_summary("mcp__x__y", &m(json!({ "q": "find me" })), "/r"),
            "find me"
        );
    }

    #[test]
    fn builds_cli_arguments() {
        assert_eq!(
            claude_resume_argv("claude", "r1", Some("opus"), Access::Full),
            [
                "claude",
                "--resume",
                "r1",
                "--model",
                "opus",
                "--dangerously-skip-permissions"
            ]
        );
        assert_eq!(
            claude_access_args(Access::Auto),
            ["--permission-mode", "auto"]
        );
        let mcp = McpServer {
            name: "saturn".into(),
            command: "saturn".into(),
            args: vec!["mcp".into()],
            env: Default::default(),
        };
        let a = claude_mcp_args(Some(&mcp));
        assert_eq!(a[0], "--mcp-config");
        assert_eq!(a[2], "--allowedTools=mcp__saturn");
        assert_eq!(
            serde_json::from_str::<Value>(&a[1]).unwrap()["mcpServers"]["saturn"]["args"],
            json!(["mcp"])
        );
    }
}
