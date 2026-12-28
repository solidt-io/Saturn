//! Resume only after a provider limit error, never after ordinary failures or approvals.
use crate::{core::Core, util::now};
use saturn_base::protocol::{ChatItem, SessionStatus, SessionView, Tone};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
pub struct Request {
    id: String,
    mode: Option<String>,
}

fn limited(item: &ChatItem) -> bool {
    let ChatItem::Notice {
        text,
        tone: Tone::Error,
        ..
    } = item
    else {
        return false;
    };
    let msg = text.to_ascii_lowercase();
    [
        "usage limit",
        "hit your limit",
        "hit your claude limit",
        "usage_limit_reached",
        "rate limit reached",
        "rate_limit_exceeded",
        "session limit",
        "weekly limit",
    ]
    .iter()
    .any(|key| msg.contains(key))
}

pub fn observe(c: &Core, sid: &str, item: &ChatItem) {
    let key = format!("limited:{sid}");
    if limited(item) {
        c.store
            .set(&key, &json!({"item": item.id(), "at": now()}).to_string());
    } else if matches!(item, ChatItem::User { .. }) {
        c.store.del(&key);
    } else {
        return;
    }
    c.emit(
        "chat.limited",
        &json!({"sessionId":sid,"limited":limited(item)}),
    );
}

pub async fn settings(c: &Core, req: Request) -> anyhow::Result<Value> {
    let s = c.session(&req.id)?;
    let key = format!("resume:{}", s.id);
    let waiting = format!("limited:{}", s.id);
    if let Some(mode) = req.mode {
        match mode.as_str() {
            "off" => c.store.del(&key),
            "once" | "night" => c.store.set(&key, &mode),
            _ => anyhow::bail!("unknown resume mode"),
        }
    }
    let pending = c
        .store
        .get(&waiting)
        .and_then(|v| serde_json::from_str::<Value>(&v).ok());
    let mut at = None;
    if let Some(mut pending) = pending {
        at = pending["reset"].as_i64();
        if at.is_none() {
            let since = pending["at"].as_i64().unwrap_or_default();
            let usage = c.usage(false).await;
            at = usage
                .plans
                .iter()
                .filter(|p| Some(&p.provider) == s.agent.as_ref())
                .flat_map(|p| &p.windows)
                .filter(|w| w.used >= 100.0)
                .filter_map(|w| w.resets_at)
                .filter(|t| *t > since)
                .max();
            // Providers sometimes omit the reset. Back off and check again after a failed retry.
            let reset = at.unwrap_or(since + 30 * 60_000);
            at = Some(reset);
            pending["reset"] = json!(reset);
            let db = c.store.conn();
            db.execute(
                "update kv set value=? where key=? and json_extract(value,'$.item')=?",
                rusqlite::params![pending.to_string(), waiting, pending["item"].as_str()],
            )?;
        }
    }
    Ok(json!({"mode": c.store.get(&key).unwrap_or_else(|| "off".into()), "retryAt": at}))
}

pub async fn tick(c: &Core) {
    for (key, _) in c.store.entries("limited:") {
        let id = &key["limited:".len()..];
        let mode = format!("resume:{id}");
        if c.store.get(&mode).is_none() {
            continue;
        }
        let Ok(status) = settings(
            c,
            Request {
                id: id.into(),
                mode: None,
            },
        )
        .await
        else {
            continue;
        };
        if !status["retryAt"].as_i64().is_some_and(|t| t <= now()) {
            continue;
        }
        let _guard = c.chat_lifecycle.lock().await;
        let Ok(s) = c.session(id) else { continue };
        if s.archived
            || s.settled_at.is_some()
            || s.view != SessionView::Chat
            || s.status != SessionStatus::Idle
        {
            continue;
        }
        let state = c.chat.state(&s);
        if !state.ready || state.busy || !state.approvals.is_empty() {
            continue;
        }
        let Some(raw) = c.store.get(&key) else {
            continue;
        };
        let Ok(record) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        if !state
            .items
            .last()
            .is_some_and(|item| limited(item) && Some(item.id()) == record["item"].as_str())
        {
            continue;
        }
        let Some(policy) = c.store.get(&mode) else {
            continue;
        };
        if record["reset"].as_i64() != status["retryAt"].as_i64() {
            continue;
        }
        if let Err(e) = c.send_chat_now(
            &s,
            "Continue the interrupted task from where you stopped at the usage limit.".into(),
        ).await {
            eprintln!("auto-resume {id}: {e}");
            c.store.del(&mode);
        } else if policy == "once" {
            c.store.del(&mode);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_provider_errors() {
        let error = |text: &str| ChatItem::Notice {
            id: "x".into(),
            text: text.into(),
            tone: Tone::Error,
        };
        assert!(limited(&error("You've hit your usage limit.")));
        assert!(!limited(&error("Network unavailable")));
        assert!(!limited(&ChatItem::Assistant {
            id: "x".into(),
            text: "usage limit".into()
        }));
    }
}
