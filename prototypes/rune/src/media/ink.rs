//! Live recording marks. A Wayland layer is visible to the compositor.
//! X11 paints straight onto the selected drawable's raw frames instead.
//! Only one path paints a recording, including when a region was selected.
use super::*;
use crate::{
    Appearance,
    markup::{Layer, Tool},
    style::{c, label},
};
use rune_ui::{Cx, Drag, El, Key, KeyEvent, Phase, col, el};
use std::sync::{Arc, Mutex, mpsc};

mod native;

#[derive(Clone, Default)]
pub(super) struct Bridge(Arc<Mutex<Shared>>);

#[derive(Default)]
struct Shared {
    rect: Option<(String, [i32; 4])>,
    started: Option<Instant>,
    requested: Option<mpsc::Sender<RgbaImage>>,
    layer: Arc<Layer>,
}

impl Bridge {
    pub fn wayland(&self, name: String, rect: [i32; 4]) {
        let mut shared = self.0.lock().unwrap();
        shared.rect = Some((name, rect));
        shared.started = Some(Instant::now());
    }

    pub fn elapsed(&self) -> Option<Duration> {
        self.0.lock().unwrap().started.map(|start| start.elapsed())
    }

    pub fn composite(&self, frame: &mut RgbaImage) {
        let (request, layer) = {
            let mut shared = self.0.lock().unwrap();
            shared.started.get_or_insert_with(Instant::now);
            (shared.requested.take(), shared.layer.clone())
        };
        if let Some(request) = request {
            // Use one unmodified frame for the preview. The UI never reads a
            // different window or has to open a second capture stream.
            let mut image = frame.clone();
            for px in image.as_chunks_mut::<4>().0 {
                px.swap(0, 2);
                px[3] = 255;
            }
            // A cancelled Draw drops its receiver. An old frame can never
            // satisfy a later request, even if cancellation raced the copy.
            let _ = request.send(image);
        }
        layer.paint(frame, Instant::now());
    }

    fn set(&self, mark: &Markup) {
        let layer = Arc::new(mark.bgra_layer());
        self.0.lock().unwrap().layer = layer;
    }
}

#[derive(Default)]
pub(super) struct Drawing {
    pub bridge: Bridge,
    color: u32,
    width: f32,
    waiting: Option<mpsc::Receiver<RgbaImage>>,
    preview: Option<Box<Canvas>>,
    overlay: Option<native::Window>,
}

impl Drawing {
    pub fn new((color, width): (u32, f32)) -> Self {
        Self {
            color,
            width,
            ..Self::default()
        }
    }
    pub fn active(&self) -> bool {
        self.overlay.as_ref().is_some_and(|window| window.active) || self.waiting.is_some()
    }

    fn request(&mut self) {
        let (sender, receiver) = mpsc::channel();
        self.bridge.0.lock().unwrap().requested = Some(sender);
        self.waiting = Some(receiver);
    }

    pub fn interact(&mut self) {
        if self.waiting.take().is_some() {
            self.bridge.0.lock().unwrap().requested = None;
        }
        if let Some(window) = &mut self.overlay {
            window.input(false);
        }
    }

    fn expire(&mut self) -> bool {
        if let Some(canvas) = &mut self.preview
            && canvas.mark.expire(Instant::now())
        {
            self.bridge.set(&canvas.mark);
            return true;
        }
        false
    }
}

struct Canvas {
    mark: Markup,
    width: f32,
    timed: bool,
}

impl Canvas {
    fn new(image: RgbaImage, color: u32, width: f32) -> Self {
        let mut mark = Markup::new(image);
        mark.color = color;
        mark.tool = Tool::Pen;
        Self {
            mark,
            width,
            timed: false,
        }
    }

    fn draw(&mut self, d: &Drag) -> bool {
        self.mark.stroke(d, self.width);
        let done = d.phase == Phase::Up && !d.cancelled();
        if done && self.timed {
            self.mark
                .highlight_last(Instant::now() + Duration::from_secs(10));
        }
        done
    }

    fn edit(&mut self, choice: Choice) {
        match choice {
            Choice::Tool(tool, timed) => {
                self.mark.tool = tool;
                self.timed = timed;
            }
            Choice::Undo => self.mark.undo(),
            Choice::Redo => self.mark.redo(),
            Choice::Clear => self.mark.clear(),
            _ => {}
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Choice {
    Tool(Tool, bool),
    Undo,
    Redo,
    Clear,
    Interact,
    Stop,
}

fn controls<S: 'static>(canvas: &Canvas, t: &Appearance, perform: fn(&mut S, Choice)) -> El {
    let mut bar = ui::line().w_full().key("media-ink-tools").scroll_x();
    use Choice::*;
    for (choice, id, title, glyph) in [
        (Interact, "interact", "Interact", "pick"),
        (Stop, "stop", "Stop", "stop"),
        (
            Choice::Tool(crate::markup::Tool::Pen, false),
            "pen",
            "Pen",
            "pencil",
        ),
        (
            Choice::Tool(crate::markup::Tool::Pen, true),
            "timed",
            "10 s",
            "clock",
        ),
        (
            Choice::Tool(crate::markup::Tool::Arrow, false),
            "arrow",
            "Arrow",
            "arrow",
        ),
        (
            Choice::Tool(crate::markup::Tool::Box, false),
            "box",
            "Box",
            "box",
        ),
        (Undo, "undo", "Undo", "undo"),
        (Redo, "redo", "Redo", "forward"),
        (Clear, "clear", "Clear", "trash"),
    ] {
        let selected = choice == Choice::Tool(canvas.mark.tool, canvas.timed);
        bar = bar.child(
            ui::button(t, format!("media-ink-{id}"), title, glyph, selected)
                .on_press(move |s: &mut S| perform(s, choice)),
        );
    }
    bar
}

pub(super) fn toggle(s: &mut State, tx: &mut Tx) {
    let Some(record) = s.media.recording.as_mut().filter(|r| !r.stopping) else {
        return;
    };
    if matches!(s.media.sheet, Some(Sheet::Drawing)) {
        s.media.dismiss();
        return;
    }
    if s.media.sheet.is_some() || s.media.voice.prompt.is_some() {
        return;
    }
    let drawing = &mut record.drawing;
    if let Some(window) = drawing.overlay.as_mut() {
        window.input(!window.active);
    } else if drawing.waiting.is_some() {
        drawing.interact();
    } else {
        drawing.request();
        tx.request_poll();
    }
}

pub(super) fn button(s: &State) -> El {
    let active = s
        .media
        .recording
        .as_ref()
        .is_some_and(|r| r.drawing.active());
    ui::button(
        &s.theme,
        "media-draw",
        if active { "Interact" } else { "Draw" },
        "pencil",
        active,
    )
    .on_press(toggle)
}

pub(super) fn poll(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    let Some(record) = s.media.recording.as_mut() else {
        return false;
    };
    let drawing = &mut record.drawing;
    if let Some(window) = &mut drawing.overlay {
        window.shortcut(s.commands.hint("recording.stop"));
    }
    let dirty = drawing.expire();
    let Some(waiting) = drawing.waiting.as_ref().filter(|_| !record.stopping) else {
        return dirty;
    };
    let placement = drawing.bridge.0.lock().unwrap().rect.clone();
    let (color, width) = (drawing.color, drawing.width);
    if let Some((name, rect)) = placement {
        drawing.interact();
        if let Some(app) = s.media.app.clone() {
            match native::open(
                app,
                drawing.bridge.clone(),
                s.theme.clone(),
                name,
                rect,
                (color, width),
                s.commands.hint("recording.stop"),
            ) {
                Ok(window) => drawing.overlay = Some(window),
                Err(message) => s.error = Some(message),
            }
        }
        return true;
    }
    if let Ok(still) = waiting.try_recv() {
        drawing.waiting = None;
        if s.media.sheet.is_some() {
            return true;
        }
        let mut canvas = Canvas::new(still, color, width);
        if let Some(last) = drawing.preview.take() {
            canvas.width = last.width;
            canvas.timed = last.timed;
            canvas.mark.inherit_marks(last.mark);
        }
        drawing.preview = Some(Box::new(canvas));
        s.media.sheet = Some(Sheet::Drawing);
        return true;
    }
    tx.wake_at(now + 0.08);
    dirty
}

fn drag(s: &mut State, d: &mut Drag, _tx: &mut Tx) {
    let Some(draw) = s.media.recording.as_mut().map(|r| &mut r.drawing) else {
        return;
    };
    let Some(canvas) = &mut draw.preview else {
        return;
    };
    let complete = canvas.draw(d);
    draw.bridge.set(&canvas.mark);
    if complete {
        mark(s);
    }
}

fn edit(s: &mut State, choice: Choice) {
    match choice {
        Choice::Interact => s.media.dismiss(),
        Choice::Stop => stop(s, false),
        _ => {
            if let Some(record) = &mut s.media.recording
                && let Some(canvas) = &mut record.drawing.preview
            {
                canvas.edit(choice);
                record.drawing.bridge.set(&canvas.mark);
            }
        }
    }
}

pub(super) fn key(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    if s.commands.binding(event, tx) == Some("recording.stop") {
        stop(s, false);
        true
    } else if event.is_command('z') {
        edit(
            s,
            if event.mods.shift {
                Choice::Redo
            } else {
                Choice::Undo
            },
        );
        true
    } else {
        false
    }
}

pub(super) fn preview(s: &State, w: f32, h: f32) -> El {
    let Some(canvas) = s
        .media
        .recording
        .as_ref()
        .and_then(|r| r.drawing.preview.as_ref())
    else {
        return el();
    };
    let [pw, ph] = canvas.mark.dimensions().map(|v| v as f32);
    let ratio = ((w - 74.).min(1156.) / pw)
        .min((h - 206.).max(100.) / ph)
        .min(1.0);
    col().w_full().gap(10.)
        .child(label("Draw on this still to mark incoming video frames. Interact returns to your desktop. Draw again to refresh the still.",12.,400.,s.theme.muted).wrap())
        .child(ui::line().w_full().center().radius(9.).fill(c(s.theme.background))
            .child(el().key("media-ink").label("Draw on the recording").size(pw*ratio,ph*ratio).pixels(&canvas.mark.pixels).on_drag(drag)))
        .child(controls(canvas,&s.theme,edit))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reopening_draw_only_accepts_a_fresh_unmarked_frame() {
        let mut drawing = Drawing::default();
        assert!(drawing.bridge.elapsed().is_none());
        drawing.request();
        let old = drawing.bridge.0.lock().unwrap().requested.take().unwrap();
        drawing.interact();
        drawing.request();
        assert!(old.send(RgbaImage::new(1, 1)).is_err());
        let mut frame = RgbaImage::from_raw(1, 1, vec![7, 8, 9, 0]).unwrap();
        drawing.bridge.composite(&mut frame);
        assert!(drawing.bridge.elapsed().is_some());
        let still = drawing.waiting.unwrap().try_recv().unwrap();
        assert_eq!(still.as_raw(), &[9, 8, 7, 255]);
        assert_eq!(frame.as_raw(), &[7, 8, 9, 0]);
    }
}
