//! Resolution-independent markup shared by device, browser and desktop screenshots.
use image::{ImageEncoder, ImageFormat, ImageReader, Rgba, RgbaImage};
use rune_ui::{Drag, Phase, Pixels, TextEdit};
use saturn_base::images::decode_b64;
use serde_json::Value;
use std::{io::Cursor, time::Instant};

pub mod annotation;
pub const COLORS: [u32; 4] = [0xff3b30, 0xffcc00, 0x0a84ff, 0x30d158];

pub fn decode(value: &Value, format: ImageFormat) -> Result<RgbaImage, String> {
    let encoded = value["data"].as_str().ok_or("Missing screen image")?;
    if encoded.len() > 48 << 20 {
        return Err("Screen image exceeds 36 MiB".into());
    }
    decode_bytes(&decode_b64(encoded), format)
}

pub fn decode_bytes(bytes: &[u8], format: ImageFormat) -> Result<RgbaImage, String> {
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(128 << 20);
    reader.limits(limits);
    reader
        .decode()
        .map(|img| img.into_rgba8())
        .map_err(|e| e.to_string())
}

#[derive(Clone, Copy, PartialEq)]
pub enum Tool {
    Arrow,
    Box,
    Pen,
    Mask,
}
#[derive(Clone)]
struct Stroke {
    expires: Option<Instant>,
    bitmap: Option<(u32, std::sync::Arc<RgbaImage>)>,
    tool: Tool,
    color: u32,
    width: f32,
    pts: Vec<[f32; 2]>,
}

pub struct Markup {
    original: RgbaImage,
    preview: RgbaImage,
    strokes: Vec<Stroke>,
    redo: Vec<Stroke>,
    pub pixels: Pixels,
    pub tool: Tool,
    pub color: u32,
    pub note: TextEdit,
}

impl Markup {
    pub fn new(original: RgbaImage) -> Self {
        let longest = original.width().max(original.height());
        let preview = if longest > 1000 {
            let size = |length: u32| (length * 1000 / longest).max(1);
            image::imageops::thumbnail(&original, size(original.width()), size(original.height()))
        } else {
            original.clone()
        };
        let pixels = Pixels::new();
        pixels.set(preview.width(), preview.height(), preview.as_raw().clone());
        Self {
            original,
            preview,
            strokes: vec![],
            redo: vec![],
            pixels,
            tool: Tool::Arrow,
            color: COLORS[0],
            note: TextEdit::default(),
        }
    }

    pub fn dimensions(&self) -> [u32; 2] {
        [self.original.width(), self.original.height()]
    }

    fn redraw(&self) {
        let mut img = self.preview.clone();
        for stroke in &self.strokes {
            stroke.paint(&mut img);
        }
        self.pixels.set(img.width(), img.height(), img.into_raw());
    }

    pub fn stroke(&mut self, drag: &Drag, width: f32) {
        let p = [
            (drag.x / drag.w.max(1.)).clamp(0., 1.),
            (drag.y / drag.h.max(1.)).clamp(0., 1.),
        ];
        if drag.phase == Phase::Down {
            self.redo.clear();
            self.strokes.push(Stroke {
                tool: self.tool,
                expires: None,
                bitmap: None,
                color: self.color,
                width: width / drag.w.max(1.),
                pts: vec![p],
            });
        } else if drag.cancelled() {
            self.strokes.pop();
        } else if let Some(stroke) = self.strokes.last_mut() {
            if stroke.tool != Tool::Pen {
                stroke.pts.truncate(1);
            }
            if stroke.pts.len() < 8192 && stroke.pts.last() != Some(&p) {
                stroke.pts.push(p);
            }
        }
        self.redraw();
    }

    #[cfg(target_os = "linux")]
    pub fn inherit_marks(&mut self, previous: Self) {
        self.strokes = previous.strokes;
        self.redo = previous.redo;
        self.tool = previous.tool;
        self.color = previous.color;
        self.redraw();
    }

    #[cfg(target_os = "linux")]
    pub fn highlight_last(&mut self, until: Instant) {
        if let Some(last) = self.strokes.last_mut() {
            last.expires = Some(until);
        }
    }

    #[cfg(target_os = "linux")]
    pub fn expire(&mut self, now: Instant) -> bool {
        let before = self.strokes.len();
        let live = |stroke: &Stroke| stroke.expires.is_none_or(|end| end > now);
        self.redo.retain(live);
        self.strokes.retain(live);
        if self.strokes.len() == before {
            return false;
        }
        self.redraw();
        true
    }

    // The encoder reads the X11 source as BGRA. Convert the brushes once per
    // edit so the worker can write onto the frame without copying its pixels.
    #[cfg(target_os = "linux")]
    pub fn bgra_layer(&self) -> Layer {
        let mut strokes = self.strokes.clone();
        for stroke in &mut strokes {
            let [_, r, g, b] = stroke.color.to_be_bytes();
            stroke.color = u32::from_be_bytes([0, b, g, r]);
        }
        Layer(strokes)
    }

    pub fn undo(&mut self) {
        if let Some(stroke) = self.strokes.pop() {
            self.redo.push(stroke);
            self.redraw();
        }
    }

    pub fn redo(&mut self) {
        if let Some(stroke) = self.redo.pop() {
            self.strokes.push(stroke);
            self.redraw();
        }
    }

    pub fn clear(&mut self) {
        self.redo.extend(self.strokes.drain(..).rev());
        self.redraw();
    }

    pub fn render(&self) -> RgbaImage {
        let mut img = self.original.clone();
        for stroke in &self.strokes {
            stroke.paint(&mut img);
        }
        img
    }

    pub fn png(&self) -> Result<Vec<u8>, String> {
        png(&self.render())
    }
}

fn png(img: &RgbaImage) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    image::codecs::png::PngEncoder::new(&mut bytes)
        .write_image(
            img,
            img.width(),
            img.height(),
            image::ExtendedColorType::Rgba8,
        )
        .map_err(|e| e.to_string())?;
    Ok(bytes)
}

#[cfg(target_os = "linux")]
#[derive(Default)]
pub struct Layer(Vec<Stroke>);

#[cfg(target_os = "linux")]
impl Layer {
    pub fn paint(&self, image: &mut RgbaImage, now: Instant) {
        for stroke in &self.0 {
            if stroke.expires.is_none_or(|end| end > now) {
                stroke.paint(image);
            }
        }
    }
}

/// Render at the target resolution. Points and line width stay proportional
/// when the full-size PNG is larger than the preview.
impl Stroke {
    fn paint(&self, img: &mut RgbaImage) {
        let w = img.width() as f32;
        let h = img.height() as f32;
        let xy = |p: [f32; 2]| [p[0] * (w - 1.), p[1] * (h - 1.)];
        let Some(&first) = self.pts.first() else {
            return;
        };
        let a = xy(first);
        if let Some((base, source)) = &self.bitmap {
            let at = (a[0].round() as i64, a[1].round() as i64);
            if *base == img.width() {
                image::imageops::overlay(img, source.as_ref(), at.0, at.1);
            } else {
                let px = |v: u32| (v * img.width() / base).max(1);
                let reduced = image::imageops::thumbnail(
                    source.as_ref(),
                    px(source.width()),
                    px(source.height()),
                );
                image::imageops::overlay(img, &reduced, at.0, at.1);
            }
            return;
        }
        let b = xy(self.pts.last().copied().unwrap_or(first));
        if self.tool == Tool::Mask {
            // Paint opaque black into the exported pixels, including the
            // bounding edges, regardless of drawing direction or brush colour.
            let left = a[0].min(b[0]).floor() as u32;
            let right = a[0].max(b[0]).ceil() as u32;
            let top = a[1].min(b[1]).floor() as u32;
            let bottom = a[1].max(b[1]).ceil() as u32;
            for y in top..=bottom {
                for x in left..=right {
                    if let Some(pixel) = img.get_pixel_mut_checked(x, y) {
                        *pixel = Rgba([0, 0, 0, 255]);
                    }
                }
            }
            return;
        }
        let [_, r, g, blue] = self.color.to_be_bytes();
        let brush = Rgba([r, g, blue, 255]);
        let radius = (self.width * w / 2.).round().clamp(1., 48.) as i32;
        let mut line = |from: [f32; 2], to: [f32; 2]| {
            let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
            let steps = dx.abs().max(dy.abs()).ceil().max(1.) as i32;
            for step in 0..=steps {
                let t = step as f32 / steps as f32;
                let x = (from[0] + t * dx).round() as i32;
                let y = (from[1] + t * dy).round() as i32;
                for v in -radius..=radius {
                    let span = ((radius * radius - v * v) as f32).sqrt() as i32;
                    for u in -span..=span {
                        if let Some(px) = img.get_pixel_mut_checked((x + u) as u32, (y + v) as u32)
                        {
                            *px = brush;
                        }
                    }
                }
            }
        };
        if self.pts.len() == 1 {
            line(a, a);
            return;
        }
        match self.tool {
            Tool::Mask => unreachable!(),
            Tool::Pen => {
                for pair in self.pts.windows(2) {
                    line(xy(pair[0]), xy(pair[1]));
                }
            }
            Tool::Box => {
                line(a, [b[0], a[1]]);
                line([b[0], a[1]], b);
                line(b, [a[0], b[1]]);
                line([a[0], b[1]], a);
            }
            Tool::Arrow => {
                line(a, b);
                let angle = (b[1] - a[1]).atan2(b[0] - a[0]);
                let len = (radius as f32 * 7.).min((b[0] - a[0]).hypot(b[1] - a[1]) * 0.6);
                for delta in [-0.5, 0.5] {
                    let theta = angle + delta;
                    line(b, [b[0] - len * theta.cos(), b[1] - len * theta.sin()]);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use saturn_base::images::encode_b64;
    use serde_json::json;

    #[test]
    fn mask_is_opaque_in_the_file_and_undoable_in_the_editor() {
        let canvas = RgbaImage::from_pixel(100, 50, Rgba([0, 255, 0, 255]));
        let mut mark = Markup::new(canvas.clone());
        mark.strokes.push(Stroke {
            tool: Tool::Mask,
            expires: None,
            bitmap: None,
            color: COLORS[0],
            width: 0.02,
            pts: vec![[0.8, 0.6], [0.2, 0.1]],
        });
        let file = mark.png().unwrap();
        let decoded = decode_bytes(&file, ImageFormat::Png).unwrap();
        assert_eq!(*decoded.get_pixel(30, 20), Rgba([0, 0, 0, 255]));
        assert_eq!(decoded.get_pixel(3, 5), canvas.get_pixel(3, 5));
        mark.undo();
        assert_eq!(mark.render(), canvas);
        mark.redo();
        assert_eq!(mark.render(), decoded);
        mark.clear();
        assert_eq!(mark.render(), canvas);
    }
    #[test]
    fn annotation_is_proportional_in_preview_and_original_and_reversible() {
        let white = Rgba([255, 255, 255, 255]);
        let mut mark = Markup::new(RgbaImage::from_pixel(600, 1200, white));
        assert_eq!(mark.preview.dimensions(), (500, 1000));
        for (i, tool) in [Tool::Arrow, Tool::Box, Tool::Pen].into_iter().enumerate() {
            let y = 0.25 * i as f32;
            mark.strokes.push(Stroke {
                tool,
                expires: None,
                bitmap: None,
                color: COLORS[i],
                width: 0.01,
                pts: vec![[0., y], [0.8, y + 0.2]],
            });
        }
        let bytes = mark.png().unwrap();
        let exported = decode(&json!({"data":encode_b64(&bytes)}), ImageFormat::Png).unwrap();
        assert_eq!(exported.dimensions(), (600, 1200));
        let mut preview = mark.preview.clone();
        for stroke in &mark.strokes {
            stroke.paint(&mut preview);
        }
        for (x, y) in [(0, 0), (480, 540), (480, 840)] {
            let pixel = exported.get_pixel(x, y);
            assert_ne!(*pixel, white);
            assert_eq!(pixel, preview.get_pixel(x * 5 / 6, y * 5 / 6));
        }
        assert_eq!(*mark.original.get_pixel(0, 0), white);
        assert_eq!(*mark.preview.get_pixel(0, 0), white);
        mark.strokes.clear();
        let reverted = image::load_from_memory(&mark.png().unwrap())
            .unwrap()
            .into_rgba8();
        assert_eq!(reverted, mark.original);
    }
    #[cfg(target_os = "linux")]
    #[test]
    fn highlights_expire_even_while_the_editor_is_closed_or_the_stroke_is_undone() {
        let limit = Instant::now() + std::time::Duration::from_secs(10);
        let empty = RgbaImage::new(32, 32);
        let mut mark = Markup::new(empty.clone());
        mark.strokes.push(Stroke {
            tool: Tool::Pen,
            color: 0xffc000,
            width: 0.1,
            expires: None,
            bitmap: None,
            pts: vec![[0.0, 0.0], [1.0, 1.0]],
        });
        mark.highlight_last(limit);
        let layer = mark.bgra_layer();
        let mut frame = empty.clone();
        layer.paint(&mut frame, Instant::now());
        assert_eq!(frame.get_pixel(10, 10).0, [0, 192, 255, 255]);
        let mut frame = empty.clone();
        layer.paint(&mut frame, limit);
        assert_eq!(frame, empty);
        mark.undo();
        mark.expire(limit);
        mark.redo();
        assert_eq!(mark.render(), empty);
    }

    #[test]
    fn rejects_bogus_frame_data() {
        assert!(decode(&json!({"data":"invalid"}), ImageFormat::Jpeg).is_err());
        assert!(decode(&json!({}), ImageFormat::Png).is_err());
    }
}
