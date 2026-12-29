//! Text-only messages waiting for a turn. Automatic delivery is scoped to
//! a foreground chat and a connection revision. A restored queue is paused.
use super::*;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub const MAX_PENDING: usize = 32;

#[derive(Clone, Serialize, Deserialize)]
pub struct Queued {
    pub id: String,
    pub target: Target,
    pub text: String,
    // Preserve ambiguous sends for review, even when the network worker or
    // app goes away before the result arrives. Never replay them on load.
    #[serde(default)]
    pub uncertain: bool,
}

#[derive(Default)]
pub struct Outbox {
    pub expanded: bool,
    delivery: Option<Delivery>,
}

struct Delivery {
    target: Target,
    revision: u64,
    saw_busy: bool,
}

impl Outbox {
    pub fn running(&self) -> bool {
        self.delivery.is_some()
    }
    pub fn pause(&mut self) {
        self.delivery = None;
    }
}

impl State {
    pub fn waiting(&self) -> impl Iterator<Item = &Queued> {
        self.saved
            .queue
            .iter()
            .filter(|q| Some(&q.target) == self.active())
    }

    pub fn steer(&self) -> bool {
        if self
            .active()
            .and_then(|target| self.agent_for_chat(target))
            .is_some_and(|agent| agent.provider() && !agent.has("interrupt"))
        {
            return false;
        }
        self.saved.preferences.steer.unwrap_or_else(|| {
            self.current()
                .is_some_and(|machine| machine.app["while_busy"] == "steer")
        })
    }

    fn queue_status(&self) -> Option<(&Target, u64, bool)> {
        if self.page != Page::Chat || self.hidden || self.offline || self.capture.voice.is_some() {
            return None;
        }
        let target = self.active()?;
        let machine = self.current()?;
        if machine.machine != target.machine
            || machine.connection != Connection::Ready
            || !machine
                .sessions
                .get(&target.session)
                .is_some_and(|session| session.view == "chat")
        {
            return None;
        }
        let chat = machine
            .chats
            .get(&target.session)
            .filter(|chat| chat.ready)?;
        Some((target, machine.project_revision, chat.busy))
    }

    pub fn enqueue(&mut self) {
        let Some((target, revision, busy)) = self.queue_status() else {
            return;
        };
        let target = target.clone();
        let first = self.waiting().next().is_none();
        if self.sending.contains(&target)
            || self.response.is_some()
            || self.composer.text.trim().is_empty()
        {
            return;
        }
        if self
            .photos
            .get(&target)
            .is_some_and(|photos| !photos.is_empty())
        {
            self.message = Some("Attachments stay in this draft until you send it.".into());
            return;
        }
        if self.saved.queue.len() >= MAX_PENDING {
            self.message =
                Some("The message queue is full. Send or remove a message first.".into());
            return;
        }
        let text = self.composer.text.clone();
        self.saved.set_draft(&target, "");
        self.saved.queue.push(Queued {
            id: Uuid::new_v4().to_string(),
            target: target.clone(),
            text: text.clone(),
            uncertain: false,
        });
        if let Err(message) = self.saved.bytes() {
            self.saved.queue.pop();
            self.saved.set_draft(&target, &text);
            self.message = Some(message.into());
            return;
        }
        self.message = None;
        self.composer = TextEdit::new("");
        self.persist();
        if first && busy {
            self.outbox.delivery = Some(Delivery {
                target,
                revision,
                saw_busy: true,
            });
        }
        if self.steer() && busy {
            self.interrupt();
        }
    }

    pub fn queue_change(&mut self, id: &str, action: Change) {
        let Some(target) = self.active().cloned() else {
            return;
        };
        if self.sending.contains(&target) {
            return;
        }
        let Some(position) = self
            .saved
            .queue
            .iter()
            .position(|q| q.target == target && q.id == id)
        else {
            return;
        };
        match action {
            Change::Take => {
                if !self.composer.text.is_empty()
                    || self.photos.get(&target).is_some_and(|v| !v.is_empty())
                {
                    self.message =
                        Some("Finish your current draft before editing a queued message.".into());
                    return;
                }
                let item = self.saved.queue.remove(position);
                self.composer = TextEdit::new(&item.text);
                self.saved.set_draft(&target, &item.text);
            }
            Change::Earlier => {
                if let Some(previous) = self.saved.queue[..position]
                    .iter()
                    .rposition(|q| q.target == target)
                {
                    self.saved.queue.swap(previous, position);
                }
            }
            Change::Remove => {
                self.saved.queue.remove(position);
            }
        }
        self.outbox.pause();
        if self.waiting().next().is_none() {
            self.outbox.expanded = false;
        }
        self.persist();
    }

    pub fn resume_queue(&mut self) {
        let Some((target, revision, _)) = self.queue_status() else {
            return;
        };
        if self.sending.contains(target) || self.waiting().next().is_none() {
            return;
        }
        self.outbox.delivery = Some(Delivery {
            target: target.clone(),
            revision,
            saw_busy: true,
        });
        self.outbox.expanded = false;
        self.message = None;
    }

    pub fn poll_outbox(&mut self) -> bool {
        let Some(delivery) = self.outbox.delivery.as_ref() else {
            return false;
        };
        let Some((target, revision, busy)) = self.queue_status().filter(|(target, revision, _)| {
            *target == &delivery.target && *revision == delivery.revision
        }) else {
            self.outbox.pause();
            return true;
        };
        let target = target.clone();
        if busy {
            if let Some(delivery) = &mut self.outbox.delivery {
                delivery.saw_busy = true;
            }
            return false;
        }
        if !delivery.saw_busy
            || self.sending.contains(&target)
            || self.deciding.is_some()
            || self.response.is_some()
            || self.loading.is_some()
        {
            return false;
        }
        let (Some(client), Some(jobs)) = (self.owner(&target.machine), &self.jobs) else {
            return false;
        };
        if !client.pending(&target).is_empty() {
            return false;
        }
        let Some(item) = self.saved.queue.iter_mut().find(|q| q.target == target) else {
            self.outbox = Outbox::default();
            return true;
        };
        if item.uncertain {
            self.outbox.pause();
            self.outbox.expanded = true;
            self.message = Some(
                "Check the conversation first. Move this message to the draft to resend it.".into(),
            );
            return true;
        }
        item.uncertain = true;
        let id = item.id.clone();
        let text = item.text.clone();
        self.sending.insert(target.clone());
        self.persist();
        if let Some(delivery) = &mut self.outbox.delivery {
            delivery.saw_busy = false
        }
        let request = target.clone();
        jobs.run(
            async move { client.send_if_idle(&request, &text, revision).await },
            move |s, result| {
                s.sending.remove(&target);
                if result.is_ok() {
                    s.saved.queue.retain(|q| q.id != id);
                    s.persist();
                }
                if s.active() != Some(&target) {
                    return;
                }
                if let Err(error) = result {
                    s.outbox.pause();
                    s.outbox.expanded = true;
                    s.message = Some(format!("{error} Check this conversation before resending."));
                } else if s.waiting().next().is_none() {
                    s.outbox = Outbox::default();
                }
            },
        );
        true
    }
}

#[derive(Clone, Copy)]
pub enum Change {
    Earlier,
    Take,
    Remove,
}
