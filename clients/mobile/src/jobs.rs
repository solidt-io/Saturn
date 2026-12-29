//! One networking runtime for all paired machines. UI callbacks only consume
//! coalesced changes and apply typed command results on Rune's own thread.
use crate::{State, secure::Saved};
use rune_ui::{Waker, credentials::Credentials};
use saturn_client::Workspace;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};
use tokio::{
    runtime::{Builder, Handle},
    sync::watch,
};

type Completion = Box<dyn FnOnce(&mut State) + Send>;

#[derive(Clone)]
struct Sink {
    tx: mpsc::Sender<Completion>,
    wake: Waker,
    queued: Arc<AtomicBool>,
}

impl Sink {
    fn send(&self, action: impl FnOnce(&mut State) + Send + 'static) {
        if self.tx.send(Box::new(action)).is_ok() {
            (self.wake)();
        }
    }

    fn changed(&self) {
        if !self.queued.swap(true, Ordering::AcqRel) {
            let queued = self.queued.clone();
            self.send(move |state| {
                queued.store(false, Ordering::Release);
                state.refresh();
            });
        }
    }
}

pub struct Jobs {
    vault: Credentials,
    runtime: Handle,
    sink: Sink,
    rx: mpsc::Receiver<Completion>,
    saves: watch::Sender<Option<Saved>>,
}

impl Jobs {
    pub fn start(wake: Waker, store: Credentials) -> Result<Self, std::io::Error> {
        let (tx, rx) = mpsc::channel();
        let sink = Sink {
            tx,
            wake,
            queued: Arc::default(),
        };
        let (saves, mut changes) = watch::channel::<Option<Saved>>(None);
        let rt = Builder::new_current_thread().enable_all().build()?;
        let runtime = rt.handle().clone();
        let events = sink.clone();
        let vault = store.clone();
        std::thread::Builder::new()
            .name("saturn-mobile".into())
            .spawn(move || {
                // Keychain access can block. Read it before connecting and write
                // sequentially on a blocking worker so older drafts never win.
                let initial = Saved::load(&store);
                events.send(move |s| s.loaded(initial));
                rt.block_on(async move {
                    while changes.changed().await.is_ok() {
                        tokio::time::sleep(Duration::from_millis(180)).await;
                        let Some(state) = changes.borrow_and_update().clone() else {
                            continue;
                        };
                        let vault = store.clone();
                        let result = tokio::task::spawn_blocking(move || state.write(&vault))
                            .await
                            .unwrap_or(Err("Unable to save private profiles."));
                        if let Err(message) = result {
                            events.send(move |s| s.storage_error = Some(message));
                        } else {
                            events.send(|s| s.storage_error = None);
                        }
                    }
                });
            })?;
        Ok(Self {
            vault,
            runtime,
            sink,
            rx,
            saves,
        })
    }

    pub fn persist(&self, saved: &Saved) {
        self.saves.send_replace(Some(saved.clone()));
    }

    pub fn retry(&self) {
        let vault = self.vault.clone();
        self.run(
            async move { tokio::task::spawn_blocking(move || Saved::load(&vault)).await },
            |state, result| {
                if !state.unlocked {
                    state.loaded(result.unwrap_or(Err("Unable to read private profiles.")));
                }
            },
        );
    }

    pub fn background(
        &self,
        work: impl Future<Output = ()> + Send + 'static,
    ) -> tokio::task::JoinHandle<()> {
        self.runtime.spawn(work)
    }

    pub fn run<R: Send + 'static>(
        &self,
        work: impl Future<Output = R> + Send + 'static,
        finish: impl FnOnce(&mut State, R) + Send + 'static,
    ) {
        let sink = self.sink.clone();
        self.runtime.spawn(async move {
            let result = work.await;
            sink.send(move |s| finish(s, result));
        });
    }

    pub fn watch(&self, ui: &Workspace) {
        let mut changes = ui.subscribe();
        let sink = self.sink.clone();
        self.runtime.spawn(async move {
            while changes.changed().await.is_ok() {
                sink.changed();
            }
        });
    }

    pub fn next(&self) -> Option<Completion> {
        self.rx.try_recv().ok()
    }
}
