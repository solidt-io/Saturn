use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use saturn_base::env::inherited_env;
use saturn_base::images::{ImageStore, StoredImage};
use saturn_base::protocol::{
    Access, ApprovalDecision, ChatAnswers, ChatDriver, ChatItem, ChatOption, Effort, TokenUse,
};
use serde_json::{Map, Value};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::{mpsc, watch};

use crate::log::SharedLog;

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct McpServer {
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
}

/// How to start the agent for a session, as the daemon knows it; the hub adds the ref and the image store.
#[derive(Clone, Debug, Default)]
pub struct AgentOpts {
    pub provider: Option<Arc<crate::provider::Provider>>,
    pub plan: bool,
    pub suggestions: bool,
    pub bin: String,
    /// Arguments after bin, for drivers whose command is configured whole.
    pub args: Vec<String>,
    /// The agent's name, for messages.
    pub label: Option<String>,
    pub cwd: String,
    pub model: Option<String>,
    pub effort: Option<Effort>,
    pub access: Access,
    pub env: BTreeMap<String, String>,
    /// An MCP server the agent gets for this session only, with its tools allowed without asking.
    pub mcp: Option<McpServer>,
}

impl AgentOpts {
    pub fn into_driver(self, ref_: Option<String>, images: ImageStore) -> DriverOpts {
        DriverOpts {
            plan: self.plan,
            suggestions: self.suggestions,
            bin: self.bin,
            args: self.args,
            label: self.label,
            cwd: self.cwd,
            model: self.model,
            effort: self.effort,
            ref_,
            access: self.access,
            env: self.env,
            mcp: self.mcp,
            images,
        }
    }
}

#[derive(Clone, Debug)]
pub struct DriverOpts {
    pub plan: bool,
    pub suggestions: bool,
    pub bin: String,
    /// Arguments after bin, for drivers whose command is configured whole.
    pub args: Vec<String>,
    /// The agent's name, for messages.
    pub label: Option<String>,
    pub cwd: String,
    pub model: Option<String>,
    pub effort: Option<Effort>,
    /// The agent's session or thread id; None starts a new one.
    pub ref_: Option<String>,
    pub access: Access,
    pub env: BTreeMap<String, String>,
    /// An MCP server the agent gets for this session only, with its tools allowed without asking.
    pub mcp: Option<McpServer>,
    /// Where images in messages are kept, both those sent and those found in the agent's history.
    pub images: ImageStore,
}

pub fn effort_args(driver: Option<ChatDriver>, effort: Option<Effort>) -> Vec<String> {
    match (driver, effort.filter(|e| *e != Effort::Default)) {
        (Some(ChatDriver::Claude), Some(e)) => vec!["--effort".into(), e.as_str().into()],
        (Some(ChatDriver::Pi), Some(e)) => crate::pi::pi_thinking(Some(e))
            .map(|l| vec!["--thinking".into(), l.into()])
            .unwrap_or_default(),
        (Some(ChatDriver::Codex), Some(e)) => {
            vec![
                "-c".into(),
                format!("model_reasoning_effort={:?}", e.as_str()),
            ]
        }
        _ => vec![],
    }
}

#[derive(Clone, Debug, Default)]
pub struct Prompt {
    pub plan: bool,
    pub text: String,
    pub images: Vec<StoredImage>,
}

impl From<&str> for Prompt {
    fn from(text: &str) -> Self {
        Prompt {
            plan: false,
            text: text.into(),
            images: Vec::new(),
        }
    }
}

impl From<String> for Prompt {
    fn from(text: String) -> Self {
        Prompt {
            plan: false,
            text,
            images: Vec::new(),
        }
    }
}

/// The chat item for a message as sent, before the agent confirms it.
pub fn user_item(id: &str, p: &Prompt) -> ChatItem {
    let images = (!p.images.is_empty()).then(|| p.images.iter().map(|i| i.id.clone()).collect());
    ChatItem::User {
        id: id.into(),
        text: p.text.clone(),
        images,
    }
}

/// "claude-opus-5-5" reads as "Opus 5.5", "claude-haiku-4-5-20251001" as "Haiku 4.5"; other ids are kept as they are.
pub fn model_name(id: &str) -> String {
    static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)^claude-([a-z]+)((?:-\d{1,2})+)(?:-\d{8})?(\[1m\])?$").unwrap()
    });
    let Some(m) = RE.captures(id) else {
        return id.to_string();
    };
    let family = &m[1];
    let version = m[2][1..].split('-').collect::<Vec<_>>().join(".");
    let wide = if m.get(3).is_some() { " (1M)" } else { "" };
    format!(
        "{}{} {version}{wide}",
        family[..1].to_uppercase(),
        &family[1..]
    )
}

pub fn model_label(model: &str, effort: &str) -> String {
    let mut parts = Vec::new();
    if !model.is_empty() {
        parts.push(model_name(model));
    }
    if !effort.is_empty() {
        parts.push(format!("{effort} effort"));
    }
    parts.join(" · ")
}

#[derive(Clone)]
pub struct DriverHooks {
    pub log: SharedLog,
    /// The agent assigned or confirmed its session id.
    pub ref_: Arc<dyn Fn(String) + Send + Sync>,
    /// The agent said which model and effort it runs, as text to show.
    pub model: Arc<dyn Fn(String) + Send + Sync>,
    /// The process ended; the error is set when it did not end because Saturn stopped it.
    pub exit: Arc<dyn Fn(Option<String>) + Send + Sync>,
    /// Tokens the agent used since it last reported, one entry per model.
    pub usage: Arc<dyn Fn(Vec<TokenUse>) + Send + Sync>,
}

/// A value that is set once and can be awaited by any number of waiters, like a settled promise.
#[derive(Clone)]
pub struct Latch<T: Clone>(watch::Receiver<Option<T>>);

pub struct LatchSet<T: Clone>(watch::Sender<Option<T>>);

pub fn latch<T: Clone>() -> (LatchSet<T>, Latch<T>) {
    let (tx, rx) = watch::channel(None);
    (LatchSet(tx), Latch(rx))
}

impl<T: Clone> LatchSet<T> {
    /// Only the first value counts.
    pub fn set(&self, v: T) {
        self.0.send_if_modified(|cur| {
            if cur.is_some() {
                return false;
            }
            *cur = Some(v);
            true
        });
    }
}

impl<T: Clone> Latch<T> {
    /// The value, or None when it can no longer be set.
    pub async fn wait(&self) -> Option<T> {
        let mut rx = self.0.clone();
        loop {
            if let Some(v) = rx.borrow_and_update().clone() {
                return Some(v);
            }
            if rx.changed().await.is_err() {
                return rx.borrow().clone();
            }
        }
    }

    pub fn get(&self) -> Option<T> {
        self.0.borrow().clone()
    }
}

/// Settles once history is loaded and the agent accepts messages; Err carries the message to show.
pub type Ready = Latch<Result<(), String>>;
/// Settles when the process has exited.
pub type Done = Latch<()>;

pub trait Driver: Send + Sync {
    fn provider_revision(&self) -> Option<&str> { None }
    fn reusable(&self) -> bool { true }
    fn ready(&self) -> Ready;
    fn done(&self) -> Done;
    fn send(&self, p: Prompt) -> anyhow::Result<()>;
    fn compact(&self) -> anyhow::Result<()> {
        anyhow::bail!("This driver does not support manual compaction")
    }
    fn interrupt(&self);
    fn approve(&self, id: &str, decision: ApprovalDecision);
    /// Answers the questions of an approval; a driver that never asks any just declines.
    fn answer(&self, id: &str, _answers: ChatAnswers) {
        self.approve(id, ApprovalDecision::Deny);
    }
    fn stop(&self);
    fn alive(&self) -> bool;
    fn pid(&self) -> Option<u32> {
        None
    }
}

pub type Json = Map<String, Value>;

static EMPTY: LazyLock<Json> = LazyLock::new(Map::new);
static NULL: Value = Value::Null;

pub fn obj(v: &Value) -> &Json {
    v.as_object().unwrap_or(&EMPTY)
}

fn count(v: &Value) -> u64 {
    v.as_f64().map(|n| n.max(0.0) as u64).unwrap_or(0)
}

/// Claude's model_usage_since_last_result: what each model used since the previous result.
pub fn claude_usage(m: &Json) -> Vec<TokenUse> {
    m.iter()
        .map(|(model, u)| {
            let u = obj(u);
            TokenUse {
                model: (!model.is_empty()).then(|| model.clone()),
                input: count(u.val("inputTokens")),
                output: count(u.val("outputTokens")),
                cache_read: count(u.val("cacheReadInputTokens")),
                cache_write: count(u.val("cacheCreationInputTokens")),
                cost: u.val("costUSD").as_f64(),
            }
        })
        .filter(|t| t.input + t.output + t.cache_read + t.cache_write > 0)
        .collect()
}

/// Codex's last token usage, from one model request. Its input count includes the cached parts.
pub fn codex_usage(u: &Json) -> Option<TokenUse> {
    let (read, write) = (
        count(u.val("cachedInputTokens")),
        count(u.val("cacheWriteInputTokens")),
    );
    let t = TokenUse {
        model: None,
        input: count(u.val("inputTokens")).saturating_sub(read + write),
        output: count(u.val("outputTokens")),
        cache_read: read,
        cache_write: write,
        cost: None,
    };
    (t.input + t.output + t.cache_read + t.cache_write > 0).then_some(t)
}

pub fn str_(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}

/// Reads fields of agent messages the way the TS port did with obj()/str(): missing or mistyped is empty.
pub trait JsonExt {
    fn val(&self, k: &str) -> &Value;
    fn str(&self, k: &str) -> &str {
        str_(self.val(k))
    }
    fn obj(&self, k: &str) -> &Json {
        obj(self.val(k))
    }
    fn arr(&self, k: &str) -> &[Value] {
        self.val(k).as_array().map(|a| a.as_slice()).unwrap_or(&[])
    }
    fn is_arr(&self, k: &str) -> bool {
        self.val(k).is_array()
    }
    fn has(&self, k: &str) -> bool;
}

impl JsonExt for Json {
    fn val(&self, k: &str) -> &Value {
        self.get(k).unwrap_or(&NULL)
    }
    fn has(&self, k: &str) -> bool {
        self.contains_key(k)
    }
}

/// JavaScript truthiness, for fields the agents send as flags of any type.
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

/// String(v) for values agents send where text is expected.
pub fn js_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "null".into(),
        Value::Object(_) => "[object Object]".into(),
        Value::Array(a) => a
            .iter()
            .map(|x| {
                if x.is_null() {
                    String::new()
                } else {
                    js_string(x)
                }
            })
            .collect::<Vec<_>>()
            .join(","),
        other => other.to_string(),
    }
}

/// Whether a question wants a password, token or key; agents seldom say so themselves.
pub fn asks_secret(text: &str) -> bool {
    static RE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"(?i)\b(passwords?|passphrase|passcode|passwd|adgangskode\w*|kodeord\w*|api[ _-]?(key|nøgle)|access[ _-]?token|token|secrets?|private[ _-]?key|credentials?)\b").unwrap()
    });
    RE.is_match(text)
}

/// The { label, description } options of a question, as both Claude and Codex send them.
pub fn chat_options(v: &[Value]) -> Vec<ChatOption> {
    v.iter()
        .map(|o| {
            let o = obj(o);
            ChatOption {
                label: o.str("label").into(),
                description: o.str("description").into(),
            }
        })
        .filter(|o| !o.label.is_empty())
        .collect()
}

/// JSON.stringify(v, null, 2), and strings as they are.
pub fn stringify(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        other => serde_json::to_string_pretty(other).unwrap_or_default(),
    }
}

/// The text of a JSON-RPC id as an approval id.
pub fn id_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

pub fn truncate(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

pub enum ProcEvent {
    Message(Json),
    /// The last event; code is None when the process was killed by a signal or did not start.
    Exit {
        code: Option<i32>,
        stderr: String,
    },
}

enum Input {
    Line(String),
    End,
}

/// A JSON-lines child process. Writes go through a channel, so they never block and keep their order.
pub struct JsonProcess {
    tx: mpsc::UnboundedSender<Input>,
    pid: Option<u32>,
    exited: Arc<AtomicBool>,
}

const STDERR_KEEP: usize = 4000;

fn keep_tail(s: &mut String) {
    let n = s.chars().count();
    if n > STDERR_KEEP {
        *s = s.chars().skip(n - STDERR_KEEP).collect();
    }
}

/// Spawns a JSON-lines child process and keeps the end of its stderr for error messages.
pub fn json_process(
    o: &DriverOpts,
    args: &[String],
) -> (JsonProcess, mpsc::UnboundedReceiver<ProcEvent>) {
    let (events, rx) = mpsc::unbounded_channel();
    let (tx, mut input) = mpsc::unbounded_channel::<Input>();
    let exited = Arc::new(AtomicBool::new(false));
    let mut cmd = Command::new(&o.bin);
    cmd.args(args)
        .current_dir(&o.cwd)
        .env_clear()
        .envs(inherited_env())
        .envs(&o.env)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            exited.store(true, Ordering::SeqCst);
            let _ = events.send(ProcEvent::Exit {
                code: None,
                stderr: format!("spawn {}: {e}", o.bin),
            });
            return (
                JsonProcess {
                    tx,
                    pid: None,
                    exited,
                },
                rx,
            );
        }
    };
    let pid = child.id();
    let stdin = child.stdin.take();
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    tokio::spawn(async move {
        let Some(mut stdin) = stdin else { return };
        while let Some(m) = input.recv().await {
            match m {
                Input::Line(l) => {
                    if stdin.write_all(l.as_bytes()).await.is_err() || stdin.flush().await.is_err()
                    {
                        break;
                    }
                }
                Input::End => break,
            }
        }
    });

    let err_buf = Arc::new(Mutex::new(String::new()));
    let err_task = {
        let buf = err_buf.clone();
        tokio::spawn(async move {
            let Some(mut stderr) = stderr else { return };
            let mut chunk = [0u8; 4096];
            while let Ok(n) = stderr.read(&mut chunk).await {
                if n == 0 {
                    break;
                }
                if let Ok(mut b) = buf.lock() {
                    b.push_str(&String::from_utf8_lossy(&chunk[..n]));
                    keep_tail(&mut b);
                }
            }
        })
    };

    let out_task = {
        let events = events.clone();
        tokio::spawn(async move {
            let Some(stdout) = stdout else { return };
            let mut r = BufReader::new(stdout);
            let mut line = Vec::new();
            loop {
                line.clear();
                match r.read_until(b'\n', &mut line).await {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
                let text = String::from_utf8_lossy(&line);
                if text.trim().is_empty() {
                    continue;
                }
                if let Ok(v) = serde_json::from_str::<Value>(text.trim_end_matches(['\n', '\r'])) {
                    let _ = events.send(ProcEvent::Message(match v {
                        Value::Object(m) => m,
                        _ => Map::new(),
                    }));
                }
            }
        })
    };

    let done = exited.clone();
    tokio::spawn(async move {
        let status = child.wait().await;
        done.store(true, Ordering::SeqCst);
        // Lines written just before exit still count; a grandchild holding the pipe open must not hold up the exit.
        for mut t in [out_task, err_task] {
            if tokio::time::timeout(Duration::from_secs(1), &mut t)
                .await
                .is_err()
            {
                t.abort();
            }
        }
        let mut stderr = err_buf.lock().map(|b| b.clone()).unwrap_or_default();
        let code = match status {
            Ok(s) => s.code(),
            Err(e) => {
                stderr.push('\n');
                stderr.push_str(&e.to_string());
                None
            }
        };
        let _ = events.send(ProcEvent::Exit {
            code,
            stderr: stderr.trim().to_string(),
        });
    });

    (JsonProcess { tx, pid, exited }, rx)
}

impl JsonProcess {
    pub fn write(&self, m: &Value) {
        if self.exited.load(Ordering::SeqCst) {
            return;
        }
        let _ = self.tx.send(Input::Line(format!("{m}\n")));
    }

    /// Closes the child's stdin.
    pub fn end(&self) {
        let _ = self.tx.send(Input::End);
    }

    pub fn kill(&self) {
        if self.exited.load(Ordering::SeqCst) {
            return;
        }
        if let Some(pid) = self.pid.and_then(|p| i32::try_from(p).ok()) {
            // SAFETY: kill(2) on our own child's pid, which is not reaped yet.
            unsafe {
                libc::kill(pid, libc::SIGTERM);
            }
        }
    }

    pub fn pid(&self) -> Option<u32> {
        self.pid
    }
}

pub fn write(p: &JsonProcess, m: &Value) {
    p.write(m);
}

pub fn last_line(text: &str) -> String {
    let lines: Vec<&str> = text.split('\n').filter(|l| !l.trim().is_empty()).collect();
    let tail = &lines[lines.len().saturating_sub(3)..];
    truncate(&tail.join(" "), 400)
}

/// "<name> stopped with code N: <stderr>", or None when Saturn stopped it or it ended cleanly.
pub fn exit_message(name: &str, stopping: bool, code: Option<i32>, stderr: &str) -> Option<String> {
    if stopping || code == Some(0) {
        return None;
    }
    let code = code.map(|c| format!(" with code {c}")).unwrap_or_default();
    let why = if stderr.is_empty() {
        String::new()
    } else {
        format!(": {}", last_line(stderr))
    };
    Some(format!("{name} stopped{code}{why}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn questions_for_keys_and_passwords_are_secret() {
        assert!(asks_secret("What is your GitHub token?"));
        assert!(asks_secret("Paste the API key for Stripe"));
        assert!(asks_secret("Hvad er adgangskoden?"));
        assert!(!asks_secret("Which color do you like?"));
        assert!(!asks_secret("How many tokens should the budget allow?"));
    }

    #[test]
    fn token_use_is_read_from_claude_and_codex() {
        let c = serde_json::json!({
            "claude-opus-4-7": { "inputTokens": 12, "outputTokens": 300, "cacheReadInputTokens": 9000, "cacheCreationInputTokens": 400, "costUSD": 0.0712 },
            "claude-haiku-4-5": { "inputTokens": 0, "outputTokens": 0, "costUSD": 0 }
        });
        let u = claude_usage(obj(&c));
        assert_eq!(u.len(), 1);
        assert_eq!(u[0].model.as_deref(), Some("claude-opus-4-7"));
        assert_eq!(
            (u[0].input, u[0].output, u[0].cache_read, u[0].cache_write),
            (12, 300, 9000, 400)
        );
        assert_eq!(u[0].cost, Some(0.0712));

        let x = serde_json::json!({ "totalTokens": 1300, "inputTokens": 1000, "cachedInputTokens": 800, "outputTokens": 300 });
        let u = codex_usage(obj(&x)).unwrap();
        assert_eq!(
            (u.input, u.cache_read, u.output, u.cost),
            (200, 800, 300, None)
        );
        assert!(codex_usage(obj(&serde_json::json!({}))).is_none());
    }

    #[test]
    fn last_lines() {
        assert_eq!(last_line("a\n\nb\nc\n  \nd\n"), "b c d");
        assert_eq!(
            exit_message("claude", false, Some(2), "boom"),
            Some("claude stopped with code 2: boom".into())
        );
        assert_eq!(
            exit_message("claude", false, None, ""),
            Some("claude stopped".into())
        );
        assert_eq!(exit_message("claude", true, Some(2), "x"), None);
    }

    #[tokio::test]
    async fn latch_settles_once() {
        let (set, l) = latch::<i32>();
        let w = l.clone();
        let h = tokio::spawn(async move { w.wait().await });
        set.set(1);
        set.set(2);
        assert_eq!(h.await.ok().flatten(), Some(1));
        assert_eq!(l.get(), Some(1));
    }

    #[test]
    fn names_models_the_way_people_say_them() {
        assert_eq!(
            model_label("claude-opus-5-5", "medium"),
            "Opus 5.5 · medium effort"
        );
        assert_eq!(model_name("claude-haiku-4-5-20251001"), "Haiku 4.5");
        assert_eq!(model_name("claude-sonnet-5"), "Sonnet 5");
        assert_eq!(model_name("claude-opus-5-5[1m]"), "Opus 5.5 (1M)");
        assert_eq!(model_label("gpt-6.2-sol", ""), "gpt-6.2-sol");
    }
}
