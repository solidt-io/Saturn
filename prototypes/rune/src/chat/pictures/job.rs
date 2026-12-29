//! Small, bounded local jobs. A slow codec cannot block redraw or keep a
//! discarded draft alive through a response channel.
use rune_ui::Waker;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    mpsc::{self, TryRecvError},
};

pub(in crate::chat) struct Job<T>(mpsc::Receiver<Result<T, String>>);
static RUNNING: AtomicUsize = AtomicUsize::new(0);

struct Permit;
impl Drop for Permit {
    fn drop(&mut self) {
        RUNNING.fetch_sub(1, Ordering::Release);
    }
}

impl<T: Send + 'static> Job<T> {
    pub(in crate::chat) fn spawn(
        wake: Option<Waker>,
        run: impl FnOnce() -> Result<T, String> + Send + 'static,
    ) -> Result<Self, String> {
        RUNNING
            .try_update(Ordering::AcqRel, Ordering::Relaxed, |n| {
                (n < 2).then_some(n + 1)
            })
            .map_err(|_| "Wait for the other attachments to finish processing, then try again.")?;
        let permit = Permit;
        let (send, receive) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("chat-images".into())
            .spawn(move || {
                let result = run();
                drop(permit);
                if send.send(result).is_ok()
                    && let Some(wake) = wake
                {
                    wake();
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self(receive))
    }

    pub(in crate::chat) fn take(&self) -> Option<Result<T, String>> {
        match self.0.try_recv() {
            Ok(value) => Some(value),
            Err(TryRecvError::Disconnected) => {
                Some(Err("Attachment worker stopped before finishing.".into()))
            }
            Err(TryRecvError::Empty) => None,
        }
    }
}
