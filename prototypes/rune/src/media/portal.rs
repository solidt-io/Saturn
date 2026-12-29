//! Optional Linux desktop portal. A portal never starts a capture or opens
//! the microphone. Registration is explicit, window scoped and revocable.
use super::{
    platform,
    worker::{Task, Worker},
};
use anyhow::{Context, Result, ensure};
use ashpd::desktop::{
    global_shortcuts::{GlobalShortcuts, NewShortcut, Shortcut},
    screenshot::{ScreenshotOptions, ScreenshotProxy},
};
use futures_util::StreamExt;
use image::RgbaImage;
use rune_ui::Waker;
use std::{
    future::Future,
    sync::mpsc::{self, Receiver},
    time::Duration,
};

const STOP: &str = "saturn-stop-recording";
const DRAW: &str = "saturn-draw-recording";

fn run<T>(worker: &Worker, future: impl Future<Output = Result<T>>) -> Result<T> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    rt.block_on(async{
        tokio::select!{
            answer=future=>answer,
            _=async{while !worker.cancelled(){tokio::time::sleep(Duration::from_millis(60)).await;}}=>anyhow::bail!("Cancelled"),
        }
    })
}

pub(super) fn screenshot(worker: &Worker) -> Result<RgbaImage> {
    let uri = run(worker, async {
        tokio::time::timeout(Duration::from_secs(120), async {
            let bus = ashpd::zbus::Connection::session().await?;
            let proxy = ScreenshotProxy::with_connection(bus).await?;
            let options = ScreenshotOptions::default()
                .set_modal(true)
                .set_interactive(true);
            let image = proxy.screenshot(None, options).await?.response()?;
            Ok::<_, anyhow::Error>(image.uri().as_str().to_owned())
        })
        .await
        .context("Desktop screenshot request timed out")?
    })?;
    let url = url::Url::parse(&uri)?;
    ensure!(
        url.scheme() == "file" && url.host_str().is_none(),
        "Expected a local screenshot"
    );
    let path = url
        .to_file_path()
        .map_err(|_| anyhow::anyhow!("Invalid screenshot path"))?;
    platform::image(&path)
}

pub(super) enum Event {
    Ready(String),
    Stop,
    Draw,
}

pub(super) struct Keys {
    job: Task<()>,
    events: Receiver<Event>,
    pub label: String,
}

fn labels(list: &[Shortcut]) -> Result<String> {
    let description = list
        .iter()
        .filter_map(|key| {
            let name = match key.id() {
                STOP => "Stop",
                DRAW => "Draw",
                _ => return None,
            };
            let trigger = key.trigger_description().trim();
            (!trigger.is_empty()).then(|| format!("{name} {trigger}"))
        })
        .collect::<Vec<_>>()
        .join(" · ");
    ensure!(!description.is_empty(), "No global shortcuts assigned");
    Ok(description)
}

impl Keys {
    pub fn request(wake: Option<Waker>) -> Self {
        let (sender, events) = mpsc::sync_channel(32);
        let job = Task::spawn(wake.clone(), move |worker| {
            run(worker, async move {
                let emit = |event| {
                    let _ = sender.try_send(event);
                    if let Some(wake) = &wake {
                        wake();
                    }
                };
                let bus = ashpd::zbus::Connection::session().await?;
                let portal = GlobalShortcuts::with_connection(bus).await?;
                let session = portal.create_session(Default::default()).await?;
                let handle = serde_json::to_value(&session)?;
                let handle = handle.as_str().context("Missing portal session")?;
                let mut closed = session.receive_closed().await?;
                let mut activations = portal.receive_activated().await?;
                let mut changes = portal.receive_shortcuts_changed().await?;
                let requests = [
                    NewShortcut::new(STOP, "Stop the current Saturn recording")
                        .preferred_trigger("CTRL+ALT+r"),
                    NewShortcut::new(DRAW, "Toggle drawing in the current Saturn recording")
                        .preferred_trigger("CTRL+ALT+SHIFT+d"),
                ];
                let bound = portal
                    .bind_shortcuts(&session, &requests, None, Default::default())
                    .await?
                    .response()?;
                emit(Event::Ready(labels(bound.shortcuts())?));
                loop {
                    tokio::select! {
                        _=closed.next()=>anyhow::bail!("Desktop closed the shortcut session"),
                        Some(event)=activations.next()=>{
                            if event.session_handle().as_str()==handle {
                                match event.shortcut_id(){STOP=>emit(Event::Stop),DRAW=>emit(Event::Draw),_=>{}}
                            }
                        }
                        Some(event)=changes.next()=>{
                            if event.session_handle().as_str()==handle {
                                emit(Event::Ready(labels(event.shortcuts())?));
                            }
                        }
                    }
                }
            })
        });
        Self {
            job,
            events,
            label: "Waiting for desktop…".into(),
        }
    }

    pub fn poll(&mut self) -> Result<Option<Event>> {
        if let Some(result) = self.job.poll() {
            result.context("Global controls unavailable")?;
        }
        Ok(self.events.try_recv().ok())
    }
}
