//! Keep stateful UI completions on the Rune thread. Workers only receive
//! the member, wire payload and one-shot reply channel.
use super::*;
use serde_json::Value;
use std::{
    collections::HashMap,
    sync::mpsc::{self, Receiver, Sender},
};

pub(super) type Result = std::result::Result<Value, String>;
type Finish = Box<dyn FnOnce(&mut State, Result, &mut Tx)>;
type Answer = (u64, Result);

pub(super) struct Requests {
    pub wake: Option<Waker>,
    seq: u64,
    send: Sender<Answer>,
    receive: Receiver<Answer>,
    pending: HashMap<u64, Finish>,
}

impl Default for Requests {
    fn default() -> Self {
        let (send, receive) = mpsc::channel();
        Self {
            wake: None,
            seq: 0,
            send,
            receive,
            pending: HashMap::new(),
        }
    }
}

impl Requests {
    pub fn clear(&mut self) {
        self.pending.clear();
        (self.send, self.receive) = mpsc::channel();
    }

    fn take(&mut self) -> Option<(Finish, Result)> {
        while let Ok((id, result)) = self.receive.try_recv() {
            if let Some(done) = self.pending.remove(&id) {
                return Some((done, result));
            }
        }
        None
    }
}

pub(super) fn post(
    s: &mut State,
    member: Member,
    resource: Resource,
    params: Value,
    tx: &mut Tx,
    finish: impl FnOnce(&mut State, Result, &mut Tx) + 'static,
) {
    schedule(
        s,
        tx,
        move |done| member.request(resource, params, done),
        finish,
    )
}

pub(super) fn schedule(
    s: &mut State,
    tx: &mut Tx,
    start: impl FnOnce(Box<dyn FnOnce(Result) + Send>) -> std::result::Result<(), String>,
    finish: impl FnOnce(&mut State, Result, &mut Tx) + 'static,
) {
    let calls = &mut s.requests;
    if calls.pending.len() >= 8 {
        finish(
            s,
            Err("Wait for the current requests to finish.".into()),
            tx,
        );
        return;
    }
    calls.seq += 1;
    let id = calls.seq;
    let (send, wake) = (calls.send.clone(), calls.wake.clone());
    if let Err(e) = start(Box::new(move |result| {
        if send.send((id, result)).is_ok()
            && let Some(wake) = wake
        {
            wake();
        }
    })) {
        finish(s, Err(e), tx);
        return;
    }
    calls.pending.insert(id, Box::new(finish));
    tx.request_poll();
}

pub(super) fn drain(s: &mut State, tx: &mut Tx) -> bool {
    let mut dirty = false;
    while let Some((done, answer)) = s.requests.take() {
        done(s, answer, tx);
        dirty = true;
    }
    if !s.requests.pending.is_empty() {
        tx.wake_at(tx.clock() + 0.25);
    }
    dirty
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn logout_disconnects_stale_completions_while_preserving_sequence_numbers() {
        let mut calls = Requests::default();
        calls.seq = 5;
        let old = calls.send.clone();
        calls
            .pending
            .insert(5, Box::new(|_, _, _| panic!("stale completion")));
        old.send((5, Err("queued".into()))).unwrap();
        calls.clear();
        assert_eq!(calls.seq, 5);
        assert!(calls.pending.is_empty() && calls.take().is_none());
        assert!(old.send((5, Err("late".into()))).is_err());
    }
}
