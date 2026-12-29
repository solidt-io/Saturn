//! Portable palette, fonts and controls for Saturn and Spaces.
use crate::{Appearance, icons};
use rune_ui::{Color, El, TextStyle, col, el, text};

pub const FONTS: &[&[u8]] = &[
    include_bytes!("../../assets/fonts/SaturnSans-Regular.ttf"),
    include_bytes!("../../assets/fonts/SaturnSans-Medium.ttf"),
    include_bytes!("../../assets/fonts/SaturnSans-SemiBold.ttf"),
    include_bytes!("../../assets/fonts/SaturnSans-Bold.ttf"),
    include_bytes!("../../assets/fonts/DejaVuSansMono.ttf"),
];
pub const FAMILIES: (&str, &str) = ("Saturn Sans", "DejaVu Sans Mono");

pub fn c(rgb: u32) -> Color {
    Color::srgb(rgb)
}
pub fn label(t: impl Into<String>, size: f32, weight: f32, color: u32) -> El {
    text(t.into())
        .font(TextStyle::new(size, weight))
        .color(c(color))
}
pub fn mono(t: impl Into<String>, size: f32, color: u32) -> El {
    text(t.into())
        .font(TextStyle::new(size, 400.).mono())
        .color(c(color))
}
pub fn icon(name: &str, size: f32, color: u32) -> El {
    let source =
        icons::lookup(name).unwrap_or_else(|| icons::lookup("box").expect("fallback icon"));
    rune_ui::icon(source, size).color(c(color))
}
pub fn spring() -> El {
    el().grow(1.)
}

pub fn surface(t: &Appearance) -> El {
    col().linear_gradient(
        130_f32.to_radians(),
        [(0., c(t.surface_start)), (0.8, c(t.background))],
    )
}
pub fn rail(t: &Appearance) -> El {
    col().linear_gradient(
        145_f32.to_radians(),
        [(0., c(t.rail_start)), (0.9, c(t.side))],
    )
}
