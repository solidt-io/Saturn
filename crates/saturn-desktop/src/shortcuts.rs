//! Register only while the user has requested global capture controls. The
//! compositor owns key assignment. A registration never starts a recording.
use crate::UserEvent;
use ashpd::desktop::global_shortcuts::{GlobalShortcuts, NewShortcut, Shortcut};
use futures_util::StreamExt;
use serde_json::json;
use std::sync::Mutex;
use tao::event_loop::EventLoopProxy;
use tokio::sync::oneshot;

static CONTROL: Mutex<Option<oneshot::Sender<()>>> = Mutex::new(None);
const STOP: &str = "saturn-stop-recording";
const DRAW: &str = "saturn-toggle-drawing";

pub fn disable() {
    if let Some(tx) = CONTROL.lock().unwrap().take() {
        let _ = tx.send(());
    }
}

fn action(session: &str, from: &str, id: &str) -> Option<&'static str> {
    if session != from {
        return None;
    }
    match id {
        STOP => Some("stop"),
        DRAW => Some("toggleDraw"),
        _ => None,
    }
}

fn labels(keys: &[Shortcut]) -> String {
    keys.iter()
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
        .join(" · ")
}

pub fn enable(proxy: EventLoopProxy<UserEvent>, id: u64) {
    let (tx, rx) = oneshot::channel();
    let mut slot = CONTROL.lock().unwrap();
    if slot.as_ref().is_some_and(|s| !s.is_closed()) {
        let _ = proxy.send_event(UserEvent::Reply(
            id,
            Err("Global controls already requested".into()),
        ));
        return;
    }
    *slot = Some(tx);
    std::thread::spawn(move || {
        let mut pending = true;
        let result = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(anyhow::Error::from)
            .and_then(|rt| {
                rt.block_on(async {
                    // A new connection belongs to this runtime. A process-wide cached
                    // connection would stop receiving signals after the first disable.
                    let bus = ashpd::zbus::Connection::session().await?;
                    run(
                        bus,
                        |event| {
                            let _ = proxy.send_event(event);
                        },
                        id,
                        rx,
                        &mut pending,
                    )
                    .await
                })
            });
        if pending {
            let error = result
                .err()
                .map(|e| format!("Global shortcuts unavailable: {e}"))
                .unwrap_or_else(|| "Shortcut request cancelled".into());
            let _ = proxy.send_event(UserEvent::Reply(id, Err(error)));
        } else if result.is_err() {
            let _ = proxy.send_event(UserEvent::Emit(
                "capture",
                json!({"event":"shortcutsClosed"}),
            ));
        }
    });
}

async fn run(
    bus: ashpd::zbus::Connection,
    mut emit: impl FnMut(UserEvent),
    id: u64,
    mut cancel: oneshot::Receiver<()>,
    pending: &mut bool,
) -> anyhow::Result<()> {
    let portal = GlobalShortcuts::with_connection(bus).await?;
    let session = portal.create_session(Default::default()).await?;
    let handle = serde_json::to_value(&session)?;
    let handle = handle
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("Missing portal session"))?;
    let mut closed = session.receive_closed().await?;
    let mut events = portal.receive_activated().await?;
    let mut changes = portal.receive_shortcuts_changed().await?;
    let keys = [
        NewShortcut::new(STOP, "Stop the current Saturn recording").preferred_trigger("CTRL+ALT+r"),
        NewShortcut::new(DRAW, "Toggle drawing on the selected Saturn capture")
            .preferred_trigger("CTRL+ALT+SHIFT+d"),
    ];
    let listen = async {
        let bound = portal
            .bind_shortcuts(&session, &keys, None, Default::default())
            .await?
            .response()?;
        let description = labels(bound.shortcuts());
        anyhow::ensure!(
            !description.is_empty(),
            "No shortcuts assigned by the desktop"
        );
        *pending = false;
        emit(UserEvent::Reply(id, Ok(json!(description))));
        loop {
            tokio::select! {
                Some(event) = events.next() => {
                    if let Some(name) = action(handle,event.session_handle().as_str(),event.shortcut_id()) {
                        emit(UserEvent::Emit("capture",json!({"event":name})));
                    }
                }
                Some(change) = changes.next() => {
                    if change.session_handle().as_str() == handle {
                        let description = labels(change.shortcuts());
                        anyhow::ensure!(!description.is_empty(), "Bindings removed");
                        emit(UserEvent::Emit("capture",json!({"event":"shortcutsChanged","description":description})));
                    }
                }
                else => anyhow::bail!("Shortcut service stopped"),
            }
        }
    };
    let result = tokio::select! {
        _ = &mut cancel => Ok(()),
        _ = closed.next() => Err(anyhow::anyhow!("Desktop closed the shortcut session")),
        result = listen => result,
    };
    let _ = session.close().await;
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_handles_own_stop_and_drawing_actions() {
        assert_eq!(action("/mine", "/mine", STOP), Some("stop"));
        assert_eq!(action("/mine", "/mine", DRAW), Some("toggleDraw"));
        assert_eq!(action("/mine", "/other", STOP), None);
        assert_eq!(action("/mine", "/mine", "start"), None);
    }
}

#[cfg(test)]
mod portal_test;
