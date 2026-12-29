//! The wire types shared with the desktop UI. Field names and nullability match packages/protocol/src/index.ts,
//! which the UI still compiles against, so a change here needs the same change there.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub const PROTOCOL_VERSION: u32 = 1;
pub const DEFAULT_PORT: u16 = 7317;
pub const MARK_OPEN: &str = "\u{1}";
pub const MARK_CLOSE: &str = "\u{2}";

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SessionKind {
    Shell,
    Agent,
    Editor,
    Command,
}

impl SessionKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Shell => "shell",
            Self::Agent => "agent",
            Self::Editor => "editor",
            Self::Command => "command",
        }
    }
    pub fn parse(s: &str) -> Self {
        match s {
            "agent" => Self::Agent,
            "editor" => Self::Editor,
            "command" => Self::Command,
            _ => Self::Shell,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SessionStatus {
    Running,
    Idle,
    Exited,
}

impl SessionStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Idle => "idle",
            Self::Exited => "exited",
        }
    }
    pub fn parse(s: &str) -> Self {
        match s {
            "running" => Self::Running,
            "idle" => Self::Idle,
            _ => Self::Exited,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum SessionView {
    #[default]
    Terminal,
    Chat,
}

impl SessionView {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Terminal => "terminal",
            Self::Chat => "chat",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum ChatDriver {
    Claude,
    Codex,
    Pi,
    Acp,
    Provider,
}

impl ChatDriver {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Pi => "pi",
            Self::Acp => "acp",
            Self::Provider => "provider",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "claude" => Some(Self::Claude),
            "codex" => Some(Self::Codex),
            "pi" => Some(Self::Pi),
            "acp" => Some(Self::Acp),
            "provider" => Some(Self::Provider),
            _ => None,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Effort {
    Default,
    Low,
    Medium,
    High,
    Xhigh,
    Max,
    Ultra,
    Persistent,
}

impl Effort {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Xhigh => "xhigh",
            Self::Max => "max",
            Self::Ultra => "ultra",
            Self::Persistent => "persistent",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "default" => Some(Self::Default),
            "low" => Some(Self::Low),
            "medium" => Some(Self::Medium),
            "high" => Some(Self::High),
            "xhigh" => Some(Self::Xhigh),
            "max" => Some(Self::Max),
            "ultra" => Some(Self::Ultra),
            "persistent" => Some(Self::Persistent),
            _ => None,
        }
    }

    pub fn validate(self, driver: Option<ChatDriver>) -> anyhow::Result<()> {
        match driver {
            Some(ChatDriver::Codex | ChatDriver::Provider) => Ok(()),
            Some(ChatDriver::Claude | ChatDriver::Pi)
                if !matches!(self, Self::Ultra | Self::Persistent) =>
            {
                Ok(())
            }
            _ => anyhow::bail!("this agent does not support {} effort", self.as_str()),
        }
    }
}

/// "ask" asks before commands and edits outside the workspace sandbox; "auto" lets the agent's own reviewer decide
/// what is safe; "full" never asks.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Access {
    Readonly,
    Ask,
    #[default]
    Auto,
    Full,
}

pub const DEFAULT_ACCESS: Access = Access::Auto;

impl Access {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Readonly => "readonly",
            Self::Ask => "ask",
            Self::Auto => "auto",
            Self::Full => "full",
        }
    }
    pub fn parse(s: &str) -> Self {
        match s {
            "readonly" => Self::Readonly,
            "full" => Self::Full,
            "auto" => Self::Auto,
            _ => Self::Ask,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: String,
    pub name: String,
    pub repos: Vec<Repo>,
    pub wiki: Option<String>,
    pub created_at: i64,
    /// Commands and tests the user hid from the inspector, as `kind:name`.
    #[serde(default)]
    pub hidden: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Repo {
    pub name: String,
    pub path: String,
    /// The origin URL, so the same repo on two machines can show as one project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote: Option<String>,
}

impl Repo {
    pub fn at(path: &str) -> Repo {
        Repo {
            name: crate::paths::basename(path),
            path: path.into(),
            remote: crate::git::remote_url(path, "origin"),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub id: String,
    pub project_id: String,
    pub repo: String,
    pub branch: Option<String>,
    pub cwd: String,
    pub kind: SessionKind,
    pub agent: Option<String>,
    pub model: Option<String>,
    #[serde(default)]
    pub effort: Option<Effort>,
    /// What the agent says it runs, with its effort, e.g. "Opus 5.5 · medium effort"; None until a chat agent reports it.
    #[serde(default)]
    pub model_label: Option<String>,
    pub command: Vec<String>,
    pub title: String,
    pub title_locked: bool,
    pub status: SessionStatus,
    pub exit_code: Option<i64>,
    pub archived: bool,
    pub created_at: i64,
    pub last_activity: i64,
    pub prompt: Option<String>,
    pub settled_at: Option<i64>,
    pub summary_path: Option<String>,
    pub view: SessionView,
    pub driver: Option<ChatDriver>,
    /// The agent's own session or thread id, used to resume it in either view.
    #[serde(rename = "ref")]
    pub ref_: Option<String>,
    /// Threads other agents have had on this session, agent name to the agent's own id; the active one is in `ref`.
    #[serde(default)]
    pub refs: BTreeMap<String, String>,
    pub access: Access,
    /// Set when another session's agent started this one as a task; it is shown as a card in that chat instead of a tab.
    pub parent_id: Option<String>,
}

/// The settings the user saw when a prompt was queued. The enclosing request
/// carries the session ID. Do not compare volatile fields such as last activity,
/// the reported model label or the provider's lazily allocated resume token.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ChatTarget {
    pub created_at: i64,
    pub cwd: String,
    pub driver: Option<ChatDriver>,
    pub agent: Option<String>,
    pub model: Option<String>,
    pub effort: Option<Effort>,
    pub access: Access,
}

impl From<&Session> for ChatTarget {
    fn from(row: &Session) -> Self {
        Self {
            created_at: row.created_at,
            cwd: row.cwd.clone(),
            driver: row.driver,
            agent: row.agent.clone(),
            model: row.model.clone(),
            effort: row.effort,
            access: row.access,
        }
    }
}

impl ChatTarget {
    pub fn check(&self, row: &Session) -> anyhow::Result<()> {
        anyhow::ensure!(
            !row.archived && row.view == SessionView::Chat && self == &Self::from(row),
            "Chat settings changed. Check the workspace, model and access, then edit the queued message before sending again."
        );
        Ok(())
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ToolStatus {
    Running,
    Done,
    Error,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Tone {
    Info,
    Error,
}

/// When a tool call began and ended, in ms; empty when the agent's history does not say.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ToolTime {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<i64>,
}

/// Daemon instructions prepended only for a planning turn. Keep them out of
/// user-visible conversation history and recalled drafts.
pub const PLAN_INSTRUCTION: &str = "Plan only. Inspect without editing files or running commands. Ask for clarification if needed. Return a proposed Markdown plan with a title, implementation steps and tests. Wait for explicit approval before implementing.\n\n";

pub fn visible_prompt(text: &str) -> &str {
    text.strip_prefix(PLAN_INSTRUCTION).unwrap_or(text)
}

/// images are ids in saturnd's image store; the client fetches them with images.get.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum ChatItem {
    User {
        id: String,
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        images: Option<Vec<String>>,
    },
    Assistant {
        id: String,
        text: String,
    },
    Reasoning {
        id: String,
        text: String,
    },
    Tool {
        id: String,
        name: String,
        summary: String,
        detail: String,
        output: Option<String>,
        status: ToolStatus,
        /// Pictures in the result, such as a screenshot the agent took or an image it read.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        images: Vec<String>,
        #[serde(flatten)]
        time: ToolTime,
    },
    Notice {
        id: String,
        text: String,
        tone: Tone,
    },
}

impl ChatItem {
    pub fn id(&self) -> &str {
        match self {
            Self::User { id, .. }
            | Self::Assistant { id, .. }
            | Self::Reasoning { id, .. }
            | Self::Tool { id, .. }
            | Self::Notice { id, .. } => id,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct ChatApproval {
    pub id: String,
    pub title: String,
    pub detail: String,
    /// Set when the agent asks the user something instead of asking leave to act; answered with chat.answer.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub questions: Vec<ChatQuestion>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct ChatQuestion {
    pub id: String,
    pub header: String,
    pub question: String,
    #[serde(default)]
    pub options: Vec<ChatOption>,
    /// Several options may be picked.
    #[serde(default)]
    pub multi: bool,
    /// A free-text answer is allowed besides the options; always so when there are none.
    #[serde(default)]
    pub other: bool,
    /// The answer is a password, token or key: masked while typed and kept out of the chat.
    #[serde(default)]
    pub secret: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct ChatOption {
    pub label: String,
    #[serde(default)]
    pub description: String,
}

/// Answers by question id; a question nobody answered is left out.
pub type ChatAnswers = std::collections::BTreeMap<String, Vec<String>>;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ApprovalDecision {
    Allow,
    Always,
    Deny,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ChatState {
    #[serde(default)]
    pub suggestions: bool,
    #[serde(default)]
    pub suggestion: Option<String>,
    pub session_id: String,
    pub items: Vec<ChatItem>,
    pub busy: bool,
    pub approvals: Vec<ChatApproval>,
    /// Commands and agents still running in the background, also after the turn that started them ended.
    #[serde(default)]
    pub background: usize,
    /// False while the history is still being loaded from the agent.
    pub ready: bool,
}

/// A chat that is working or waiting on an approval, as the chat.status event sends it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ChatStatus {
    pub session_id: String,
    pub busy: bool,
    pub approvals: Vec<ChatApproval>,
    #[serde(default)]
    pub background: usize,
}

/// The delegate tool answers with this phrase; the chat finds the task's card by it, also in history loaded from the agent.
pub const TASK_STARTED: &str = r"Started task ([\w-]+)";

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TaskStatus {
    Running,
    Waiting,
    Done,
    Failed,
    Stopped,
}

/// A session delegated by an agent, as that agent sees it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    pub id: String,
    pub agent: String,
    pub model: Option<String>,
    pub title: String,
    pub status: TaskStatus,
    pub result: Option<String>,
    pub waiting_for: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct SessionHit {
    pub session: Session,
    pub snippet: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ImportedThread {
    pub id: String,
    pub title: String,
    pub project: String,
    pub agent: String,
    pub settled: bool,
    /// The agent still has the conversation. Without it the text is kept, and handed to the agent with the next message.
    pub resumes: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ImportResult {
    pub dry_run: bool,
    pub source: String,
    pub projects: Vec<Project>,
    pub threads: Vec<ImportedThread>,
    /// Threads an earlier import already brought over; they are left as they are.
    pub existing: usize,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct SettleResult {
    pub session: Session,
    pub path: String,
    pub summarizer: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigSource {
    #[serde(rename = "saturn.toml")]
    SaturnToml,
    #[serde(rename = "saturn.local.toml")]
    SaturnLocalToml,
    #[serde(rename = "package.json")]
    PackageJson,
    #[serde(rename = "justfile")]
    Justfile,
    #[serde(rename = "Makefile")]
    Makefile,
    #[serde(rename = "composer.json")]
    ComposerJson,
    #[serde(rename = "deno.json")]
    DenoJson,
    #[serde(rename = "Cargo.toml")]
    CargoToml,
    #[serde(rename = "pyproject.toml")]
    PyprojectToml,
    #[serde(rename = "phpunit.xml")]
    PhpunitXml,
    #[serde(rename = "go.mod")]
    GoMod,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct CommandDef {
    pub name: String,
    pub run: String,
    pub dir: Option<String>,
    pub source: ConfigSource,
}

/// Extra args and env that make a runner write JUnit XML; "{report}" is replaced with the file Saturn reads afterwards.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Reporter {
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct TestDef {
    pub name: String,
    pub run: String,
    pub dir: Option<String>,
    pub source: ConfigSource,
    pub report: Option<String>,
    pub reporter: Option<Reporter>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ProviderInfo {
    /// Opaque fingerprint of the installed translator and the reviewed program.
    #[serde(default)]
    pub revision: String,
    pub label: String,
    pub version: String,
    pub capabilities: Vec<String>,
    #[serde(default,skip_serializing_if="Option::is_none")]
    pub message: Option<String>,
    #[serde(default,skip_serializing_if="BTreeMap::is_empty")]
    pub labels: BTreeMap<String,String>,
    /// Overrides for models with narrower capabilities than their agent.
    #[serde(default, skip_serializing_if="BTreeMap::is_empty")]
    pub images: BTreeMap<String,bool>,
}

impl ProviderInfo {
    pub fn has(&self, capability:&str)->bool {
        self.capabilities.iter().any(|c|c==capability)
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct AgentDef {
    #[serde(default, skip_serializing_if="Option::is_none")]
    pub provider: Option<ProviderInfo>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub efforts: BTreeMap<String, Vec<Effort>>,
    pub name: String,
    pub run: String,
    pub models: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installed: Option<bool>,
    /// Set when Saturn can also run this agent as a chat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat: Option<ChatDriver>,
    /// For chat = "acp": the command that starts its Agent Client Protocol server, with {model}.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acp: Option<String>,
    /// For chat = "acp": the command that opens one of its conversations in its CLI, with {ref} and {model}.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume: Option<String>,
    /// For Codex: the CODEX_HOME it runs with, which is what gives a second agent its own login.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct RepoServices {
    pub compose: Option<String>,
    pub ports: BTreeMap<String, u16>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RepoConfig {
    pub path: String,
    pub has_config: bool,
    pub setup: Vec<String>,
    pub commands: Vec<CommandDef>,
    pub tests: Vec<TestDef>,
    pub services: RepoServices,
    pub errors: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TestStatus {
    Running,
    Passed,
    Failed,
    Error,
}

impl TestStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Passed => "passed",
            Self::Failed => "failed",
            Self::Error => "error",
        }
    }
    pub fn parse(s: &str) -> Self {
        match s {
            "running" => Self::Running,
            "passed" => Self::Passed,
            "failed" => Self::Failed,
            _ => Self::Error,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct TestFailure {
    pub name: String,
    pub file: Option<String>,
    pub line: Option<u32>,
    pub col: Option<u32>,
    pub message: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TestRun {
    pub id: String,
    pub session_id: String,
    pub name: String,
    pub command: String,
    pub cwd: String,
    pub status: TestStatus,
    pub started_at: i64,
    pub ended_at: Option<i64>,
    pub passed: u32,
    pub failed: u32,
    pub skipped: u32,
    pub failures: Vec<TestFailure>,
    pub output: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UsageWindow {
    pub label: String,
    pub used: f64,
    pub resets_at: Option<i64>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlanUsage {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_key: Option<String>,
    /// True or false only when the provider explicitly reported its billing mode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overage_enabled: Option<bool>,
    /// Complete budget published by a session provider. Older polling
    /// adapters may only expose individual windows.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub provider_snapshot: bool,
    pub provider: String,
    pub label: String,
    pub source: String,
    pub windows: Vec<UsageWindow>,
    pub error: Option<String>,
    pub fetched_at: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HostPressure {
    pub memory: bool,
    pub cpu: bool,
    pub io: bool,
    pub disk: bool,
    pub threads: Vec<PressureThread>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PressureThread {
    pub session_id: String,
    pub rss: u64,
    pub cpu: f64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MachineStats {
    #[serde(default)]
    pub pressure: HostPressure,
    pub name: String,
    pub platform: String,
    pub cpu: f64,
    pub mem_used: u64,
    pub mem_total: u64,
    pub load: [f64; 3],
    pub agents: u32,
    pub sessions: u32,
    pub uptime: f64,
    #[serde(default)]
    pub gpus: Vec<Gpu>,
    /// Watts the whole machine draws, from the power supply or the battery; None when nothing reports it.
    #[serde(default)]
    pub power: Option<f64>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Gpu {
    pub name: String,
    pub util: f64,
    pub mem_used: u64,
    pub mem_total: u64,
    pub power: Option<f64>,
}

/// One reading of the machine, averaged over a bucket when it comes from history.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Sample {
    pub at: i64,
    pub cpu: f64,
    pub mem_used: u64,
    pub mem_total: u64,
    pub gpu: Option<f64>,
    pub gpu_mem: Option<u64>,
    pub gpu_mem_total: Option<u64>,
    pub power: Option<f64>,
    pub gpu_power: Option<f64>,
}

/// Tokens one agent turn used, as the agent reported them; cost is in US dollars when the agent prices it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct TokenUse {
    pub model: Option<String>,
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub cost: Option<f64>,
}

/// Token use summed per agent, model and hour.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Spend {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default)]
    pub unpriced: u32,
    pub agent: String,
    pub model: String,
    pub hour: i64,
    pub turns: u32,
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub cost: Option<f64>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Usage {
    pub plans: Vec<PlanUsage>,
    pub machine: MachineStats,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WikiSync {
    pub at: Option<String>,
    pub last_run: Option<i64>,
    pub last_result: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WikiMaintainer {
    pub model: Option<String>,
    #[serde(default)]
    pub pr_auto: bool,
    pub run: Option<String>,
    pub at: Option<String>,
    pub last_run: Option<i64>,
    pub last_session: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum PluginKind {
    Theme,
    Plugin,
}

/// A folder in ~/.config/saturn/plugins (or one shipped with Saturn) with a plugin.toml, a style.css and/or a main.js.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PluginInfo {
    pub id: String,
    pub name: String,
    pub description: String,
    pub version: String,
    pub kind: PluginKind,
    pub css: bool,
    pub js: bool,
    pub builtin: bool,
    /// On for a plugin listed in [plugins] enabled, or the theme picked in [plugins] theme.
    pub active: bool,
    pub error: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PluginCode {
    pub id: String,
    pub css: Option<String>,
    pub js: Option<String>,
}

/// Another saturnd from `[machines.<name>]`, with its token read from `token` or `token_file`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MachineInfo {
    pub name: String,
    pub url: String,
    pub token: Option<String>,
    pub icon: Option<String>,
    pub error: Option<String>,
}

/// What Sync copies between machines.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum SyncPart {
    /// `[app]` in config.toml, the app's settings.
    App,
    /// keys.toml.
    Keys,
    /// The plugins folder and `[plugins]`.
    Plugins,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SyncFile {
    pub path: String,
    pub text: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PluginBundle {
    pub config: serde_json::Value,
    pub files: Vec<SyncFile>,
}

/// One machine's settings, as `sync.export` gives them and `sync.import` takes them.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SyncBundle {
    pub machine: String,
    pub app: Option<serde_json::Value>,
    pub keys: Option<String>,
    pub plugins: Option<PluginBundle>,
}

/// What an import changed, so the result can say "already the same".
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SyncResult {
    pub app: bool,
    pub keys: bool,
    pub plugins: bool,
    pub files: usize,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PluginState {
    pub dir: String,
    pub theme: Option<String>,
    pub plugins: Vec<PluginInfo>,
    /// The code the app runs, theme first, then each active plugin in [plugins] enabled order.
    pub code: Vec<PluginCode>,
    /// Optional local theme styles for the picker. Never part of the active code list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme_previews: Option<BTreeMap<String, String>>,
}

/// A markdown file in the wiki, by its path inside it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WikiPage {
    pub path: String,
    pub updated_at: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WikiFile {
    pub path: String,
    pub text: String,
    pub updated_at: i64,
}

/// skills/<name>/SKILL.md in the wiki: what an agent reads before a kind of work.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Skill {
    pub name: String,
    pub description: String,
    pub path: String,
}

/// What Saturn hands every agent it starts: AGENTS.md from the wiki and the skills next to it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Guide {
    pub agents: Option<String>,
    pub skills: Vec<Skill>,
}

/// A worktree saturnd made, with what decides whether the cleanup may remove it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeInfo {
    pub project_id: String,
    pub repo: String,
    pub path: String,
    pub branch: Option<String>,
    /// Sessions in it that are not archived; the cleanup leaves it while there are any.
    pub sessions: u32,
    pub dirty: bool,
    /// Every commit on the branch is already on the default branch.
    pub merged: bool,
    pub last_activity: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Worktrees {
    pub cleanup: bool,
    pub idle_days: u32,
    pub list: Vec<WorktreeInfo>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WikiStatus {
    #[serde(default)]
    pub commits: Option<u64>,
    pub path: Option<String>,
    pub exists: bool,
    pub is_git: bool,
    pub remote: Option<String>,
    pub project_id: Option<String>,
    pub sync: WikiSync,
    pub maintainer: WikiMaintainer,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum CiState {
    Success,
    Failure,
    Pending,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ForgeKind {
    Github,
    Forgejo,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ForgeAccount {
    pub id: String,
    pub kind: ForgeKind,
    pub host: String,
    pub user: Option<String>,
    pub error: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ForgeItemKind {
    Review,
    Pr,
    Issue,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ReviewState {
    Approved,
    Changes,
    Required,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ForgeItem {
    pub kind: ForgeItemKind,
    pub forge: String,
    pub repo: String,
    pub number: u64,
    pub title: String,
    pub url: String,
    pub author: Option<String>,
    pub updated_at: i64,
    pub draft: bool,
    pub branch: Option<String>,
    pub base: Option<String>,
    pub fork: bool,
    pub additions: Option<u64>,
    pub deletions: Option<u64>,
    pub ci: Option<CiState>,
    pub review: Option<ReviewState>,
    pub labels: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ForgeRepo {
    pub forge: String,
    pub name: String,
    pub url: String,
    pub clone_url: String,
    pub ci: Option<CiState>,
    pub pushed_at: i64,
    pub project_id: Option<String>,
    pub attention: u32,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct ForgeState {
    pub accounts: Vec<ForgeAccount>,
    pub repos: Vec<ForgeRepo>,
    pub items: Vec<ForgeItem>,
    pub fetched_at: Option<i64>,
    pub loading: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ForgeOpened {
    pub session: Session,
    pub project_id: String,
    pub branch: String,
    pub diff_file: Option<String>,
    pub note: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ServiceState {
    Running,
    Restarting,
    Paused,
    Exited,
    Created,
    Dead,
    Missing,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ServiceInfo {
    pub name: String,
    pub state: ServiceState,
    pub status: String,
    pub health: Option<String>,
    pub image: Option<String>,
    pub ports: Vec<String>,
    pub cpu: Option<f64>,
    pub mem: Option<f64>,
    pub errors: u32,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ServiceAction {
    Up,
    Down,
    Stop,
    Start,
    Restart,
    Build,
}

impl ServiceAction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Up => "up",
            Self::Down => "down",
            Self::Stop => "stop",
            Self::Start => "start",
            Self::Restart => "restart",
            Self::Build => "build",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ServicesState {
    pub session_id: String,
    pub cwd: String,
    pub compose: Option<String>,
    pub project: String,
    pub slot: u32,
    pub env: BTreeMap<String, String>,
    pub services: Vec<ServiceInfo>,
    pub busy: Option<String>,
    pub error: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum CustomAction {
    Command,
    Test,
    Shell,
    Prompt,
    View,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct CustomBinding {
    pub keys: String,
    pub label: String,
    pub action: CustomAction,
    pub value: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct KeyConfig {
    pub path: String,
    /// Overrides of built-in actions by id; "" unbinds one.
    pub bindings: BTreeMap<String, String>,
    pub custom: Vec<CustomBinding>,
    pub error: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Hello {
    /// Additive capabilities. Missing keys mean the client must discover an older peer's behavior.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub capabilities: std::collections::BTreeMap<String, u32>,
    /// Personal Rune API version, absent on older or disabled daemons.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rune: Option<u32>,
    pub protocol: u32,
    pub version: String,
    pub machine: String,
    pub home: String,
    pub editor: String,
    /// The commit of an installed build; absent when saturnd runs from a checkout or is older.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RuneRun {
    /// Allows returning presentation effects to this caller only.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub desktop: bool,
    pub id: String,
    pub session_id: String,
    pub revision: Option<u64>,
}

/// An installed build of Saturn, from the app.json scripts/install.sh writes.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Build {
    pub commit: String,
    pub time: Option<i64>,
    pub dirty: bool,
    /// The channel or branch it was installed from.
    pub channel: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    pub commit: String,
    pub time: i64,
    pub subject: String,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum UpdateJobState {
    Running,
    Installed,
    Failed,
}

/// The last `saturn update --apply` or rollback on this machine, from <state>/update.json.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UpdateJob {
    pub state: UpdateJobState,
    pub channel: Option<String>,
    pub commit: Option<String>,
    pub rollback: bool,
    pub started: i64,
    pub finished: Option<i64>,
    /// saturnd was restarted by the update; otherwise it still runs the build before it.
    pub restarted: bool,
    pub error: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum InstallMethod {
    /// The CLI updates itself (claude update, codex update, …).
    #[serde(rename = "self")]
    SelfUpdate,
    Npm,
    /// In the Nix store: the NixOS or home-manager config decides its version.
    Nix,
    /// Not a way Saturn knows how to update.
    Other,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AgentUpdate {
    pub name: String,
    pub path: String,
    pub current: Option<String>,
    pub latest: Option<String>,
    pub available: bool,
    pub method: InstallMethod,
    /// The command an update runs, shown before it runs.
    pub command: Option<String>,
    pub updating: bool,
    pub error: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStatus {
    pub channel: String,
    pub repo: String,
    pub current: Option<Build>,
    pub latest: Option<Build>,
    pub available: bool,
    /// What the latest build has that this one lacks, newest first.
    pub changes: Vec<Change>,
    pub previous: Option<Build>,
    pub checked: Option<i64>,
    pub checking: bool,
    pub error: Option<String>,
    pub job: Option<UpdateJob>,
    pub log: Vec<String>,
    pub agents: Vec<AgentUpdate>,
}

/// An image as sent from the client: base64 without the data: prefix.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ImageUpload {
    pub media_type: String,
    pub data: String,
}

/// Any file sent from the client, base64; the agent gets a path to it, not its contents.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct FileUpload {
    pub name: String,
    pub data: String,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum AttachmentKind {
    File,
    Test,
    Text,
}

impl AttachmentKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Test => "test",
            Self::Text => "text",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Attachment {
    pub kind: AttachmentKind,
    pub label: String,
    pub value: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SessionSettled {
    pub id: String,
    pub path: String,
    pub summarized: bool,
    pub error: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct RpcRequest {
    pub id: serde_json::Value,
    pub method: String,
    #[serde(default)]
    pub params: Option<serde_json::Value>,
}

/// A column on the project board. Only the user moves a task to done; an agent stops at review.
/// Ci and mergeable follow the checks of the task's pull request.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum BoardStatus {
    #[default]
    Backlog,
    Ready,
    Doing,
    Blocked,
    Review,
    Ci,
    Mergeable,
    Done,
}

impl BoardStatus {
    pub const ALL: [BoardStatus; 8] = [
        Self::Backlog,
        Self::Ready,
        Self::Doing,
        Self::Blocked,
        Self::Review,
        Self::Ci,
        Self::Mergeable,
        Self::Done,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Backlog => "backlog",
            Self::Ready => "ready",
            Self::Doing => "doing",
            Self::Blocked => "blocked",
            Self::Review => "review",
            Self::Ci => "ci",
            Self::Mergeable => "mergeable",
            Self::Done => "done",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|x| x.as_str() == s.trim())
    }
}

/// A checklist line in a task's markdown.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Subtask {
    pub index: usize,
    pub text: String,
    pub done: bool,
    /// The agent it was sent to says it is finished; the user ticks it off.
    pub review: bool,
    pub session_id: Option<String>,
    /// The quoted lines under it, such as the note an agent left with its review.
    pub notes: Vec<String>,
}

/// A task on the board: one markdown file in the project's wiki folder, tasks/<id>.md.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BoardTask {
    pub module: Option<String>,
    #[serde(default)]
    pub labels: Vec<String>,
    pub priority: Option<String>,
    pub due: Option<String>,
    pub work_type: Option<String>,
    /// "<project>/<id>", which blocked_by lines use too.
    #[serde(rename = "ref")]
    pub ref_: String,
    pub id: String,
    pub project_id: String,
    pub title: String,
    pub status: BoardStatus,
    /// Where it shows: blocked while a task it waits for is not done, ci or mergeable while its pull request is open,
    /// otherwise its status.
    pub column: BoardStatus,
    pub blocked_by: Vec<String>,
    /// The tasks in blocked_by that are not done, or that Saturn cannot find.
    pub waiting_on: Vec<String>,
    /// The markdown under the title, subtasks included.
    pub body: String,
    pub subtasks: Vec<Subtask>,
    pub created: Option<String>,
    pub updated_at: i64,
    pub path: String,
    /// The open pull request for it: the one its "pr" line names, or one from the branch of a session sent a subtask.
    #[serde(default)]
    pub pr: Option<TaskPr>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TaskPr {
    pub forge: String,
    pub repo: String,
    pub number: u64,
    pub title: String,
    pub url: String,
    pub draft: bool,
    pub ci: Option<CiState>,
    pub review: Option<ReviewState>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SnapshotKind {
    Image,
    Video,
}

/// A screenshot or recording in a session's tmp folder; the folder goes when the session is settled.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub name: String,
    pub path: String,
    pub size: u64,
    pub at: i64,
    pub kind: SnapshotKind,
}
