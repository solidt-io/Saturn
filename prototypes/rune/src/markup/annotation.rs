//! Text and targeted erasure for editable chat attachments. Each undo entry
//! owns only the added or removed stroke, never another image.
use super::*;
use rune_ui::{TextStyle, text::TextSystem};
use std::{collections::VecDeque, sync::Arc};

const HISTORY: usize = 100;
const MAX_MARKS: usize = 256;

#[derive(Clone, Copy, PartialEq)]
pub enum Ink {
    Draw(Tool),
    Label,
    Erase,
}

pub struct Board {
    pub mark: Markup,
    pub ink: Ink,
    pub width: f32,
    drawing: bool,
    past: VecDeque<Edit>,
    future: VecDeque<Edit>,
}

enum Edit {
    Remove(usize),
    Insert(usize, Stroke),
}

impl Edit {
    fn apply(self, marks: &mut Vec<Stroke>) -> Self {
        match self {
            Self::Remove(i) => Self::Insert(i, marks.remove(i)),
            Self::Insert(i, item) => {
                marks.insert(i, item);
                Self::Remove(i)
            }
        }
    }
}

impl Board {
    pub fn new(source: RgbaImage) -> Self {
        let mut mark = Markup::new(source);
        mark.color = 0xef4444;
        Self {
            mark,
            ink: Ink::Draw(Tool::Pen),
            width: 4.,
            drawing: false,
            past: VecDeque::new(),
            future: VecDeque::new(),
        }
    }

    fn record(&mut self, change: Edit) {
        self.future.clear();
        if self.past.len() >= HISTORY {
            self.past.pop_front();
        }
        self.past.push_back(change);
    }

    pub fn can_step(&self, redo: bool) -> bool {
        !self.drawing
            && if redo {
                !self.future.is_empty()
            } else {
                !self.past.is_empty()
            }
    }

    pub fn step(&mut self, redo: bool) {
        if self.drawing {
            return;
        }
        let (from, to) = if redo {
            (&mut self.future, &mut self.past)
        } else {
            (&mut self.past, &mut self.future)
        };
        if let Some(action) = from.pop_back() {
            to.push_back(action.apply(&mut self.mark.strokes));
            self.mark.redraw();
        }
    }

    pub fn dirty(&self) -> bool {
        !self.drawing && !self.mark.strokes.is_empty()
    }

    pub fn drag(&mut self, d: &Drag) -> Result<(), String> {
        if d.phase == Phase::Down {
            let at = [
                (d.x / d.w.max(1.)).clamp(0., 1.),
                (d.y / d.h.max(1.)).clamp(0., 1.),
            ];
            if self.ink == Ink::Erase {
                self.erase(at, d.w, d.h);
                return Ok(());
            }
            if self.mark.strokes.len() >= MAX_MARKS {
                return Err("Apply your changes before adding more than 256 marks.".into());
            }
            match self.ink {
                Ink::Label => return self.label(at, d.w),
                Ink::Erase => return Ok(()),
                Ink::Draw(tool) => {
                    self.mark.tool = tool;
                    self.drawing = true;
                }
            }
        }
        if self.drawing {
            self.mark.stroke(d, self.width);
            if d.phase == Phase::Up {
                self.drawing = false;
                if !d.cancelled() {
                    self.record(Edit::Remove(self.mark.strokes.len() - 1));
                }
            }
        }
        Ok(())
    }

    fn erase(&mut self, at: [f32; 2], w: f32, h: f32) {
        if let Some(index) = self
            .mark
            .strokes
            .iter()
            .rposition(|stroke| stroke.hit(at, w, h))
        {
            let item = self.mark.strokes.remove(index);
            self.record(Edit::Insert(index, item));
            self.mark.redraw();
        }
    }

    fn label(&mut self, at: [f32; 2], width: f32) -> Result<(), String> {
        let text = self.mark.note.text.trim();
        if text.is_empty() {
            return Err("Type a label before placing it.".into());
        }
        if text.chars().count() > 250 || text.contains(['\r', '\n']) {
            return Err("Use a single line of up to 250 characters.".into());
        }
        let base = self.mark.original.width();
        let size = (self.width * 5. * base as f32 / width.max(1.)).clamp(8., 64.);
        let image = caption(text, size, self.mark.color, base)?;
        let index = self.mark.strokes.len();
        let at = [
            at[0],
            (at[1] - image.height() as f32 / self.mark.original.height() as f32).max(0.),
        ];
        let end = [
            at[0] + image.width() as f32 / base as f32,
            at[1] + image.height() as f32 / self.mark.original.height() as f32,
        ];
        self.mark.strokes.push(Stroke {
            expires: None,
            tool: Tool::Pen,
            color: self.mark.color,
            width: self.width / width.max(1.),
            pts: vec![at, end],
            bitmap: Some((base, Arc::new(image))),
        });
        self.record(Edit::Remove(index));
        self.mark.redraw();
        Ok(())
    }

    /// Keep a detached copy for the PNG worker, leaving the editable preview
    /// available if encoding fails or the finished file exceeds 5 MiB.
    pub fn encode(&self) -> impl FnOnce() -> Result<Vec<u8>, String> + Send + 'static + use<> {
        let mut image = self.mark.original.clone();
        let strokes = self.mark.strokes.clone();
        move || {
            for stroke in strokes {
                stroke.paint(&mut image);
            }
            png(&image)
        }
    }
}

impl Stroke {
    fn hit(&self, p: [f32; 2], w: f32, h: f32) -> bool {
        let point = |[x, y]: [f32; 2]| [x * w, y * h];
        let p = point(p);
        let Some(&first) = self.pts.first() else {
            return false;
        };
        let a = point(first);
        let b = point(*self.pts.last().unwrap());
        if self.bitmap.is_some() || self.tool == Tool::Mask {
            return (a[0].min(b[0])..=a[0].max(b[0])).contains(&p[0])
                && (a[1].min(b[1])..=a[1].max(b[1])).contains(&p[1]);
        }
        let near = |a: [f32; 2], b: [f32; 2]| {
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let t = (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / (dx * dx + dy * dy).max(0.01))
                .clamp(0., 1.);
            (p[0] - a[0] - t * dx).hypot(p[1] - a[1] - t * dy) <= self.width * w / 2. + 5.
        };
        match self.tool {
            Tool::Box => {
                near(a, [b[0], a[1]])
                    || near([b[0], a[1]], b)
                    || near(b, [a[0], b[1]])
                    || near([a[0], b[1]], a)
            }
            Tool::Arrow => {
                let angle = (b[1] - a[1]).atan2(b[0] - a[0]);
                let len = (self.width * w * 3.5).min((b[0] - a[0]).hypot(b[1] - a[1]) * 0.6);
                near(a, b)
                    || [-0.5, 0.5].iter().any(|d| {
                        near(
                            b,
                            [
                                b[0] - len * (angle + d).cos(),
                                b[1] - len * (angle + d).sin(),
                            ],
                        )
                    })
            }
            _ => {
                near(a, a)
                    || self
                        .pts
                        .windows(2)
                        .any(|pair| near(point(pair[0]), point(pair[1])))
            }
        }
    }
}

/// Shape with the same fonts used by the desktop and cache the actual ink
/// coverage, so exported labels and the preview use the same glyphs.
fn caption(text: &str, size: f32, color: u32, max_width: u32) -> Result<RgbaImage, String> {
    let mut system = TextSystem::default();
    for font in crate::style::FONTS {
        system.add_static_font_bytes(font);
    }
    let (sans, mono) = crate::style::FAMILIES;
    system.set_families(sans, mono);
    let mut quads = Vec::new();
    let radius = (size / 10.).round().clamp(1., 4.) as i32;
    let padding = radius as f32 + 2.;
    system.glyphs(
        text,
        TextStyle::new(size, 600.),
        1.,
        [padding, padding],
        &mut quads,
    );
    let width = quads
        .iter()
        .map(|q| q.rect[0] + q.rect[2] + padding)
        .fold(1., f32::max)
        .ceil() as u32;
    let height = quads
        .iter()
        .map(|q| q.rect[1] + q.rect[3] + padding)
        .fold(1., f32::max)
        .ceil() as u32;
    if width > max_width || height > 128 {
        return Err(
            "The label is wider than this image. Use a smaller brush or shorter text.".into(),
        );
    }
    let mut pixels = RgbaImage::new(width, height);
    let mut mask = Vec::new();
    let mut bounds = vec![0u8; width as usize * height as usize];
    for quad in &quads {
        let Some((w, h)) = system.copy_glyph_mask(quad, &mut mask) else {
            return Err("This font cannot be exported to PNG. Try a different label.".into());
        };
        let (left, top) = (quad.rect[0].round() as i32, quad.rect[1].round() as i32);
        for y in 0..h {
            for x in 0..w {
                let (u, v) = ((left + x as i32) as u32, (top + y as i32) as u32);
                if u < width && v < height {
                    let alpha = &mut bounds[(v * width + u) as usize];
                    *alpha = (*alpha).max(mask[(y * w + x) as usize]);
                }
            }
        }
    }
    if !bounds.iter().any(|a| *a > 0) {
        return Err("This label has no drawable glyphs.".into());
    }
    let [_, r, g, b] = color.to_be_bytes();
    let outline = if (r as u16 * 3 + g as u16 * 6 + b as u16) < 480 {
        Rgba([255, 255, 255, 220])
    } else {
        Rgba([0, 0, 0, 160])
    };
    for (index, alpha) in bounds.iter().enumerate() {
        if *alpha < 48 {
            continue;
        }
        let (x, y) = (index as i32 % width as i32, index as i32 / width as i32);
        for v in -radius..=radius {
            for u in -radius..=radius {
                if u * u + v * v <= radius * radius
                    && let Some(px) = pixels.get_pixel_mut_checked((x + u) as u32, (y + v) as u32)
                {
                    *px = outline;
                }
            }
        }
    }
    use image::Pixel;
    for (px, a) in pixels.pixels_mut().zip(bounds) {
        px.blend(&Rgba([r, g, b, a]));
    }
    Ok(pixels)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn text_with_non_ascii_glyphs_is_baked_into_the_png_and_erasable() {
        let mut b = Board::new(RgbaImage::new(700, 300));
        b.mark.note.replace_text("Ønsker ændret");
        b.label([0.1, 0.5], 700.).unwrap();
        let png = b.encode()().unwrap();
        let image = decode_bytes(&png, ImageFormat::Png).unwrap();
        assert!(image.pixels().any(|px| px[0] > 180 && px[3] > 200));
        assert_eq!(image, b.mark.render());
        b.erase([0.12, 0.48], 700., 300.);
        assert!(!b.dirty());
        b.step(false);
        assert_eq!(b.mark.render(), image);
        b.step(true);
        assert!(!b.dirty());
    }
}
