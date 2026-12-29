use super::*;
use crate::state::{ChatRead, Followup, decode, sequence};

struct Reading<'a> {
    client: &'a Workspace,
    stamp: &'a Stamp,
    id: &'a str,
    ticket: u64,
}

impl Drop for Reading<'_> {
    fn drop(&mut self) {
        let mut memory = self.client.0.lock();
        if let Ok(route) = memory.route(self.stamp)
            && route
                .reading
                .get(self.id)
                .is_some_and(|r| r.ticket == self.ticket)
        {
            route.reading.remove(self.id);
            drop(memory);
            self.client.0.notify();
        }
    }
}

struct Sending<'a>(&'a Workspace, &'a Target);

impl Drop for Sending<'_> {
    fn drop(&mut self) {
        self.0.0.lock().sending.remove(self.1);
        self.0.0.notify();
    }
}

impl Workspace {
    pub fn chat(&self, target: &Target) -> Option<Chat> {
        self.0
            .lock()
            .routes
            .get(&target.machine)?
            .view
            .chats
            .get(&target.session)
            .cloned()
    }

    /// Fetch history and subscribe to this chat. The server owns the process.
    /// The same subscription is refreshed after a connection loss.
    pub async fn open_chat(&self, target: &Target) -> ClientResult<Chat> {
        let stamp = self.0.lock().stamp(&target.machine)?;
        let mut changes = self.subscribe();
        match self.fetch_chat(&stamp, &target.session, true).await {
            Err(ClientError::Busy) => {
                // Reconnect or another view may already be loading this
                // history. Join that read without issuing a duplicate RPC.
                timeout(WAIT, async {
                    loop {
                        {
                            let mut memory = self.0.lock();
                            let route = memory.route(&stamp)?;
                            if !route.reading.contains_key(&target.session) {
                                return route
                                    .view
                                    .chats
                                    .get(&target.session)
                                    .cloned()
                                    .ok_or(ClientError::Busy);
                            }
                        }
                        changes.changed().await.map_err(|_| ClientError::Offline)?;
                    }
                })
                .await
                .map_err(|_| ClientError::Timeout)?
            }
            other => other,
        }
    }

    pub(super) async fn fetch_chat(
        &self,
        stamp: &Stamp,
        id: &str,
        open: bool,
    ) -> ClientResult<Chat> {
        let ticket = sequence();
        let _read = Reading {
            client: self,
            stamp,
            id,
            ticket,
        };
        let session = id.to_string();
        let (chat, dirty) = self
            .exchange(
                stamp,
                "chat.get",
                json!({"id":id}),
                false,
                |route| {
                    route.require("chat")?;
                    if route.session(id)?.view != "chat" {
                        return Err(ClientError::Unsupported("session is in terminal view"));
                    }
                    if route.reading.contains_key(id) {
                        return Err(ClientError::Busy);
                    }
                    if open {
                        route.watching.insert(id.into());
                    }
                    if !route.watching.contains(id) {
                        return Err(ClientError::Stale);
                    }
                    route.reading.insert(
                        id.into(),
                        ChatRead {
                            ticket,
                            dirty: false,
                        },
                    );
                    Ok(())
                },
                move |memory, stamp, value| {
                    let route = memory.route(stamp)?;
                    let read = route
                        .reading
                        .get(&session)
                        .filter(|r| r.ticket == ticket)
                        .ok_or(ClientError::Stale)?;
                    let dirty = read.dirty;
                    let mut chat: Chat = decode(value, "chat.get")?;
                    if chat.session_id != session {
                        return Err(ClientError::Invalid("chat session ID"));
                    }
                    if dirty && let Some(live) = route.view.live.get(&session) {
                        chat.busy = live.busy;
                        chat.approvals = live.approvals.clone();
                        chat.background = live.background;
                    }
                    route.reading.remove(&session);
                    route.chat(chat.clone());
                    Ok((chat, dirty))
                },
            )
            .await?;
        if dirty {
            self.schedule(vec![Followup::Chat(stamp.clone(), id.into())]);
        }
        Ok(chat)
    }

    /// Release local history. Approvals remain discoverable for all sessions.
    pub fn close_chat(&self, target: &Target) {
        if let Some(route) = self.0.lock().routes.get_mut(&target.machine) {
            route.watching.remove(&target.session);
            route.reading.remove(&target.session);
            route.scheduled.remove(&target.session);
            route.view.chats.remove(&target.session);
        }
        self.0.notify();
    }

    pub async fn send(&self, target: &Target, text: &str) -> ClientResult<()> {
        self.send_images(target, text, &[]).await
    }

    pub async fn send_images(
        &self,
        target: &Target,
        text: &str,
        images: &[ImageUpload],
    ) -> ClientResult<()> {
        self.send_checked(target, text, images, None).await
    }

    /// Deliver one queued text message only to the same open, idle chat.
    /// Capture MachineState::project_revision when arming the queue. A
    /// reconnect or project change invalidates that decision. The guard
    /// runs under the same lock as the outbound request. Never retries.
    pub async fn send_if_idle(
        &self,
        target: &Target,
        text: &str,
        project_revision: u64,
    ) -> ClientResult<()> {
        self.send_checked(target, text, &[], Some(project_revision))
            .await
    }

    async fn send_checked(
        &self,
        target: &Target,
        text: &str,
        images: &[ImageUpload],
        idle_revision: Option<u64>,
    ) -> ClientResult<()> {
        if text.trim().is_empty() && images.is_empty() {
            return Err(ClientError::Invalid("empty message"));
        }
        let stamp = {
            let mut memory = self.0.lock();
            let stamp = memory.stamp(&target.machine)?;
            if !memory.sending.insert(target.clone()) {
                return Err(ClientError::Busy);
            }
            stamp
        };
        let _sending = Sending(self, target);
        self.write(
            &stamp,
            "chat.send",
            json!({"id":target.session,"text":text,"images":images}),
            |route| {
                route.require("chat")?;
                if route.session(&target.session)?.view != "chat" {
                    return Err(ClientError::Unsupported("session is in terminal view"));
                }
                if let Some(revision) = idle_revision {
                    if route.view.project_revision != revision {
                        return Err(ClientError::Stale);
                    }
                    let id = &target.session;
                    let chat = route.view.chats.get(id).ok_or(ClientError::Stale)?;
                    if !chat.ready
                        || chat.busy
                        || !chat.approvals.is_empty()
                        || !route.watching.contains(id)
                        || route.reading.contains_key(id)
                        || route.scheduled.contains(id)
                    {
                        return Err(ClientError::Busy);
                    }
                }
                Ok(())
            },
        )
        .await?;
        Ok(())
    }

    pub async fn interrupt(&self, target: &Target) -> ClientResult<()> {
        let stamp = self.0.lock().stamp(&target.machine)?;
        self.write(
            &stamp,
            "chat.interrupt",
            json!({"id":target.session}),
            |route| {
                route.require("chat")?;
                route.session(&target.session)?;
                Ok(())
            },
        )
        .await?;
        Ok(())
    }

    pub fn pending(&self, target: &Target) -> Vec<PendingApproval> {
        self.0
            .lock()
            .routes
            .get(&target.machine)
            .map(|r| r.pending(target))
            .unwrap_or_default()
    }

    /// The exact pending handle must still exist. Repeated taps and replies
    /// from old sockets cannot answer a newly issued question with the same ID.
    pub async fn approve(&self, pending: &PendingApproval, decision: Decision) -> ClientResult<()> {
        if !pending.approval.questions.is_empty() {
            return Err(ClientError::Invalid("use answer for a question"));
        }
        self.resolve(
            pending,
            "chat.approve",
            json!({"id":pending.target.session,
            "approval":pending.approval.id,"decision":decision}),
        )
        .await
    }

    /// Secret question IDs are derived from the pending request. This client
    /// retains neither the answers nor a draft of the answer.
    pub async fn answer(&self, pending: &PendingApproval, answers: &Answers) -> ClientResult<()> {
        let questions = &pending.approval.questions;
        if questions.is_empty()
            || answers
                .keys()
                .any(|id| !questions.iter().any(|q| q.id == *id))
        {
            return Err(ClientError::Invalid("question ID"));
        }
        let secret: Vec<_> = questions
            .iter()
            .filter(|q| q.secret)
            .map(|q| &q.id)
            .collect();
        self.resolve(
            pending,
            "chat.answer",
            json!({"id":pending.target.session,
            "approval":pending.approval.id,"answers":answers,"secret":secret}),
        )
        .await
    }

    async fn resolve(
        &self,
        pending: &PendingApproval,
        method: &str,
        params: Value,
    ) -> ClientResult<()> {
        let stamp = self.0.lock().stamp(&pending.target.machine)?;
        let mut submitted = false;
        let result = self
            .write(&stamp, method, params, |route| {
                route.submit(pending, true)?;
                submitted = true;
                Ok(())
            })
            .await;
        // A definite refusal lets the same question be answered again.
        // An ambiguous submission waits for reconciliation, never auto-retry.
        if submitted
            && result.is_err()
            && result != Err(ClientError::Uncertain)
            && let Ok(route) = self.0.lock().route(&stamp)
        {
            let _ = route.submit(pending, false);
        }
        self.0.notify();
        result.map(drop)
    }

    /// A draft is local to this instance. Supply saved drafts explicitly
    /// after restoring credentials in the platform's secure storage.
    pub fn set_draft(&self, target: &Target, text: &str) -> ClientResult<()> {
        if target.machine.pairing != self.direct().pairing
            || target.session.is_empty()
            || text.len() > 256 * 1024
        {
            return Err(ClientError::Invalid("draft target or size"));
        }
        if text.is_empty() {
            self.0.lock().drafts.remove(target);
        } else {
            self.0
                .lock()
                .drafts
                .insert(target.clone(), (sequence(), text.to_owned()));
        }
        self.0.notify();
        Ok(())
    }

    pub fn drafts(&self) -> Vec<Draft> {
        self.0
            .lock()
            .drafts
            .iter()
            .map(|(target, (_, text))| Draft {
                target: target.clone(),
                text: text.clone(),
            })
            .collect()
    }

    pub async fn send_draft(&self, target: &Target) -> ClientResult<()> {
        let (revision, text) = self
            .0
            .lock()
            .drafts
            .get(target)
            .cloned()
            .ok_or(ClientError::Invalid("missing draft"))?;
        self.send(target, &text).await?;
        let mut memory = self.0.lock();
        if memory
            .drafts
            .get(target)
            .is_some_and(|(v, _)| *v == revision)
        {
            memory.drafts.remove(target);
        }
        drop(memory);
        self.0.notify();
        Ok(())
    }
}
