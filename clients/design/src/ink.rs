//! Both clients use the same coordinate system and round caps, including
//! when comparing incompatible edits at a reduced scale.
use crate::Stroke;
use rune_ui::{Color, El, LineCap, Shape, canvas};

pub fn sketch(strokes: &[Stroke], pen: &[[u16; 2]], scale: f32) -> Shape {
    paint(strokes, pen, scale, usize::MAX)
}

fn paint(strokes: &[Stroke], pen: &[[u16; 2]], scale: f32, common: usize) -> Shape {
    let mut ink = Shape::new();
    for (index, stroke) in strokes
        .iter()
        .map(Vec::as_slice)
        .chain(std::iter::once(pen))
        .enumerate()
    {
        if stroke.len() < 2 {
            continue;
        }
        let points = stroke
            .iter()
            .map(|&[x, y]| [f32::from(x) * scale, f32::from(y) * scale])
            .collect::<Vec<_>>();
        let mut color = 0x6751e8;
        let mut width = 4. * scale;
        if common != usize::MAX {
            if index < common {
                color = 0xc5c2d9;
            }
            width = if index < common { 0.8 } else { 1.8 };
        }
        ink = ink.stroke_with(points, false, width, LineCap::Round, Color::srgb(color));
    }
    ink
}

pub(super) fn comparison(strokes: &[Stroke], other: &[Stroke]) -> El {
    let equal = strokes
        .iter()
        .zip(other)
        .take_while(|(a, b)| a == b)
        .count();
    canvas(paint(strokes, &[], 0.18, equal))
        .w(216.)
        .h(144.)
        .fill(Color::srgb(0xffffff))
        .radius(6.)
        .clip_soft(0.)
}
