//! Transparent compositor layer for Hyprland. Placement comes from the
//! recorder's resolved geometry at start, never the current pointer.
use super::*;
use rune_ui::{
    AppHandle, Availability, Chord, DisplayTarget, KeyPolicy, OverlayHandle, OverlayInput,
    OverlayLevel, OverlayOptions, OverlayPlacement, OverlaySpec,
};

struct Glass {
    canvas: Canvas,
    theme: Appearance,
    app: AppHandle<State>,
    bridge: Bridge,
    active: bool,
    stop: Option<Chord>,
}

impl Glass {
    fn notify(&self, action: fn(&mut State)) {
        let bridge = self.bridge.clone();
        self.app.update(move |s, tx| {
            if s.media
                .recording
                .as_ref()
                .is_some_and(|r| Arc::ptr_eq(&r.drawing.bridge.0, &bridge.0))
            {
                action(s);
                tx.request_poll();
            }
        });
    }
}

pub(super) struct Window {
    handle: OverlayHandle<Glass>,
    shortcut: String,
    pub active: bool,
}

impl Drop for Window {
    fn drop(&mut self) {
        self.handle.close();
    }
}

impl Window {
    // The overlay has a separate input loop. Keep it synchronized with
    // key changes in the owner, including unbinding Stop entirely.
    pub fn shortcut(&mut self, hint: &str) {
        if self.shortcut != hint {
            self.shortcut = hint.to_owned();
            let stop = Chord::parse(&hint.to_ascii_lowercase()).ok();
            self.handle.update(move |layer, _| layer.stop = stop);
        }
    }

    pub fn input(&mut self, active: bool) {
        self.active = active;
        self.handle.update(move |layer, _| layer.active = active);
        if active {
            self.handle.set_input(OverlayInput::All);
            self.handle.request_keys();
        } else {
            self.handle.release_keys();
            self.handle.set_input(OverlayInput::None);
        }
    }
}

fn interact(s: &mut State) {
    if let Some(record) = &mut s.media.recording {
        record.drawing.interact();
    }
}

fn action(state: &mut Glass, choice: Choice) {
    match choice {
        Choice::Interact => state.notify(interact),
        Choice::Stop => state.notify(|s| stop(s, false)),
        _ => state.canvas.edit(choice),
    }
}

fn key(state: &mut Glass, event: &KeyEvent, tx: &mut Tx) -> bool {
    if event.key == Key::Escape {
        action(state, Choice::Interact);
    } else if state
        .stop
        .as_ref()
        .is_some_and(|stop| stop.matches_tx(event, tx))
    {
        action(state, Choice::Stop);
    } else if event.is_command('z') {
        action(
            state,
            if event.mods.shift {
                Choice::Redo
            } else {
                Choice::Undo
            },
        );
    } else {
        return false;
    }
    true
}

fn view(state: &Glass, cx: &mut Cx<Glass>) -> El {
    let (w, h) = cx.window_size();
    let mut surface = el().size(w, h).pixels(&state.canvas.mark.pixels);
    if state.active {
        let tools = controls(&state.canvas, &state.theme, action)
            .padding(6.)
            .radius(12.)
            .fill(c(state.theme.elevated))
            .group_opacity(0., 1.);
        surface = surface
            .on_drag(|layer: &mut Glass, drag, _| {
                if layer.canvas.draw(drag) {
                    layer.notify(mark);
                }
            })
            .child(
                el().pin(Some(0.), None, Some(0.), Some(0.))
                    .h(54.)
                    .padding(6.)
                    .hover_group()
                    .hit()
                    .child(tools),
            );
    }
    surface
}

pub(super) fn open(
    app: AppHandle<State>,
    bridge: Bridge,
    theme: Appearance,
    name: String,
    rect: [i32; 4],
    brush: (u32, f32),
    shortcut: &str,
) -> Result<Window, String> {
    let id = rune_ui::displays()
        .into_iter()
        .find(|screen| screen.name.as_deref() == Some(&name))
        .and_then(|screen| screen.id)
        .ok_or_else(|| {
            format!("Rune could not match the recorded display {name}. Continue with Mark instead.")
        })?;
    let [x, y, width, height] = rect.map(|v| v as f32);
    if width < 146. || height < 84. {
        return Err("Use Mark or select a larger area for drawing.".into());
    }
    let parent = app.clone();
    let stop = Chord::parse(&shortcut.to_ascii_lowercase()).ok();
    let handle = app.overlay(move || {
        let spec = OverlaySpec::new("Saturn drawing", (width, height), view)
            .options(OverlayOptions {
                display: DisplayTarget::Id(id),
                placement: Some(OverlayPlacement::Rect {
                    x,
                    y,
                    width,
                    height,
                }),
                level: OverlayLevel::AboveStatus,
                input: OverlayInput::All,
                keys: KeyPolicy::OnDemand,
                exclude_from_capture: false,
                ..Default::default()
            })
            .on_key(key)
            .poll(|state, now, tx| {
                tx.wake_at(now + 0.25);
                state.canvas.mark.expire(Instant::now())
            })
            .on_availability(|layer, availability, _| {
                if availability == Availability::Unavailable {
                    layer.notify(|s| {
                        if let Some(record) = &mut s.media.recording {
                            record.drawing.overlay = None;
                        }
                        s.error =
                            Some("Drawing layer unavailable. Continue with Mark instead.".into());
                    });
                }
            });
        let scale = (1000. / width.max(height)).min(1.);
        let image = RgbaImage::new(
            (width * scale).max(1.) as u32,
            (height * scale).max(1.) as u32,
        );
        (
            spec,
            Glass {
                canvas: Canvas::new(image, brush.0, brush.1),
                theme,
                app: parent,
                bridge,
                active: true,
                stop,
            },
        )
    });
    handle.show();
    handle.request_keys();
    Ok(Window {
        handle,
        shortcut: shortcut.into(),
        active: true,
    })
}
