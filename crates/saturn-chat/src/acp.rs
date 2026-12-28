use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

use regex::Regex;
use saturn_base::images::ImageStore;
use saturn_base::protocol::{
    ApprovalDecision, ChatAnswers, ChatApproval, ChatItem, ChatOption, ChatQuestion, TASK_STARTED,
    Tone, ToolStatus, ToolTime,
};
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};

use crate::driver::{
    Done, Driver, DriverHooks, DriverOpts, Json, JsonExt, JsonProcess, LatchSet, ProcEvent, Prompt,
    Ready, exit_message, id_text, json_process, latch, now_ms, obj, stringify, truncate, truthy,
    user_item, write,
};
use crate::log::{ChatLog, Items};

const VERSION: &str = "0.1.0";

#[derive(Clone, Debug, PartialEq)]
pub enum CallError {
    /// The agent answered with a JSON-RPC error.
    Rpc {
        code: i64,
        message: String,
    },
    Other(String),
}

impl std::fmt::Display for CallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Rpc { message, .. } | Self::Other(message) => f.write_str(message),
        }
    }
}

fn tool_name(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "read" => "Read",
        "edit" => "Edit",
        "delete" => "Delete",
        "move" => "Move",
        "search" => "Search",
        "execute" => "Shell",
        "think" => "Think",
        "fetch" => "Fetch",
        "switch_mode" => "Mode",
        _ => return None,
    })
}

/// The text of a content block; other kinds show as a placeholder.
pub fn block_text(raw: &Value) -> String {
    let b = obj(raw);
    match b.str("type") {
        "text" => b.str("text").into(),
        "resource_link" => format!(
            "[{}]",
            if b.str("name").is_empty() {
                b.str("uri")
            } else {
                b.str("name")
            }
        ),
        "resource" => match b.obj("resource").str("text") {
            "" => format!("[{}]", b.obj("resource").str("uri")),
            t => t.into(),
        },
        _ if truthy(b.val("type")) => format!("[{}]", b.str("type")),
        _ => String::new(),
    }
}

fn tool_status(v: &Value) -> ToolStatus {
    match v.as_str() {
        Some("completed") => ToolStatus::Done,
        Some("failed") => ToolStatus::Error,
        _ => ToolStatus::Running,
    }
}

/// Merges a tool_call or tool_call_update into the chat item it describes; an update only carries what changed.
pub fn acp_tool(
    u: &Json,
    prev: Option<&ChatItem>,
    cwd: &str,
    store: Option<&ImageStore>,
) -> ChatItem {
    static TASK: LazyLock<Regex> = LazyLock::new(|| Regex::new(TASK_STARTED).unwrap());
    static DELEGATE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)delegate").unwrap());
    let p = match prev {
        Some(ChatItem::Tool {
            name,
            summary,
            detail,
            output,
            status,
            ..
        }) => Some((
            name.as_str(),
            summary.as_str(),
            detail.as_str(),
            output.clone(),
            *status,
        )),
        _ => None,
    };
    let prefix = format!("{cwd}/");
    let rel = |t: &str| t.replace(&prefix, "");
    let content: Option<Vec<&Json>> = u
        .val("content")
        .as_array()
        .map(|a| a.iter().map(obj).collect());
    let content = content.unwrap_or_default();
    let diffs: Vec<String> = content
        .iter()
        .filter(|c| c.str("type") == "diff")
        .map(|c| {
            let before = if c.str("oldText").is_empty() {
                String::new()
            } else {
                format!("--- before\n{}\n+++ after\n", c.str("oldText"))
            };
            format!("{}\n{before}{}", rel(c.str("path")), c.str("newText"))
        })
        .collect();
    let fresh: Vec<String> = content
        .iter()
        .map(|c| c.obj("content"))
        .filter(|b| b.str("type") == "image")
        .filter_map(|b| store?.inline(b.str("mimeType"), b.str("data")))
        .collect();
    let images = match prev {
        Some(ChatItem::Tool { images, .. }) if fresh.is_empty() => images.clone(),
        _ => fresh,
    };
    let texts: Vec<String> = content
        .iter()
        .filter(|c| c.str("type") == "content")
        .filter(|c| images.is_empty() || c.obj("content").str("type") != "image")
        .map(|c| block_text(c.val("content")))
        .collect();
    let raw_out = if !u.has("rawOutput") {
        String::new()
    } else {
        match obj(u.val("rawOutput")).val("output") {
            Value::String(s) => s.clone(),
            _ => stringify(u.val("rawOutput")),
        }
    };
    let output = if !texts.is_empty() {
        Some(texts.join("\n"))
    } else if !raw_out.is_empty() {
        Some(raw_out)
    } else {
        p.as_ref().and_then(|p| p.3.clone())
    };
    let title = match rel(u.str("title")) {
        t if t.is_empty() => p.as_ref().map(|p| p.1.to_string()).unwrap_or_default(),
        t => t,
    };
    let mut name = if u.has("kind") {
        match tool_name(u.str("kind")) {
            Some(n) => n.to_string(),
            None if u.str("name").is_empty() => "Tool".into(),
            None => u.str("name").into(),
        }
    } else {
        p.as_ref()
            .map(|p| p.0.to_string())
            .unwrap_or_else(|| "Tool".into())
    };
    // Agents name MCP tools their own way; the chat card for a task needs to know this one.
    if let Some(o) = output.as_deref().filter(|o| !o.is_empty())
        && TASK.is_match(o)
        && DELEGATE.is_match(&format!(
            "{title} {} {}",
            u.str("name"),
            p.as_ref().map_or("", |p| p.0)
        ))
    {
        name = "saturn.delegate".into();
    }
    let input = if u.has("rawInput") {
        stringify(u.val("rawInput"))
    } else {
        String::new()
    };
    let detail = [diffs.join("\n\n"), input]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    let detail = if detail.is_empty() {
        p.as_ref().map(|p| p.2.to_string()).unwrap_or_default()
    } else {
        detail
    };
    ChatItem::Tool {
        id: u.str("toolCallId").into(),
        name,
        summary: truncate(title.split('\n').next().unwrap_or(""), 200),
        detail,
        output,
        status: if u.has("status") {
            tool_status(u.val("status"))
        } else {
            p.map_or(ToolStatus::Running, |p| p.4)
        },
        images,
        time: ToolTime::default(),
    }
}

fn choose(options: &[Json], decision: ApprovalDecision) -> Option<String> {
    let order: [&str; 2] = match decision {
        ApprovalDecision::Deny => ["reject_once", "reject_always"],
        ApprovalDecision::Always => ["allow_always", "allow_once"],
        ApprovalDecision::Allow => ["allow_once", "allow_always"],
    };
    order.iter().find_map(|kind| {
        options
            .iter()
            .find(|x| x.str("kind") == *kind)
            .map(|o| o.str("optionId").to_string())
    })
}

/// The model choices a session offers: the config option of category model, or the older models list.
fn model_choice(r: &Json) -> (Option<String>, Vec<String>) {
    let opts: Vec<&Json> = r.arr("configOptions").iter().map(obj).collect();
    if let Some(opt) = opts
        .iter()
        .find(|o| o.str("category") == "model")
        .or_else(|| opts.iter().find(|o| o.str("id") == "model"))
    {
        let flat: Vec<&Json> = opt
            .arr("options")
            .iter()
            .map(obj)
            .flat_map(|o| {
                if o.is_arr("options") {
                    o.arr("options").iter().map(obj).collect::<Vec<_>>()
                } else {
                    vec![o]
                }
            })
            .collect();
        return (
            Some(opt.str("id").to_string()),
            flat.iter().map(|o| o.str("value").to_string()).collect(),
        );
    }
    (
        None,
        r.obj("models")
            .arr("availableModels")
            .iter()
            .map(|m| obj(m).str("modelId").to_string())
            .collect(),
    )
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    User,
    Assistant,
    Reasoning,
}

impl Kind {
    fn as_str(self) -> &'static str {
        match self {
            Kind::User => "user",
            Kind::Assistant => "assistant",
            Kind::Reasoning => "reasoning",
        }
    }
}

type Reply = oneshot::Sender<Result<Json, CallError>>;

struct Request {
    rpc: Value,
    options: Vec<Json>,
    /// The requestedSchema of an elicitation/create, which is answered with content rather than an option.
    form: Option<Json>,
}

/// Where opencode puts free text for the choice field `key`.
fn custom_key(key: &str) -> String {
    format!("{key}_custom")
}

/// A form field's choices as (value, label): string enums with or without titles, their array forms, and booleans.
fn field_choices(f: &Json) -> (Vec<(Value, String)>, bool) {
    let titled = |v: &[Value]| -> Vec<(Value, String)> {
        v.iter()
            .map(|o| {
                let o = obj(o);
                let label = match o.str("title") {
                    "" => o.str("const"),
                    t => t,
                };
                (o.val("const").clone(), label.to_string())
            })
            .collect()
    };
    let plain = |v: &[Value], names: &[Value]| -> Vec<(Value, String)> {
        v.iter()
            .enumerate()
            .map(|(i, e)| {
                let label = names
                    .get(i)
                    .and_then(Value::as_str)
                    .or(e.as_str())
                    .unwrap_or("");
                (e.clone(), label.to_string())
            })
            .collect()
    };
    match f.str("type") {
        "boolean" => (
            vec![(json!(true), "Yes".into()), (json!(false), "No".into())],
            false,
        ),
        "array" => {
            let items = f.obj("items");
            let c = if items.is_arr("anyOf") {
                titled(items.arr("anyOf"))
            } else {
                plain(items.arr("enum"), &[])
            };
            (c, true)
        }
        _ if f.is_arr("oneOf") => (titled(f.arr("oneOf")), false),
        _ => (plain(f.arr("enum"), f.arr("enumNames")), false),
    }
}

/// An elicitation form as questions, one per field.
fn form_questions(id: String, message: &str, schema: &Json) -> ChatApproval {
    let fields = schema.obj("properties");
    let questions: Vec<ChatQuestion> = fields
        .iter()
        .filter(|(k, _)| {
            !k.strip_suffix("_custom")
                .is_some_and(|base| fields.contains_key(base))
        })
        .map(|(k, f)| {
            let f = obj(f);
            let (choices, multi) = field_choices(f);
            let lone =
                fields.len() == 1 || (fields.len() == 2 && fields.contains_key(&custom_key(k)));
            let question = [
                f.str("description"),
                if lone { message } else { "" },
                f.str("title"),
                k,
            ]
            .into_iter()
            .find(|s| !s.is_empty())
            .unwrap_or_default();
            ChatQuestion {
                id: k.clone(),
                header: f.str("title").into(),
                question: question.into(),
                other: choices.is_empty() || fields.contains_key(&custom_key(k)),
                options: choices
                    .into_iter()
                    .map(|(_, label)| ChatOption {
                        label,
                        description: String::new(),
                    })
                    .collect(),
                multi,
                // ACP forbids secrets in forms; opencode withholds answers that look like one.
                secret: false,
            }
        })
        .collect();
    ChatApproval {
        id,
        title: message.into(),
        detail: String::new(),
        questions,
    }
}

/// The answers as the form's content: picked labels back to their values, text to numbers where the field wants one.
fn form_content(schema: &Json, answers: &ChatAnswers) -> Json {
    let fields = schema.obj("properties");
    let mut out = Json::new();
    for (k, f) in fields {
        let f = obj(f);
        let Some(given) = answers.get(k).filter(|a| !a.is_empty()) else {
            continue;
        };
        let (choices, multi) = field_choices(f);
        let value_of = |label: &str| {
            choices
                .iter()
                .find(|(_, l)| l == label)
                .map(|(v, _)| v.clone())
        };
        let mut free: Vec<&str> = Vec::new();
        let picked: Vec<Value> = given
            .iter()
            .filter_map(|a| {
                let v = value_of(a);
                if v.is_none() {
                    free.push(a);
                }
                v
            })
            .collect();
        if let Some(text) = free.first().filter(|_| fields.contains_key(&custom_key(k))) {
            out.insert(custom_key(k), json!(text));
        }
        let value = if multi {
            json!(picked)
        } else if let Some(v) = picked.into_iter().next() {
            v
        } else if let Some(text) = free.first().filter(|_| choices.is_empty()) {
            match f.str("type") {
                "integer" => match text.trim().parse::<i64>() {
                    Ok(n) => json!(n),
                    Err(_) => continue,
                },
                "number" => match text.trim().parse::<f64>() {
                    Ok(n) => json!(n),
                    Err(_) => continue,
                },
                _ => json!(text),
            }
        } else {
            continue;
        };
        out.insert(k.clone(), value);
    }
    out
}

struct State {
    pending: HashMap<u64, Reply>,
    requests: HashMap<String, Request>,
    session: String,
    queue: Vec<Prompt>,
    prompting: bool,
    /// From the agent's promptCapabilities; ACP agents only take text unless they say otherwise.
    takes_images: bool,
    /// Where updates go: a scratch log while a session is replayed, so the chat is swapped in whole.
    scratch: Option<ChatLog>,
    open: Option<(Kind, String)>,
    /// An agent sends its whole plan again on each change, so one item per turn is updated.
    plan_id: Option<String>,
    /// Messages sent before the session was open, which a replayed history must not wipe out.
    early: Vec<ChatItem>,
    seq: u64,
}

impl State {
    fn seq(&mut self) -> u64 {
        let n = self.seq;
        self.seq += 1;
        n
    }
}

struct Shared {
    hooks: DriverHooks,
    proc: JsonProcess,
    cwd: String,
    name: String,
    full: bool,
    images: ImageStore,
    state: Mutex<State>,
    next: AtomicU64,
    stopping: AtomicBool,
    running: AtomicBool,
}

/// Talks the Agent Client Protocol (JSON-RPC over stdio), which Antigravity, Gemini CLI, opencode, Vibe and others serve.
/// The agent's session id is the ref; an agent that can load sessions replays the conversation when it is reopened.
pub struct AcpDriver {
    shared: Arc<Shared>,
    ready: Ready,
    done: Done,
}

impl AcpDriver {
    /// Starts the agent; needs a tokio runtime.
    pub fn new(o: DriverOpts, hooks: DriverHooks) -> Self {
        if o.ref_.is_none()
            && let Ok(mut log) = hooks.log.lock()
        {
            let items = if log.ready {
                log.items().to_vec()
            } else {
                Vec::new()
            };
            log.reset(items);
        }
        let (proc, events) = json_process(&o, &o.args);
        let shared = Arc::new(Shared {
            hooks,
            proc,
            cwd: o.cwd.clone(),
            name: o.label.clone().unwrap_or_else(|| o.bin.clone()),
            full: o.access == saturn_base::protocol::Access::Full,
            images: o.images.clone(),
            state: Mutex::new(State {
                pending: HashMap::new(),
                requests: HashMap::new(),
                session: String::new(),
                queue: Vec::new(),
                prompting: false,
                takes_images: false,
                scratch: None,
                open: None,
                plan_id: None,
                early: Vec::new(),
                seq: 0,
            }),
            next: AtomicU64::new(1),
            stopping: AtomicBool::new(false),
            running: AtomicBool::new(true),
        });
        let (ready_set, ready) = latch();
        let (done_set, done) = latch::<()>();
        tokio::spawn(run(shared.clone(), events, done_set));
        let s = shared.clone();
        tokio::spawn(async move {
            let r = s.start(o).await.map_err(|e| e.to_string());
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

/// Runs f on where updates go now: the scratch log during a replay, else the session's log.
fn with_target<R>(
    st: &mut State,
    live: &mut ChatLog,
    f: impl FnOnce(&mut ChatLog, &mut Option<(Kind, String)>, &mut u64) -> R,
) -> R {
    match st.scratch.as_mut() {
        Some(scratch) => f(scratch, &mut st.open, &mut st.seq),
        None => f(live, &mut st.open, &mut st.seq),
    }
}

impl Shared {
    fn request(&self, method: &str, params: Value) -> oneshot::Receiver<Result<Json, CallError>> {
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = oneshot::channel();
        if !self.running.load(Ordering::SeqCst) {
            let _ = tx.send(Err(CallError::Other(format!(
                "{} is not running",
                self.name
            ))));
            return rx;
        }
        if let Ok(mut st) = self.state.lock() {
            st.pending.insert(id, tx);
        }
        write(
            &self.proc,
            &json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }),
        );
        rx
    }

    async fn call(&self, method: &str, params: Value) -> Result<Json, CallError> {
        self.request(method, params)
            .await
            .unwrap_or_else(|_| Err(CallError::Other(format!("{} stopped", self.name))))
    }

    fn log_do(&self, f: impl FnOnce(&mut ChatLog)) {
        if let Ok(mut log) = self.hooks.log.lock() {
            f(&mut log);
        }
    }

    async fn start(self: &Arc<Self>, o: DriverOpts) -> Result<(), CallError> {
        let init = self
            .call(
                "initialize",
                json!({
                    "protocolVersion": 1,
                    "clientCapabilities": { "fs": { "readTextFile": false, "writeTextFile": false }, "terminal": false, "elicitation": { "form": {} } },
                    "clientInfo": { "name": "saturn", "title": "Saturn", "version": VERSION },
                }),
            )
            .await?;
        let caps = init.obj("agentCapabilities");
        let takes = caps.obj("promptCapabilities").val("image") == &Value::Bool(true);
        if let Ok(mut st) = self.state.lock() {
            st.takes_images = takes;
        }
        let methods: Vec<String> = init
            .arr("authMethods")
            .iter()
            .map(|m| obj(m).str("id").to_string())
            .filter(|s| !s.is_empty())
            .collect();
        let mcp_servers: Vec<Value> = o
            .mcp
            .iter()
            .map(|m| json!({ "name": m.name, "command": m.command, "args": m.args, "env": m.env.iter().map(|(name, value)| json!({ "name": name, "value": value })).collect::<Vec<_>>() }))
            .collect();
        let base = json!({ "cwd": o.cwd, "mcpServers": mcp_servers });
        let with_base = |extra: Value| -> Value {
            let mut m: Json = obj(&extra).clone();
            m.extend(obj(&base).clone());
            Value::Object(m)
        };
        let mut signed_in = false;
        static AUTH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)auth").unwrap());
        // Agents that sign in through their own CLI answer "authentication required" until told which of their methods to use.
        let authed = async |method: &str,
                            params: Value,
                            signed_in: &mut bool|
               -> Result<Json, CallError> {
            match self.call(method, params.clone()).await {
                Ok(r) => Ok(r),
                Err(e) => {
                    let retry = match &e {
                        CallError::Rpc { code, message } => {
                            !*signed_in
                                && (*code == -32000 || AUTH.is_match(message))
                                && !methods.is_empty()
                        }
                        CallError::Other(_) => false,
                    };
                    if !retry {
                        return Err(e);
                    }
                    *signed_in = true;
                    if let Err(err) = self
                        .call("authenticate", json!({ "methodId": methods[0] }))
                        .await
                    {
                        return Err(CallError::Other(format!(
                            "{} needs you to sign in: run it once in a terminal and log in ({err})",
                            self.name
                        )));
                    }
                    self.call(method, params).await
                }
            }
        };

        let mut r: Option<Json> = None;
        if let Some(ref_) = o
            .ref_
            .as_ref()
            .filter(|_| caps.val("loadSession") == &Value::Bool(true))
        {
            if let Ok(mut st) = self.state.lock() {
                let mut scratch = ChatLog::detached(
                    &self
                        .hooks
                        .log
                        .lock()
                        .map(|l| l.session_id().to_string())
                        .unwrap_or_default(),
                );
                scratch.reset(Vec::new());
                st.scratch = Some(scratch);
            }
            let res = authed(
                "session/load",
                with_base(json!({ "sessionId": ref_ })),
                &mut signed_in,
            )
            .await;
            if let (Ok(mut st), Ok(mut log)) = (self.state.lock(), self.hooks.log.lock()) {
                let scratch = st.scratch.take();
                st.open = None;
                if res.is_ok() {
                    st.session = ref_.clone();
                    let mut items = scratch.map(|sc| sc.items().to_vec()).unwrap_or_default();
                    items.extend(st.early.iter().cloned());
                    log.reset_history(items);
                }
            }
            match res {
                Ok(v) => r = Some(v),
                Err(e @ CallError::Other(_)) => return Err(e),
                Err(CallError::Rpc { .. }) => {}
            }
        }
        let r = match r {
            Some(r) => r,
            None => {
                let r = authed("session/new", base.clone(), &mut signed_in).await?;
                let session = r.str("sessionId").to_string();
                if session.is_empty() {
                    return Err(CallError::Other(format!(
                        "{} did not start a session",
                        self.name
                    )));
                }
                if let Ok(mut st) = self.state.lock() {
                    st.session = session.clone();
                }
                (self.hooks.ref_)(session);
                if o.ref_.is_some() {
                    let early = self
                        .state
                        .lock()
                        .map(|st| st.early.clone())
                        .unwrap_or_default();
                    self.log_do(|log| {
                        let items = if log.ready { log.items().to_vec() } else { early };
                        log.reset(items);
                        log.notice(&format!("{} could not reopen its earlier conversation, so this goes on in a new one that does not know what came before.", self.name), Tone::Info);
                    });
                }
                r
            }
        };
        if let Ok(mut st) = self.state.lock() {
            st.early.clear();
        }
        if let Some(model) = o.model.as_deref().filter(|m| !m.is_empty()) {
            self.set_model(&r, model).await;
        }
        self.drain();
        Ok(())
    }

    async fn set_model(&self, r: &Json, model: &str) {
        let (config, values) = model_choice(r);
        if !values.iter().any(|v| v == model) {
            if !values.is_empty() {
                self.log_do(|log| log.notice(&format!("{} does not offer {model}, so it uses its default model. It offers: {}.", self.name, values.join(", ")), Tone::Info));
            }
            return;
        }
        let session = self
            .state
            .lock()
            .map(|st| st.session.clone())
            .unwrap_or_default();
        let res = match config {
            Some(c) => {
                self.call(
                    "session/set_config_option",
                    json!({ "sessionId": session, "configId": c, "value": model }),
                )
                .await
            }
            None => {
                self.call(
                    "session/set_model",
                    json!({ "sessionId": session, "modelId": model }),
                )
                .await
            }
        };
        if let Err(e) = res {
            self.log_do(|log| log.notice(&format!("Could not switch to {model}: {e}"), Tone::Info));
        }
    }

    fn on_message(self: &Arc<Self>, m: &Json) {
        if m.has("id") && !m.has("method") {
            let reply = m.val("id").as_f64().and_then(|id| {
                self.state
                    .lock()
                    .ok()
                    .and_then(|mut st| st.pending.remove(&(id as u64)))
            });
            if let Some(p) = reply {
                let r = if truthy(m.val("error")) {
                    let err = m.obj("error");
                    let message = match err.str("message") {
                        "" => format!("{} request failed", self.name),
                        msg => msg.to_string(),
                    };
                    Err(CallError::Rpc {
                        code: err.val("code").as_f64().map_or(0, |c| c as i64),
                        message,
                    })
                } else {
                    Ok(m.obj("result").clone())
                };
                let _ = p.send(r);
            }
            return;
        }
        let params = m.obj("params");
        if m.has("id") {
            return self.on_request(m.val("id").clone(), m.str("method"), params);
        }
        if m.str("method") == "session/update" {
            self.update(params.obj("update"));
        }
    }

    fn chunk(&self, st: &mut State, live: &mut ChatLog, kind: Kind, content: &Value) {
        let b = obj(content);
        if kind == Kind::User && b.str("type") == "image" {
            let Some(img) = self.images.inline(b.str("mimeType"), b.str("data")) else {
                return;
            };
            with_target(st, live, |target, open, seq| {
                let cur = match open {
                    Some((Kind::User, id)) => target.get(id).cloned(),
                    _ => None,
                };
                let (item, id) = match cur {
                    Some(ChatItem::User { id, text, images }) => {
                        let mut all = images.unwrap_or_default();
                        all.push(img);
                        (
                            ChatItem::User {
                                id: id.clone(),
                                text,
                                images: Some(all),
                            },
                            id,
                        )
                    }
                    _ => {
                        let id = format!("acp-user-{}-{}", now_ms(), *seq);
                        *seq += 1;
                        (
                            ChatItem::User {
                                id: id.clone(),
                                text: String::new(),
                                images: Some(vec![img]),
                            },
                            id,
                        )
                    }
                };
                target.upsert(item);
                *open = Some((kind, id));
            });
            return;
        }
        let text = block_text(content);
        if text.is_empty() {
            return;
        }
        with_target(st, live, |target, open, seq| {
            if let Some((k, id)) = open.as_ref()
                && *k == kind
                && target.get(id).is_some()
            {
                target.append(id, &text);
                return;
            }
            let id = format!("acp-{}-{}-{}", kind.as_str(), now_ms(), *seq);
            *seq += 1;
            target.upsert(match kind {
                Kind::User => ChatItem::User {
                    id: id.clone(),
                    text,
                    images: None,
                },
                Kind::Assistant => ChatItem::Assistant {
                    id: id.clone(),
                    text,
                },
                Kind::Reasoning => ChatItem::Reasoning {
                    id: id.clone(),
                    text,
                },
            });
            *open = Some((kind, id));
        });
    }

    fn update(&self, u: &Json) {
        let Ok(mut st) = self.state.lock() else {
            return;
        };
        let Ok(mut live) = self.hooks.log.lock() else {
            return;
        };
        match u.str("sessionUpdate") {
            // Some agents echo the prompt back; the chat already shows what was sent, so only a replay adds user messages.
            "user_message_chunk" => {
                if st.scratch.is_some() {
                    self.chunk(&mut st, &mut live, Kind::User, u.val("content"));
                }
            }
            "agent_message_chunk" => {
                self.chunk(&mut st, &mut live, Kind::Assistant, u.val("content"))
            }
            "agent_thought_chunk" => {
                self.chunk(&mut st, &mut live, Kind::Reasoning, u.val("content"))
            }
            "tool_call" | "tool_call_update" => {
                let id = u.str("toolCallId");
                if id.is_empty() {
                    return;
                }
                st.open = None;
                with_target(&mut st, &mut live, |target, _, _| {
                    let item = acp_tool(u, target.get(id), &self.cwd, Some(&self.images));
                    target.upsert(item);
                });
            }
            "plan" => {
                let text = u
                    .arr("entries")
                    .iter()
                    .map(|e| {
                        let mark = match obj(e).str("status") {
                            "completed" => "x",
                            "in_progress" => "~",
                            _ => " ",
                        };
                        format!("- [{mark}] {}", obj(e).str("content"))
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                if st.plan_id.is_none() {
                    let n = st.seq();
                    st.plan_id = Some(format!("acp-plan-{n}"));
                }
                let id = st.plan_id.clone().unwrap_or_default();
                with_target(&mut st, &mut live, |target, _, _| {
                    target.upsert(ChatItem::Reasoning {
                        id,
                        text: format!("Plan\n\n{text}"),
                    })
                });
            }
            _ => {}
        }
    }

    fn on_request(self: &Arc<Self>, rpc: Value, method: &str, params: &Json) {
        if method == "elicitation/create" && params.str("mode") == "form" {
            let id = id_text(&rpc);
            let schema = params.obj("requestedSchema").clone();
            let ask = form_questions(id.clone(), params.str("message"), &schema);
            if let Ok(mut st) = self.state.lock() {
                st.requests.insert(
                    id,
                    Request {
                        rpc,
                        options: Vec::new(),
                        form: Some(schema),
                    },
                );
            }
            self.log_do(|log| log.ask(ask));
            return;
        }
        if method == "elicitation/create" {
            write(
                &self.proc,
                &json!({ "jsonrpc": "2.0", "id": rpc, "error": { "code": -32602, "message": "Saturn only takes form elicitations" } }),
            );
            return;
        }
        if method != "session/request_permission" {
            write(
                &self.proc,
                &json!({ "jsonrpc": "2.0", "id": rpc, "error": { "code": -32601, "message": format!("Saturn does not handle {method}") } }),
            );
            return;
        }
        let options: Vec<Json> = params
            .arr("options")
            .iter()
            .map(|o| obj(o).clone())
            .collect();
        let call = params.obj("toolCall");
        let call_id = call.str("toolCallId");
        let id = id_text(&rpc);
        let tool = {
            let Ok(mut st) = self.state.lock() else {
                return;
            };
            let Ok(mut live) = self.hooks.log.lock() else {
                return;
            };
            let tool = with_target(&mut st, &mut live, |target, _, _| {
                if call_id.is_empty() {
                    return None;
                }
                let item = acp_tool(call, target.get(call_id), &self.cwd, Some(&self.images));
                target.upsert(item);
                target.get(call_id).cloned()
            });
            st.requests.insert(
                id.clone(),
                Request {
                    rpc,
                    options,
                    form: None,
                },
            );
            tool
        };
        if self.full {
            return self.answer(&id, ApprovalDecision::Always);
        }
        let (title, detail) = match tool {
            Some(ChatItem::Tool {
                name,
                summary,
                detail,
                ..
            }) => (format!("{name}: {summary}"), detail),
            _ => ("Use a tool".to_string(), String::new()),
        };
        self.log_do(|log| {
            log.ask(ChatApproval {
                id,
                title,
                detail,
                ..Default::default()
            })
        });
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
            let _ = p.send(Err(CallError::Other(format!("{} stopped", self.name))));
        }
        let stopping = self.stopping.load(Ordering::SeqCst);
        if !stopping {
            self.log_do(|log| log.set_busy(false));
        }
        (self.hooks.exit)(exit_message(&self.name, stopping, code, stderr));
    }

    /// One prompt runs at a time; messages sent meanwhile wait their turn.
    fn drain(self: &Arc<Self>) {
        loop {
            let Ok(mut st) = self.state.lock() else {
                return;
            };
            if st.prompting || st.session.is_empty() || st.queue.is_empty() {
                return;
            }
            let p = st.queue.remove(0);
            let mut prompt: Vec<Value> = Vec::new();
            if !p.text.is_empty() {
                prompt.push(json!({ "type": "text", "text": p.text }));
            }
            let mut failed: Option<String> = None;
            if !p.images.is_empty() && !st.takes_images {
                failed = Some(format!(
                    "{} does not take images, so that message was not sent. Send it again without the image.",
                    self.name
                ));
            } else {
                for i in &p.images {
                    match self.images.read(&i.id) {
                        Ok(img) => prompt.push(
                            json!({ "type": "image", "mimeType": i.media_type, "data": img.data }),
                        ),
                        Err(e) => {
                            failed = Some(e.to_string());
                            break;
                        }
                    }
                }
            }
            if let Some(why) = failed {
                let more = !st.queue.is_empty();
                drop(st);
                self.log_do(|log| {
                    log.notice(&why, Tone::Error);
                    if !more {
                        log.set_busy(false);
                    }
                });
                if more {
                    continue;
                }
                return;
            }
            st.prompting = true;
            st.open = None;
            st.plan_id = None;
            let session = st.session.clone();
            drop(st);
            self.log_do(|log| log.set_busy(true));
            let rx = self.request(
                "session/prompt",
                json!({ "sessionId": session, "prompt": prompt }),
            );
            let s = self.clone();
            tokio::spawn(async move {
                let res = rx
                    .await
                    .unwrap_or_else(|_| Err(CallError::Other(format!("{} stopped", s.name))));
                match res {
                    Ok(r) => match r.str("stopReason") {
                        "refusal" => s.log_do(|log| {
                            log.notice(&format!("{} refused to go on.", s.name), Tone::Error)
                        }),
                        why @ ("max_tokens" | "max_turn_requests") => s.log_do(|log| {
                            log.notice(
                                &format!("{} stopped: {}.", s.name, why.replace('_', " ")),
                                Tone::Info,
                            )
                        }),
                        _ => {}
                    },
                    Err(e) => {
                        if s.running.load(Ordering::SeqCst) {
                            s.log_do(|log| log.notice(&e.to_string(), Tone::Error));
                        }
                    }
                }
                let more = match s.state.lock() {
                    Ok(mut st) => {
                        st.prompting = false;
                        st.open = None;
                        st.requests.clear();
                        !st.queue.is_empty()
                    }
                    Err(_) => return,
                };
                if more {
                    s.drain();
                } else if s.running.load(Ordering::SeqCst) {
                    s.log_do(|log| log.set_busy(false));
                }
            });
            return;
        }
    }

    fn answer(&self, id: &str, decision: ApprovalDecision) {
        let Some(req) = self
            .state
            .lock()
            .ok()
            .and_then(|mut st| st.requests.remove(id))
        else {
            return;
        };
        if req.form.is_some() {
            write(
                &self.proc,
                &json!({ "jsonrpc": "2.0", "id": req.rpc, "result": { "action": "decline" } }),
            );
            return self.log_do(|log| log.answered(id));
        }
        let outcome = match choose(&req.options, decision) {
            Some(option) => json!({ "outcome": "selected", "optionId": option }),
            None => json!({ "outcome": "cancelled" }),
        };
        write(
            &self.proc,
            &json!({ "jsonrpc": "2.0", "id": req.rpc, "result": { "outcome": outcome } }),
        );
        self.log_do(|log| log.answered(id));
    }
}

impl Driver for AcpDriver {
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
        let item = user_item(&format!("local-{}-{}", now_ms(), st.seq()), &p);
        if st.session.is_empty() {
            st.early.push(item.clone());
        }
        st.queue.push(p);
        drop(st);
        s.log_do(|log| {
            log.upsert(item);
            log.set_busy(true);
        });
        s.drain();
        Ok(())
    }

    fn interrupt(&self) {
        let s = &self.shared;
        let (requests, session) = match s.state.lock() {
            Ok(mut st) => {
                st.queue.clear();
                (st.requests.drain().collect::<Vec<_>>(), st.session.clone())
            }
            Err(_) => return,
        };
        for (id, req) in requests {
            let result = if req.form.is_some() {
                json!({ "action": "cancel" })
            } else {
                json!({ "outcome": { "outcome": "cancelled" } })
            };
            write(
                &s.proc,
                &json!({ "jsonrpc": "2.0", "id": req.rpc, "result": result }),
            );
            s.log_do(|log| log.answered(&id));
        }
        if !session.is_empty() {
            write(
                &s.proc,
                &json!({ "jsonrpc": "2.0", "method": "session/cancel", "params": { "sessionId": session } }),
            );
        }
    }

    fn approve(&self, id: &str, decision: ApprovalDecision) {
        self.shared.answer(id, decision);
    }

    fn answer(&self, id: &str, answers: ChatAnswers) {
        let s = &self.shared;
        let Some(req) = s.state.lock().ok().and_then(|mut st| {
            st.requests
                .get(id)
                .is_some_and(|r| r.form.is_some())
                .then(|| st.requests.remove(id))
                .flatten()
        }) else {
            return s.answer(id, ApprovalDecision::Deny);
        };
        let content = form_content(req.form.as_ref().unwrap_or(&Json::new()), &answers);
        write(
            &s.proc,
            &json!({ "jsonrpc": "2.0", "id": req.rpc, "result": { "action": "accept", "content": content } }),
        );
        s.log_do(|log| log.answered(id));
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

    fn m(v: Value) -> Json {
        v.as_object().cloned().unwrap_or_default()
    }

    #[test]
    fn elicitation_forms_are_asked_as_questions_and_answered_as_content() {
        let schema = m(json!({ "type": "object", "properties": {
            "strategy": { "type": "string", "title": "Strategy", "oneOf": [{ "const": "safe", "title": "Conservative" }, { "const": "fast", "title": "Aggressive" }] },
            "strategy_custom": { "type": "string" },
            "langs": { "type": "array", "items": { "enum": ["rust", "ts"] } },
            "retries": { "type": "integer", "description": "How many retries?" },
            "push": { "type": "boolean", "title": "Push?" },
        } }));
        let a = form_questions("e1".into(), "Pick a plan", &schema);
        assert_eq!(a.title, "Pick a plan");
        let ids: Vec<&str> = a.questions.iter().map(|q| q.id.as_str()).collect();
        assert_eq!(ids, ["strategy", "langs", "retries", "push"]);
        let q = |id: &str| a.questions.iter().find(|q| q.id == id).unwrap();
        assert!(q("strategy").other && !q("strategy").multi);
        assert_eq!(q("strategy").options[1].label, "Aggressive");
        assert!(q("langs").multi && !q("langs").other);
        assert!(q("retries").other && q("retries").options.is_empty());
        assert_eq!(q("push").options.len(), 2);
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let picked = ChatAnswers::from([
            ("strategy".into(), s(&["Aggressive"])),
            ("langs".into(), s(&["rust", "ts"])),
            ("retries".into(), s(&["3"])),
            ("push".into(), s(&["No"])),
        ]);
        assert_eq!(
            Value::Object(form_content(&schema, &picked)),
            json!({ "strategy": "fast", "langs": ["rust", "ts"], "retries": 3, "push": false })
        );
        let typed = ChatAnswers::from([("strategy".into(), s(&["something gentler"]))]);
        assert_eq!(
            Value::Object(form_content(&schema, &typed)),
            json!({ "strategy_custom": "something gentler" })
        );
    }

    #[test]
    fn merges_tool_call_updates_and_recognizes_a_delegated_task() {
        let first = acp_tool(
            &m(
                json!({ "toolCallId": "c1", "title": "Edit /r/src/a.ts", "kind": "edit", "status": "pending", "content": [{ "type": "diff", "path": "/r/src/a.ts", "oldText": "a", "newText": "b" }] }),
            ),
            None,
            "/r",
            None,
        );
        let ChatItem::Tool {
            name,
            summary,
            status,
            output,
            detail,
            ..
        } = &first
        else {
            panic!("not a tool")
        };
        assert_eq!(
            (name.as_str(), summary.as_str(), *status, output.as_deref()),
            ("Edit", "Edit src/a.ts", ToolStatus::Running, None)
        );
        assert!(detail.contains("src/a.ts\n--- before\na\n+++ after\nb"));
        let done = acp_tool(
            &m(
                json!({ "toolCallId": "c1", "status": "completed", "rawOutput": { "output": "ok" } }),
            ),
            Some(&first),
            "/r",
            None,
        );
        assert!(
            matches!(&done, ChatItem::Tool { name, summary, status: ToolStatus::Done, output: Some(o), .. } if name == "Edit" && summary == "Edit src/a.ts" && o == "ok")
        );

        let task = acp_tool(
            &m(
                json!({ "toolCallId": "c2", "title": "delegate (saturn MCP Server)", "kind": "other", "status": "completed", "content": [{ "type": "content", "content": { "type": "text", "text": "Started task Ab_12 with codex." } }] }),
            ),
            None,
            "/r",
            None,
        );
        assert!(
            matches!(&task, ChatItem::Tool { name, output: Some(o), .. } if name == "saturn.delegate" && o == "Started task Ab_12 with codex.")
        );
    }

    #[test]
    fn reads_blocks_and_model_choices() {
        assert_eq!(
            block_text(&json!({ "type": "resource_link", "uri": "file:///a" })),
            "[file:///a]"
        );
        assert_eq!(block_text(&json!({ "type": "audio" })), "[audio]");
        assert_eq!(block_text(&json!({})), "");
        let r = m(
            json!({ "configOptions": [{ "id": "model", "category": "model", "options": [{ "value": "m1" }, { "group": "g", "options": [{ "value": "m2" }] }] }] }),
        );
        assert_eq!(
            model_choice(&r),
            (Some("model".into()), vec!["m1".into(), "m2".into()])
        );
        let r = m(json!({ "models": { "availableModels": [{ "modelId": "x" }] } }));
        assert_eq!(model_choice(&r), (None, vec!["x".into()]));
        let opts = vec![
            m(json!({ "optionId": "y", "kind": "allow_once" })),
            m(json!({ "optionId": "n", "kind": "reject_once" })),
        ];
        assert_eq!(
            choose(&opts, ApprovalDecision::Always).as_deref(),
            Some("y")
        );
        assert_eq!(choose(&opts, ApprovalDecision::Deny).as_deref(), Some("n"));
    }
}
