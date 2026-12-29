//! Swappable terminal emulation backends behind a common trait.
//!
//! - `GhosttyEngine` (default when `libghostty-vt` is linked): full Ghostty VT
//!   parser, reflow, Kitty Graphics Protocol images, Kitty keyboard/mouse
//!   encoders, OSC 8 hyperlinks, color scheme & XTWINOPS queries.
//! - `Vt100Engine` (pure-Rust fallback): always available, zero native library
//!   requirement.

mod ghostty_engine;
mod vt100_engine;

use super::config::{EngineKind, ResolvedStyle};
use super::grid::Metrics;
use rune_ui::{GridRow, KeyEvent, Mods, Pixels};
use saturn_ghostty_vt::CursorStyle;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CursorState {
    pub row: u16,
    pub col: u16,
    pub visible: bool,
    pub style: CursorStyle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DragPhase {
    Press,
    Move,
    Release,
}

#[derive(Clone)]
pub struct ImageLayer {
    pub key: String,
    pub z_index: i32,
    pub viewport_col: i32,
    pub viewport_row: i32,
    pub x_offset: u32,
    pub y_offset: u32,
    pub pixel_width: u32,
    pub pixel_height: u32,
    pub pixels: Pixels,
}

pub trait TerminalEngine {
    fn kind(&self) -> EngineKind;
    fn feed(&mut self, bytes: &[u8]);
    fn take_replies(&mut self) -> Vec<u8>;
    fn clear_replies(&mut self);
    fn resize(&mut self, rows: u16, cols: u16, cell_w_px: u32, cell_h_px: u32);
    fn size(&self) -> (u16, u16);
    fn cursor(&self) -> CursorState;
    fn scrollback(&self) -> usize;
    /// Positive `lines` scrolls up into history; negative scrolls down toward bottom.
    fn scroll_delta(&mut self, lines: isize);
    fn scroll_bottom(&mut self);
    fn alternate_screen(&self) -> bool;
    fn bracketed_paste(&self) -> bool;
    fn mouse_tracking(&self) -> bool;
    fn apply_style(&mut self, style: &ResolvedStyle);
    fn encode_key(&mut self, ev: &KeyEvent) -> Option<String>;
    fn encode_mouse_drag(
        &mut self,
        col: u16,
        row: u16,
        x_px: f32,
        y_px: f32,
        mods: Mods,
        phase: DragPhase,
    ) -> Option<String>;
    fn encode_mouse_wheel(
        &mut self,
        col: u16,
        row: u16,
        x_px: f32,
        y_px: f32,
        mods: Mods,
        up: bool,
    ) -> Option<String>;
    fn render_row(&self, y: u16, m: Metrics, style: &ResolvedStyle) -> GridRow;
    #[cfg(test)]
    fn contents(&self) -> String;
    fn contents_between(&self, a_row: u16, a_col: u16, b_row: u16, b_col: u16) -> String;
    fn row_wrapped(&self, row: u16) -> bool;
    fn cell_contents(&self, row: u16, col: u16) -> Option<(&str, bool)>;
    fn hyperlink_at(&self, row: u16, col: u16) -> Option<String>;
    fn images(&self) -> &[ImageLayer];
}

pub fn create(
    kind: EngineKind,
    rows: u16,
    cols: u16,
    cell_w_px: u32,
    cell_h_px: u32,
    style: &ResolvedStyle,
) -> Box<dyn TerminalEngine> {
    if kind.effective() == EngineKind::Ghostty
        && let Ok(engine) = ghostty_engine::GhosttyEngine::new(rows, cols, cell_w_px, cell_h_px, style)
    {
        return Box::new(engine);
    }
    Box::new(vt100_engine::Vt100Engine::new(rows, cols))
}

#[cfg(test)]
pub fn create_vt100(rows: u16, cols: u16) -> Box<dyn TerminalEngine> {
    Box::new(vt100_engine::Vt100Engine::new(rows, cols))
}

#[cfg(test)]
pub fn create_ghostty(
    rows: u16,
    cols: u16,
    style: &ResolvedStyle,
) -> Result<Box<dyn TerminalEngine>, String> {
    ghostty_engine::GhosttyEngine::new(rows, cols, 8, 16, style)
        .map(|e| Box::new(e) as Box<dyn TerminalEngine>)
}

#[cfg(test)]
pub(crate) fn vt100_engine_color_test(value: vt100::Color, fallback: u32, palette: &[u32; 16]) -> u32 {
    vt100_engine::ansi_color(value, fallback, palette)
}

/// Shared legacy VT key encoding used by `vt100` and as fallback for keys
/// without Kitty protocol active.
pub(super) fn encode_legacy_key(ev: &KeyEvent, application: bool) -> Option<String> {
    use rune_ui::Key;
    let m = ev.mods;
    let modifier = 1 + u8::from(m.shift) + 2 * u8::from(m.alt) + 4 * u8::from(m.ctrl);
    let cursor = |letter: char| {
        if modifier != 1 {
            format!("\x1b[1;{modifier}{letter}")
        } else if application {
            format!("\x1bO{letter}")
        } else {
            format!("\x1b[{letter}")
        }
    };
    let tilde = |n: u8| {
        if modifier == 1 {
            format!("\x1b[{n}~")
        } else {
            format!("\x1b[{n};{modifier}~")
        }
    };
    let text = match &ev.key {
        Key::Up => return Some(cursor('A')),
        Key::Down => return Some(cursor('B')),
        Key::Right => return Some(cursor('C')),
        Key::Left => return Some(cursor('D')),
        Key::Home => return Some(cursor('H')),
        Key::End => return Some(cursor('F')),
        Key::Insert => return Some(tilde(2)),
        Key::Delete => return Some(tilde(3)),
        Key::PageUp => return Some(tilde(5)),
        Key::PageDown => return Some(tilde(6)),
        Key::Function(n @ 1..=4) => {
            let suffix = (b'P' + *n - 1) as char;
            return Some(if modifier == 1 {
                format!("\x1bO{suffix}")
            } else {
                format!("\x1b[1;{modifier}{suffix}")
            });
        }
        Key::Function(n @ 5..=12) => {
            return Some(tilde([15, 17, 18, 19, 20, 21, 23, 24][*n as usize - 5]));
        }
        Key::Enter => "\r".into(),
        Key::Tab if m.shift => "\x1b[Z".into(),
        Key::Tab => "\t".into(),
        Key::Backspace => if m.ctrl { "\x08" } else { "\x7f" }.into(),
        Key::Escape => "\x1b".into(),
        Key::Text(s) if m.ctrl && !m.alt && s.len() == 1 => control(s.as_bytes()[0] as char)?,
        Key::Text(s) if !m.logo => s.clone(),
        Key::Command(ch) if m.ctrl => control(*ch)?,
        _ => return None,
    };
    Some(if m.alt && !m.ctrl {
        format!("\x1b{text}")
    } else {
        text
    })
}

fn control(ch: char) -> Option<String> {
    let c = match ch.to_ascii_uppercase() {
        ' ' | '2' => '\0',
        v @ '@'..='_' => (v as u8 & 31) as char,
        '?' | '8' => '\x7f',
        '3'..='7' => (ch as u8 - 24) as char,
        '/' => '\x1f',
        _ => return None,
    };
    Some(c.to_string())
}
