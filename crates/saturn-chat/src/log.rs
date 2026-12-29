use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use saturn_base::protocol::{
    ChatApproval, ChatItem, ChatState, TokenUse, Tone, ToolStatus, ToolTime,
};
use serde_json::{Value, json};

use crate::driver::now_ms;

const OUTPUT_LIMIT: usize = 64_000;

/// What a chat log tells the clients. Ref is not a wire event: the agent assigned its own session id.
#[derive(Clone, Debug, PartialEq)]
pub enum ChatEvent {
    Reset(ChatState),
    Context {
        session_id: String,
        used: Option<u64>,
        limit: Option<u64>,
        reset: bool,
    },
    Suggestion {
        session_id: String,
        enabled: bool,
        text: Option<String>,
    },
    Item {
        session_id: String,
        item: ChatItem,
    },
    /// Appends streamed text to an item: the text of a message or reasoning, or the output of a tool.
    Delta {
        session_id: String,
        item_id: String,
        text: String,
    },
    Status {
        session_id: String,
        busy: bool,
        approvals: Vec<ChatApproval>,
        background: usize,
    },
    Ref {
        session_id: String,
        ref_: String,
    },
    Model {
        session_id: String,
        label: String,
    },
    /// Update the remote session, selected alias and its display label together.
    ProviderReady {
        session_id:String,
        provider:String,
        remote:Option<String>,
        model_id:Option<String>,
        model:Option<String>,
    },
    ProviderLimits {
        session_id:String,
        provider:String,
        windows:Vec<saturn_base::protocol::UsageWindow>,
        overage_enabled:Option<bool>,
    },
    PlanLimits {
        session_id: String,
        provider: &'static str,
        data: Value,
    },
    Usage {
        session_id: String,
        used: Vec<TokenUse>,
    },
}

impl ChatEvent {
    /// The event name and payload as clients get them ("chat.reset", …); None for Ref and Model, which only change the session.
    pub fn wire(&self) -> Option<(&'static str, Value)> {
        Some(match self {
            Self::Suggestion {
                session_id,
                enabled,
                text,
            } => (
                "chat.suggestion",
                json!({"sessionId":session_id,"enabled":enabled,"text":text}),
            ),
            Self::Reset(s) => ("chat.reset", serde_json::to_value(s).unwrap_or_default()),
            Self::Item { session_id, item } => (
                "chat.item",
                json!({ "sessionId": session_id, "item": item }),
            ),
            Self::Delta {
                session_id,
                item_id,
                text,
            } => (
                "chat.delta",
                json!({ "sessionId": session_id, "itemId": item_id, "text": text }),
            ),
            Self::Status {
                session_id,
                busy,
                approvals,
                background,
            } => (
                "chat.status",
                json!({ "sessionId": session_id, "busy": busy, "approvals": approvals, "background": background }),
            ),
            Self::Context { .. }
            | Self::ProviderReady { .. }
            | Self::ProviderLimits { .. }
            | Self::PlanLimits { .. }
            | Self::Ref { .. }
            | Self::Model { .. }
            | Self::Usage { .. } => return None,
        })
    }

    pub fn session_id(&self) -> &str {
        match self {
            Self::Reset(s) => &s.session_id,
            Self::Context { session_id, .. }
            | Self::Suggestion { session_id, .. }
            | Self::Item { session_id, .. }
            | Self::Delta { session_id, .. }
            | Self::Status { session_id, .. }
            | Self::Ref { session_id, .. }
            | Self::Model { session_id, .. }
            | Self::ProviderReady { session_id, .. }
            | Self::ProviderLimits { session_id, .. }
            | Self::PlanLimits { session_id, .. }
            | Self::Usage { session_id, .. } => session_id,
        }
    }
}

pub type Sink = Arc<dyn Fn(ChatEvent) + Send + Sync>;

/// Where a reader puts what it parses: the live log of a session, or a buffer while history loads.
pub trait Items {
    fn get(&self, id: &str) -> Option<&ChatItem>;
    fn upsert(&mut self, item: ChatItem);
    /// Returns the item after the append, or None when there is no such item.
    fn append(&mut self, id: &str, text: &str) -> Option<&ChatItem>;
}

fn tail(text: String) -> String {
    if text.len() <= OUTPUT_LIMIT {
        return text;
    }
    let n = text.chars().count();
    if n <= OUTPUT_LIMIT {
        return text;
    }
    let mut out = String::from("…");
    out.extend(text.chars().skip(n - OUTPUT_LIMIT));
    out
}

#[derive(Default, Debug, Clone)]
pub struct ItemBuffer {
    list: Vec<ChatItem>,
    index: HashMap<String, usize>,
    /// The time tool calls are stamped with as they come in; None leaves them as they are.
    pub clock: Option<i64>,
}

impl ItemBuffer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn items(&self) -> &[ChatItem] {
        &self.list
    }

    pub fn into_items(self) -> Vec<ChatItem> {
        self.list
    }

    fn clear(&mut self) {
        self.list.clear();
        self.index.clear();
    }
}

impl Items for ItemBuffer {
    fn get(&self, id: &str) -> Option<&ChatItem> {
        self.index.get(id).map(|&i| &self.list[i])
    }

    fn upsert(&mut self, item: ChatItem) {
        let mut next = item;
        if let ChatItem::Tool {
            id,
            output,
            status,
            time,
            ..
        } = &mut next
        {
            *output = output.take().map(tail);
            let prev = match self.get(id) {
                Some(ChatItem::Tool { time, .. }) => *time,
                _ => ToolTime::default(),
            };
            time.started_at = time.started_at.or(prev.started_at).or(self.clock);
            if *status != ToolStatus::Running {
                time.ended_at = time.ended_at.or(prev.ended_at).or(self.clock);
            }
        }
        match self.index.get(next.id()) {
            Some(&i) => self.list[i] = next,
            None => {
                self.index.insert(next.id().to_string(), self.list.len());
                self.list.push(next);
            }
        }
    }

    fn append(&mut self, id: &str, text: &str) -> Option<&ChatItem> {
        let &i = self.index.get(id)?;
        if text.is_empty() {
            return None;
        }
        match &mut self.list[i] {
            ChatItem::Tool { output, .. } => {
                let cur = output.take().unwrap_or_default();
                *output = Some(tail(cur + text));
            }
            ChatItem::User { text: t, .. }
            | ChatItem::Assistant { text: t, .. }
            | ChatItem::Reasoning { text: t, .. }
            | ChatItem::Notice { text: t, .. } => t.push_str(text),
        }
        Some(&self.list[i])
    }
}

/// The shared timeline at the last switch. Native threads only contain their own turns.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct Handoff {
    items: Vec<ChatItem>,
    seen: HashMap<String, usize>,
    marker: String,
    from: usize,
}

impl Handoff {
    pub fn new(
        mut items: Vec<ChatItem>,
        previous: Option<Self>,
        old: &str,
        target: &str,
        resume: bool,
    ) -> Self {
        // Merely visiting an agent does not deliver its pending context.
        let received = previous.as_ref().is_none_or(|h| {
            items
                .iter()
                .skip(h.items.len())
                .any(|it| matches!(it, ChatItem::User { .. }))
        });
        let mut seen = previous.map(|h| h.seen).unwrap_or_default();
        if received {
            seen.insert(old.into(), items.len());
        }
        let from = if resume {
            seen.get(target)
                .copied()
                .unwrap_or_default()
                .min(items.len())
        } else {
            0
        };
        // Provider item IDs (especially ACP sequence numbers) can collide across threads.
        for (index, item) in items.iter_mut().enumerate() {
            let (ChatItem::User { id, .. }
            | ChatItem::Assistant { id, .. }
            | ChatItem::Reasoning { id, .. }
            | ChatItem::Tool { id, .. }
            | ChatItem::Notice { id, .. }) = item;
            *id = format!("history-{index}");
        }
        Self {
            items,
            seen,
            from,
            marker: uuid::Uuid::new_v4().to_string(),
        }
    }

    fn prefix(&self) -> String {
        let mut context = ChatLog::detached("");
        context.reset(self.items[self.from..].to_vec());
        format!(
            "Earlier conversation for context only. Continue directly with the new user message below.\n<context-{}>\n{}\n</context-{}>\n\n",
            self.marker,
            context.text(),
            self.marker
        )
    }

    fn message<'a>(&self, item: &'a ChatItem) -> Option<&'a str> {
        let ChatItem::User { text, .. } = item else {
            return None;
        };
        text.split_once(&format!("</context-{}>", self.marker))
            .map(|(_, msg)| msg.strip_prefix("\n\n").unwrap_or(msg))
    }

    fn display(&self, item: &mut ChatItem) {
        if let Some(msg) = self.message(item) {
            let msg = msg.to_owned();
            if let ChatItem::User { text, .. } = item {
                *text = msg;
            }
        }
    }
}

pub struct ChatLog {
    pub suggestions: bool,
    suggestion: Option<String>,
    pub(crate) handoff: Option<Handoff>,
    pending: bool,
    buf: ItemBuffer,
    pub(crate) prefix: Vec<ChatItem>,
    pub busy: bool,
    pub approvals: Vec<ChatApproval>,
    background: usize,
    pub ready: bool,
    session_id: String,
    sink: Sink,
    live: bool,
    secrets: Vec<String>,
}

const MASK: &str = "••••••";

fn mask_item(item: ChatItem, secrets: &[String]) -> ChatItem {
    if secrets.is_empty() {
        return item;
    }
    let m = |s: String| secrets.iter().fold(s, |s, x| s.replace(x.as_str(), MASK));
    match item {
        ChatItem::Tool {
            id,
            name,
            summary,
            detail,
            output,
            status,
            images,
            time,
        } => ChatItem::Tool {
            id,
            name,
            summary: m(summary),
            detail: m(detail),
            output: output.map(m),
            status,
            images,
            time,
        },
        ChatItem::User { id, text, images } => ChatItem::User {
            id,
            text: m(text),
            images,
        },
        ChatItem::Assistant { id, text } => ChatItem::Assistant { id, text: m(text) },
        ChatItem::Reasoning { id, text } => ChatItem::Reasoning { id, text: m(text) },
        ChatItem::Notice { id, text, tone } => ChatItem::Notice {
            id,
            text: m(text),
            tone,
        },
    }
}

pub type SharedLog = Arc<Mutex<ChatLog>>;

impl ChatLog {
    pub fn new(session_id: &str, sink: Sink) -> Self {
        Self {
            suggestions: false,
            suggestion: None,
            handoff: None,
            pending: false,
            buf: ItemBuffer::new(),
            prefix: Vec::new(),
            busy: false,
            approvals: Vec::new(),
            background: 0,
            ready: false,
            session_id: session_id.into(),
            sink,
            live: true,
            secrets: Vec::new(),
        }
    }

    /// A log nobody listens to, for history read on the side.
    pub fn detached(session_id: &str) -> Self {
        Self {
            live: false,
            ..Self::new(session_id, Arc::new(|_| {}))
        }
    }

    /// Only parsed windows leave the daemon. Never forward a raw provider payload to clients.
    pub fn context(&self, used: Option<u64>, limit: Option<u64>, reset: bool) {
        if reset || used.is_some() || limit.is_some() {
            (self.sink)(ChatEvent::Context {
                session_id: self.session_id.clone(),
                used,
                limit,
                reset,
            });
        }
    }

    pub(crate) fn provider_ready(&self,provider:String,remote:Option<String>,model_id:Option<String>,model:Option<String>){
        (self.sink)(ChatEvent::ProviderReady{session_id:self.session_id.clone(),provider,remote,model_id,model});
    }

    pub(crate) fn provider_limits(&self, provider:String, windows:Vec<saturn_base::protocol::UsageWindow>, overage_enabled:Option<bool>){
        (self.sink)(ChatEvent::ProviderLimits{session_id:self.session_id.clone(),provider,windows,overage_enabled});
    }

    pub fn plan_limits(&self, provider: &'static str, data: Value) {
        (self.sink)(ChatEvent::PlanLimits {
            session_id: self.session_id.clone(),
            provider,
            data,
        });
    }

    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    pub fn items(&self) -> &[ChatItem] {
        self.buf.items()
    }

    pub fn state(&self) -> ChatState {
        ChatState {
            suggestions: self.suggestions,
            suggestion: self.suggestion.clone(),
            session_id: self.session_id.clone(),
            items: self.buf.items().to_vec(),
            busy: self.busy,
            approvals: self.approvals.clone(),
            background: self.background,
            ready: self.ready,
        }
    }

    /// Ignore the resumed thread's older turns, already represented in the shared timeline.
    pub fn reset_history(&mut self, mut items: Vec<ChatItem>) {
        if let Some(h) = &self.handoff {
            let mut merged = h.items.clone();
            let start = items.iter().position(|item| h.message(item).is_some());
            self.pending = start.is_none();
            if let Some(start) = start {
                h.display(&mut items[start]);
                merged.extend(items.into_iter().skip(start));
            }
            items = merged;
        }
        self.reset(items);
    }

    pub(crate) fn provider_marker(&self)->Option<&str>{
        self.handoff.as_ref().map(|h|h.marker.as_str())
    }

    pub(crate) fn provider_items(&self)->&[ChatItem] {
        let skip=self.prefix.len()+self.handoff.as_ref().map_or(0,|h|h.items.len());
        self.items().get(skip..).unwrap_or_default()
    }

    pub(crate) fn restore_provider(&mut self,mut items:Vec<ChatItem>){
        // A stored Saturn item has already had the handoff preamble removed.
        if let Some(h)=&self.handoff {
            self.pending=!items.iter().any(|i|matches!(i,ChatItem::User{..}));
            let mut merged=h.items.clone();
            merged.append(&mut items);
            items=merged;
        }
        self.reset(items);
    }

    pub(crate) fn prepare(&mut self, text: &mut String) {
        if self.pending
            && let Some(h) = &self.handoff
        {
            text.insert_str(0, &h.prefix());
            self.pending = false;
        }
    }

    pub fn reset(&mut self, items: Vec<ChatItem>) {
        self.suggestion = None;
        self.buf.clear();
        self.buf.clock = None;
        for it in self.prefix.iter().cloned().chain(items) {
            self.buf.upsert(mask_item(it, &self.secrets));
        }
        self.ready = true;
        (self.sink)(ChatEvent::Reset(self.state()));
    }

    pub fn notice(&mut self, text: &str, tone: Tone) {
        let id = format!("notice-{}-{}", now_ms(), self.buf.items().len());
        self.upsert(ChatItem::Notice {
            id,
            text: text.into(),
            tone,
        });
    }

    // Suggestions are provisional UI state. They never enter the transcript or start a turn.
    pub fn set_suggestions(&mut self, enabled: bool) {
        if enabled == self.suggestions {
            return;
        }
        self.suggestions = enabled;
        self.suggestion = None;
        self.emit_suggestion();
    }
    fn emit_suggestion(&self) {
        (self.sink)(ChatEvent::Suggestion {
            session_id: self.session_id.clone(),
            enabled: self.suggestions,
            text: self.suggestion.clone(),
        });
    }
    pub fn suggest(&mut self, text: &str) {
        let text = text.trim();
        if !self.suggestions
            || self.busy
            || !self.approvals.is_empty()
            || text.is_empty()
            || text.len() > 2048
            || text.chars().any(char::is_control)
            || self.secrets.iter().any(|secret| text.contains(secret))
        {
            return;
        }
        self.suggestion = Some(text.to_string());
        self.emit_suggestion();
    }

    pub fn set_busy(&mut self, busy: bool) {
        if busy == self.busy {
            return;
        }
        self.busy = busy;
        if busy {
            self.suggestion = None;
        }
        if !busy {
            self.approvals.clear();
        }
        self.status();
    }

    pub fn background(&self) -> usize {
        self.background
    }

    pub fn set_background(&mut self, n: usize) {
        if n != self.background {
            self.background = n;
            self.status();
        }
    }

    pub fn ask(&mut self, a: ChatApproval) {
        self.approvals.retain(|x| x.id != a.id);
        self.approvals.push(a);
        self.status();
    }

    /// Keeps a secret the user typed out of what the chat shows from now on; the agent itself still has it.
    pub fn hide(&mut self, secret: &str) {
        if !secret.is_empty() && !self.secrets.iter().any(|s| s == secret) {
            self.secrets.push(secret.into());
        }
    }

    pub fn answered(&mut self, id: &str) {
        self.approvals.retain(|x| x.id != id);
        self.status();
    }

    fn status(&self) {
        (self.sink)(ChatEvent::Status {
            session_id: self.session_id.clone(),
            busy: self.busy,
            approvals: self.approvals.clone(),
            background: self.background,
        });
    }

    /// Plain text of the conversation, for settle notes and search.
    pub fn text(&self) -> String {
        self.buf
            .items()
            .iter()
            .map(|it| match it {
                ChatItem::User { text, images, .. } => {
                    let n = images.as_ref().map_or(0, |i| i.len());
                    let imgs = if n > 0 {
                        format!("[{n} image{}]", if n > 1 { "s" } else { "" })
                    } else {
                        String::new()
                    };
                    let parts: Vec<&str> = [text.as_str(), imgs.as_str()]
                        .into_iter()
                        .filter(|s| !s.is_empty())
                        .collect();
                    format!("> {}", parts.join(" "))
                }
                ChatItem::Assistant { text, .. } => text.clone(),
                ChatItem::Tool { name, summary, .. } => format!("[{name}] {summary}"),
                ChatItem::Notice { text, .. } => format!("({text})"),
                ChatItem::Reasoning { .. } => String::new(),
            })
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n")
    }
}

impl Items for ChatLog {
    fn get(&self, id: &str) -> Option<&ChatItem> {
        self.buf.get(id)
    }

    fn upsert(&mut self, mut item: ChatItem) {
        if let Some(h) = &self.handoff {
            h.display(&mut item);
        }
        let id = item.id().to_string();
        self.buf.clock = self.live.then(now_ms);
        self.buf.upsert(mask_item(item, &self.secrets));
        if let Some(it) = self.buf.get(&id) {
            (self.sink)(ChatEvent::Item {
                session_id: self.session_id.clone(),
                item: it.clone(),
            });
        }
    }

    fn append(&mut self, id: &str, text: &str) -> Option<&ChatItem> {
        let text = self
            .secrets
            .iter()
            .fold(text.to_string(), |s, x| s.replace(x.as_str(), MASK));
        self.buf.append(id, &text)?;
        (self.sink)(ChatEvent::Delta {
            session_id: self.session_id.clone(),
            item_id: id.into(),
            text,
        });
        self.buf.get(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switching_without_sending_preserves_missing_context() {
        let user = |text: &str| ChatItem::User {
            id: "1".into(),
            text: text.into(),
            images: None,
        };
        let first = Handoff::new(vec![user("first")], None, "a", "b", false);
        let items = vec![user("first"), user("second")];
        let back = Handoff::new(items.clone(), Some(first), "b", "a", true);
        let away = Handoff::new(items.clone(), Some(back), "a", "c", false);
        let again = Handoff::new(items, Some(away), "c", "a", true);
        assert!(again.prefix().contains("second"));
        assert!(!again.prefix().contains("first"));
        let mut log = ChatLog::detached("test");
        let wire = user(&format!("{}third", again.prefix()));
        log.handoff = Some(again);
        log.reset_history(vec![user("first"), wire.clone()]);
        assert_eq!(log.text(), "> first\n\n> second\n\n> third");
        log.upsert(wire);
        assert_eq!(log.text(), "> first\n\n> second\n\n> third");
    }

    #[test]
    fn keeps_the_end_of_long_output() {
        let mut b = ItemBuffer::new();
        b.upsert(ChatItem::Tool {
            id: "t".into(),
            name: "Shell".into(),
            summary: "".into(),
            detail: "".into(),
            output: Some("x".repeat(OUTPUT_LIMIT)),
            status: ToolStatus::Running,
            images: vec![],
            time: ToolTime::default(),
        });
        b.append("t", "yz");
        let Some(ChatItem::Tool {
            output: Some(o), ..
        }) = b.get("t")
        else {
            panic!("no tool")
        };
        assert!(o.starts_with('…') && o.ends_with("yz"));
        assert_eq!(o.chars().count(), OUTPUT_LIMIT + 1);
        assert!(b.append("missing", "x").is_none());
    }

    #[test]
    fn times_live_tool_calls_but_not_replayed_ones() {
        let tool = |status| ChatItem::Tool {
            id: "t".into(),
            name: "Shell".into(),
            summary: "".into(),
            detail: "".into(),
            output: None,
            status,
            images: vec![],
            time: ToolTime::default(),
        };
        let time = |log: &ChatLog| match log.get("t") {
            Some(ChatItem::Tool { time, .. }) => *time,
            _ => panic!("no tool"),
        };
        let mut log = ChatLog::new("s", Arc::new(|_| {}));
        log.upsert(tool(ToolStatus::Running));
        let began = time(&log);
        assert!(began.started_at.is_some() && began.ended_at.is_none());
        log.upsert(tool(ToolStatus::Done));
        let ended = time(&log);
        assert_eq!(ended.started_at, began.started_at);
        assert!(ended.ended_at >= ended.started_at);
        log.reset(log.items().to_vec());
        assert_eq!(time(&log), ended);

        let mut replay = ChatLog::detached("s");
        replay.upsert(tool(ToolStatus::Done));
        assert_eq!(time(&replay), ToolTime::default());
    }

    #[test]
    fn emits_and_writes_text() {
        let seen: Arc<Mutex<Vec<ChatEvent>>> = Arc::default();
        let s = seen.clone();
        let mut log = ChatLog::new("s1", Arc::new(move |e| s.lock().unwrap().push(e)));
        log.reset(vec![ChatItem::User {
            id: "u".into(),
            text: "hi".into(),
            images: Some(vec!["a.png".into(), "b.png".into()]),
        }]);
        log.upsert(ChatItem::Assistant {
            id: "a".into(),
            text: "he".into(),
        });
        log.append("a", "llo");
        log.set_busy(true);
        log.ask(ChatApproval {
            id: "1".into(),
            title: "t".into(),
            detail: "".into(),
            ..Default::default()
        });
        log.set_busy(false);
        assert!(log.approvals.is_empty());
        assert_eq!(log.text(), "> hi [2 images]\n\nhello");
        let names: Vec<&str> = seen
            .lock()
            .unwrap()
            .iter()
            .filter_map(|e| e.wire().map(|w| w.0))
            .collect();
        assert_eq!(
            names,
            [
                "chat.reset",
                "chat.item",
                "chat.delta",
                "chat.status",
                "chat.status",
                "chat.status"
            ]
        );
    }

    #[test]
    fn suggestions_are_temporary_and_skip_busy_or_sensitive_text() {
        let mut log = ChatLog::detached("s");
        log.suggest("disabled");
        assert!(log.suggestion.is_none());
        log.set_suggestions(true);
        log.hide("private");
        log.suggest("use private data");
        assert!(log.suggestion.is_none());
        log.suggest("run tests");
        assert_eq!(log.suggestion.as_deref(), Some("run tests"));
        assert!(log.text().is_empty());
        log.set_busy(true);
        log.suggest("late arrival");
        assert!(log.suggestion.is_none());
    }

    #[test]
    fn hides_secrets_the_user_answered_with() {
        let mut log = ChatLog::detached("s");
        log.hide("sk-123");
        log.upsert(ChatItem::Tool {
            id: "t".into(),
            name: "AskUserQuestion".into(),
            summary: "".into(),
            detail: "".into(),
            output: Some("\"Token?\"=\"sk-123\"".into()),
            status: ToolStatus::Done,
            images: vec![],
            time: ToolTime::default(),
        });
        log.upsert(ChatItem::Assistant {
            id: "a".into(),
            text: "got ".into(),
        });
        log.append("a", "sk-123");
        assert_eq!(log.text(), "[AskUserQuestion] \n\ngot ••••••");
        let Some(ChatItem::Tool { output, .. }) = log.get("t") else {
            panic!()
        };
        assert_eq!(output.as_deref(), Some("\"Token?\"=\"••••••\""));
    }
}
