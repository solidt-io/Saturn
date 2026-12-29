//! Public, platform-independent wire types for Saturn protocol v1.
//! Additive server fields are allowed. The client never trusts a peer's name
//! as the unique identity of a saved connection.
use std::{collections::BTreeMap, fmt};

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const PROTOCOL_VERSION: u32 = 1;
pub const DEFAULT_PORT: u16 = 7317;

pub type ClientResult<T> = Result<T, ClientError>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientError {
    Endpoint(String),
    Protocol(u32),
    Invalid(&'static str),
    Unsupported(&'static str),
    Offline,
    Stale,
    Busy,
    Rejected(String),
    Timeout,
    /// The socket failed or timed out after submission. The server may
    /// already have acted. Reconcile before considering another request.
    Uncertain,
}

impl fmt::Display for ClientError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Endpoint(message) | Self::Rejected(message) => out.write_str(message),
            Self::Protocol(version) => write!(out, "Unsupported Saturn protocol {version}"),
            Self::Invalid(detail) => write!(out, "Invalid Saturn data: {detail}"),
            Self::Unsupported(action) => write!(out, "Unsupported Saturn operation: {action}"),
            Self::Offline => out.write_str("The selected Saturn machine is offline"),
            Self::Stale => out.write_str("The selected Saturn resource changed. Refresh first."),
            Self::Busy => {
                out.write_str("The operation is already in progress or the request queue is full")
            }
            Self::Timeout => out.write_str("Saturn read timed out"),
            Self::Uncertain => out.write_str(
                "Saturn did not acknowledge the request. Check the current state before retrying.",
            ),
        }
    }
}

impl std::error::Error for ClientError {}

/// The caller supplies a persistent local pairing key. A Hub environment
/// never has its own token. Use both fields as a storage key.
#[derive(Clone, Debug, Eq, PartialEq, Hash, Ord, PartialOrd, Serialize, Deserialize)]
pub struct Machine {
    pub pairing: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<String>,
}

impl Machine {
    pub fn session(&self, id: impl Into<String>) -> Target {
        Target {
            machine: self.clone(),
            session: id.into(),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Hash, Ord, PartialOrd, Serialize, Deserialize)]
pub struct Target {
    pub machine: Machine,
    pub session: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Hello {
    pub protocol: u32,
    pub version: String,
    pub machine: String,
    #[serde(default)]
    pub home: String,
    #[serde(default)]
    pub editor: String,
    pub commit: Option<String>,
    pub rune: Option<u32>,
    #[serde(default)]
    pub capabilities: BTreeMap<String, u32>,
}

impl Hello {
    pub fn negotiate(&self) -> ClientResult<()> {
        if self.protocol != PROTOCOL_VERSION {
            return Err(ClientError::Protocol(self.protocol));
        }
        if self.machine.trim().is_empty() {
            return Err(ClientError::Invalid("empty machine name"));
        }
        Ok(())
    }

    /// Missing capability catalogs on early v1 peers imply only the original
    /// session, chat, approval and terminal methods. Optional APIs are probed.
    pub fn supports(&self, name: &str, minimum: u32) -> bool {
        if self.protocol != PROTOCOL_VERSION {
            return false;
        }
        let version = self
            .capabilities
            .get(name)
            .copied()
            .or_else(|| if name == "rune" { self.rune } else { None })
            .or_else(|| {
                (self.capabilities.is_empty()
                    && matches!(name, "chat" | "pty" | "approvals" | "sessions"))
                .then_some(1)
            });
        version.is_some_and(|v| v >= minimum)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HubEnvironment {
    pub name: String,
    pub online: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub repos: Vec<Repository>,
    #[serde(flatten)]
    pub fields: BTreeMap<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Repository {
    pub name: String,
    pub path: String,
    pub remote: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub id: String,
    pub project_id: String,
    pub title: String,
    pub kind: String,
    pub view: String,
    pub status: String,
    #[serde(default)]
    pub archived: bool,
    pub branch: Option<String>,
    pub agent: Option<String>,
    pub model: Option<String>,
    pub driver: Option<String>,
    pub parent_id: Option<String>,
    #[serde(rename = "ref")]
    pub reference: Option<String>,
    #[serde(default)]
    pub last_activity: i64,
    #[serde(flatten)]
    pub fields: BTreeMap<String, Value>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Approval {
    pub id: String,
    pub title: String,
    pub detail: String,
    #[serde(default)]
    pub questions: Vec<Question>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Question {
    pub id: String,
    pub header: String,
    pub question: String,
    #[serde(default)]
    pub options: Vec<QuestionOption>,
    #[serde(default)]
    pub multi: bool,
    #[serde(default)]
    pub other: bool,
    #[serde(default)]
    pub secret: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestionOption {
    pub label: String,
    #[serde(default)]
    pub description: String,
}

pub type Answers = BTreeMap<String, Vec<String>>;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageUpload {
    pub media_type: String,
    pub data: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Decision {
    Allow,
    Always,
    Deny,
}

/// A particular request as displayed on one route. Refresh after reconnect,
/// even if an agent later reuses an approval ID.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingApproval {
    pub(crate) target: Target,
    pub(crate) approval: Approval,
    pub(crate) epoch: u64,
    pub(crate) occurrence: u64,
}

impl PendingApproval {
    pub fn target(&self) -> &Target {
        &self.target
    }
    pub fn approval(&self) -> &Approval {
        &self.approval
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ChatItem {
    pub id: String,
    pub kind: String,
    pub text: Option<String>,
    pub output: Option<String>,
    pub name: Option<String>,
    pub summary: Option<String>,
    pub status: Option<String>,
    #[serde(default)]
    pub images: Vec<String>,
    #[serde(flatten)]
    pub fields: BTreeMap<String, Value>,
}

impl ChatItem {
    pub fn content(&self) -> &str {
        match self.kind.as_str() {
            "tool" => self.output.as_deref().unwrap_or_default(),
            _ => self.text.as_deref().unwrap_or_default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatStatus {
    pub session_id: String,
    pub busy: bool,
    #[serde(default)]
    pub background: usize,
    pub approvals: Vec<Approval>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Chat {
    pub session_id: String,
    pub items: Vec<ChatItem>,
    pub busy: bool,
    #[serde(default)]
    pub background: usize,
    pub approvals: Vec<Approval>,
    pub ready: bool,
    #[serde(default)]
    pub suggestions: bool,
    pub suggestion: Option<String>,
}

impl Chat {
    pub fn status(&self) -> ChatStatus {
        ChatStatus {
            session_id: self.session_id.clone(),
            busy: self.busy,
            background: self.background,
            approvals: self.approvals.clone(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Connection {
    #[default]
    Offline,
    Connecting,
    Syncing,
    Ready,
    Failed,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Terminal {
    pub cols: u16,
    pub rows: u16,
    pub attached: bool,
    pub scrollback: String,
    pub truncated: bool,
    pub exited: bool,
    pub exit_code: Option<i32>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MachineState {
    pub machine: Machine,
    pub connection: Connection,
    pub error: Option<String>,
    pub hello: Option<Hello>,
    pub projects: BTreeMap<String, Project>,
    /// Opaque invalidation markers. A fresh route or reconnect invalidates
    /// both, and subsequent events affect only the addressed machine.
    pub project_revision: u64,
    pub board_revision: u64,
    pub sessions: BTreeMap<String, Session>,
    pub app: Value,
    pub agents: Vec<Value>,
    pub live: BTreeMap<String, ChatStatus>,
    pub chats: BTreeMap<String, Chat>,
    pub terminals: BTreeMap<String, Terminal>,
}

/// A local, unsent draft. The platform controls persistence and encryption.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Draft {
    pub target: Target,
    pub text: String,
}
