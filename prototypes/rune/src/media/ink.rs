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
use std::sync::{Arc, Mutex};

mod native;

#[derive(Clone, Default)]
pub(super) struct Bridge(Arc<Mutex<Shared>>);

#[derive(Default)]
struct Shared {
    rect: Option<(String, [i32; 4])>,
    requested: bool,
    still: Option<RgbaImage>,
    layer: Arc<Layer>,
}

impl Bridge {
    pub fn wayland(&self, name: String, rect: [i32; 4]) {
        self.0.lock().unwrap().rect = Some((name, rect));
    }

    pub fn composite(&self, frame: &mut RgbaImage) {
        let (request, layer) = {
            let mut shared = self.0.lock().unwrap();
            (std::mem::take(&mut shared.requested), shared.layer.clone())
        };
        if request {
            // Use one unmodified frame for the preview. The UI never reads a
            // different window or has to open a second capture stream.
            let mut image = frame.clone();
            for px in image.pixels_mut() {
                px.0.swap(0, 2);
                px.0[3] = 255;
            }
            self.0.lock().unwrap().still = Some(image);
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
    waiting: bool,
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
        self.overlay.as_ref().is_some_and(|window| window.active) || self.waiting
    }

    pub fn interact(&mut self) {
        self.waiting = false;
        if let Some(window) = &mut self.overlay {
            window.input(false);
        }
    }

    pub fn expire(&mut self) {
        if let Some(canvas) = &mut self.preview
            && canvas.mark.expire(Instant::now())
        {
            self.bridge.set(&canvas.mark);
        }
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
    } else if drawing.waiting {
        drawing.interact();
    } else {
        drawing.waiting = true;
        drawing.bridge.0.lock().unwrap().requested = true;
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
    drawing.expire();
    if !drawing.waiting || record.stopping {
        return false;
    }
    let (still, placement) = {
        let mut shared = drawing.bridge.0.lock().unwrap();
        (shared.still.take(), shared.rect.clone())
    };
    let (color, width) = (drawing.color, drawing.width);
    if let Some((name, rect)) = placement {
        drawing.waiting = false;
        if let Some(app) = s.media.app.clone() {
            match native::open(
                app,
                drawing.bridge.clone(),
                s.theme.clone(),
                name,
                rect,
                (color, width),
            ) {
                Ok(window) => drawing.overlay = Some(window),
                Err(message) => s.error = Some(message),
            }
        }
        return true;
    }
    if let Some(still) = still {
        drawing.waiting = false;
        if s.media.sheet.is_some() {
            return false;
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
    false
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

pub(super) fn key(s: &mut State, event: &KeyEvent) -> bool {
    if event.mods.ctrl
        && event.mods.alt
        && (event.is_command('r')
            || matches!(&event.key,Key::Text(c) if c.eq_ignore_ascii_case("r")))
    {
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
