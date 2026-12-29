//! Provider limits also affect unopened threads. Keep one snapshot per host.
//! Events can arrive while a snapshot is outstanding and take precedence over it.
use super::*;

#[derive(Default)]
pub(super) struct Host {
    ids: HashSet<String>,
    pending: Option<u64>,
    newer: HashSet<String>,
}

impl Host {
    fn begin(&mut self, ticket: u64) {
        self.pending = Some(ticket);
        self.newer.clear();
    }

    fn set(&mut self, id: &str, value: bool) -> bool {
        if self.pending.is_some() {
            self.newer.insert(id.into());
        }
        if value {
            self.ids.insert(id.into())
        } else {
            self.ids.remove(id)
        }
    }

    fn complete(&mut self, ticket: u64, reply: crate::client::Reply) {
        if self.pending != Some(ticket) {
            return;
        }
        self.pending = None;
        let newer = std::mem::take(&mut self.newer);
        if let Some(mut rows) = reply
            .ok()
            .and_then(|v| serde_json::from_value::<HashSet<String>>(v).ok())
        {
            rows.retain(|id| !newer.contains(id));
            rows.extend(self.ids.intersection(&newer).cloned());
            self.ids = rows;
        }
    }
}

pub(crate) fn limited(s: &State, id: &str) -> bool {
    s.chat
        .limits
        .get(s.machine(id))
        .is_some_and(|host| host.ids.contains(id))
}

pub(crate) fn sync_limits(s: &mut State, machine: &str) {
    let host = machine.to_owned();
    let ticket = s.sequence;
    s.chat.limits.entry(host.clone()).or_default().begin(ticket);
    s.request(machine, "chat.limited", json!({}), move |s, result, _| {
        let Some(flags) = s.chat.limits.get_mut(&host) else {
            return;
        };
        let active = s.active.as_deref();
        let before = active.is_some_and(|id| flags.ids.contains(id));
        flags.complete(ticket, result);
        if active.is_some_and(|id| before != flags.ids.contains(id))
            && active.is_some_and(|id| s.machine(id) == host)
        {
            resume(s, None);
        }
    });
}

pub(crate) fn forget_limit(s: &mut State, machine: &str, id: &str) {
    if let Some(host) = s.chat.limits.get_mut(machine) {
        host.set(id, false);
    }
}

pub(super) fn changed(s: &mut State, machine: &str, id: &str, value: bool) {
    if s.chat
        .limits
        .entry(machine.into())
        .or_default()
        .set(id, value)
        && s.active.as_deref() == Some(id)
        && s.machine(id) == machine
    {
        if let Some(thread) = s.chat.threads.get_mut(id) {
            thread.resume["retryAt"] = Value::Null;
        }
        resume(s, None);
    }
}

pub(super) fn resume(s: &mut State, mode: Option<&str>) {
    if !current(s).is_some_and(|t| t.ready) {
        return;
    }
    let ticket = s.sequence;
    current_mut(s).resume_ticket = ticket;
    request(
        s,
        "chat.resume",
        mode.map_or_else(|| json!({}), |m| json!({"mode":m})),
        move |s, v, _| {
            let thread = current_mut(s);
            if thread.resume_ticket == ticket {
                thread.resume = v;
            }
        },
    );
}

pub(super) fn caption(s: &State, thread: &Thread) -> Option<String> {
    if !super::limited(s, s.active.as_deref()?) {
        return None;
    }
    let Some(at) = thread.resume["retryAt"]
        .as_i64()
        .and_then(chrono::DateTime::from_timestamp_millis)
    else {
        return Some("Limited · Provider usage limit".into());
    };
    let what = if matches!(thread.resume["mode"].as_str(), Some("once" | "night")) {
        "Retry"
    } else {
        "Reset / retry"
    };
    Some(format!(
        "Limited · {what} {}",
        at.with_timezone(&chrono::Local).format("%b %-d, %H:%M")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn snapshot_preserves_newer_events_and_ignores_stale_replies() {
        let mut host = Host::default();
        host.set("past", true);
        host.begin(1);
        host.begin(2);
        host.set("cleared", false);
        host.set("later", true);
        host.complete(1, Ok(json!(["stale"])));
        assert!(host.ids.contains("past"));
        host.complete(2, Ok(json!(["cleared", "active"])));
        assert_eq!(host.ids, HashSet::from(["later".into(), "active".into()]));
        host.begin(3);
        host.complete(3, Err("Offline".into()));
        assert!(host.ids.contains("active"));
        host.begin(4);
        host.complete(4, Ok(json!([])));
        assert!(host.ids.is_empty());
    }
}
