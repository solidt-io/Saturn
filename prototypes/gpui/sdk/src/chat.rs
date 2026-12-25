use gpui::SharedString;
use saturn_base::protocol::{ChatApproval, ChatItem, Tone, ToolStatus};
use serde_json::Value;

use crate::store::rows;

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    User {
        images: usize,
    },
    Assistant,
    Reasoning,
    Tool {
        name: SharedString,
        summary: SharedString,
        detail: SharedString,
        status: ToolStatus,
    },
    Notice(Tone),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: SharedString,
    pub kind: Kind,
    /// What was said, or a tool's output.
    pub text: SharedString,
}

impl From<ChatItem> for Item {
    fn from(it: ChatItem) -> Self {
        let (id, kind, text) = match it {
            ChatItem::User { id, text, images } => {
                let images = images.map_or(0, |i| i.len());
                (id, Kind::User { images }, text)
            }
            ChatItem::Assistant { id, text } => (id, Kind::Assistant, text),
            ChatItem::Reasoning { id, text } => (id, Kind::Reasoning, text),
            ChatItem::Tool {
                id,
                name,
                summary,
                detail,
                output,
                status,
            } => {
                let kind = Kind::Tool {
                    name: name.into(),
                    summary: summary.into(),
                    detail: detail.into(),
                    status,
                };
                (id, kind, output.unwrap_or_default())
            }
            ChatItem::Notice { id, text, tone } => (id, Kind::Notice(tone), text),
        };
        Self {
            id: id.into(),
            kind,
            text: text.into(),
        }
    }
}

/// A message that saturnd has not confirmed yet.
#[derive(Clone, Debug, PartialEq)]
pub struct Queued {
    pub id: u64,
    pub text: SharedString,
}

#[derive(Default)]
pub struct Chat {
    pub items: Vec<Item>,
    pub approvals: Vec<ChatApproval>,
    pub busy: bool,
    /// False while the conversation is still being loaded.
    pub ready: bool,
    /// Sent in order, one each time the agent is done.
    pub queue: Vec<Queued>,
    /// The first in the queue is on its way.
    pub sending: bool,
    /// Sending failed, perhaps after saturnd got the message, so the queue waits for the user.
    pub held: bool,
    pub(crate) fresh: bool,
    pub(crate) loading: bool,
}

/// What chat.get answers and chat.reset sends.
pub(crate) struct State {
    items: Vec<Item>,
    approvals: Vec<ChatApproval>,
    busy: bool,
    ready: bool,
}

impl State {
    pub(crate) fn parse(v: &Value) -> Self {
        Self {
            items: rows::<ChatItem>(&v["items"]).into_iter().map(Item::from).collect(),
            approvals: rows(&v["approvals"]),
            busy: v["busy"] == true,
            ready: v["ready"] == true,
        }
    }
}

impl Chat {
    pub(crate) fn reset(&mut self, s: State) {
        self.items = s.items;
        self.approvals = s.approvals;
        self.busy = s.busy;
        self.ready = s.ready;
        self.fresh = true;
    }

    /// Streamed items are nearly always at the end.
    fn find(&mut self, id: &str) -> Option<&mut Item> {
        self.items.iter_mut().rev().find(|i| i.id == id)
    }

    pub(crate) fn put(&mut self, item: Item) {
        match self.find(&item.id) {
            Some(old) => *old = item,
            None => self.items.push(item),
        }
    }

    pub(crate) fn grow(&mut self, id: &str, text: &str) {
        if let Some(it) = self.find(id) {
            it.text = format!("{}{text}", it.text).into();
        }
    }
}
