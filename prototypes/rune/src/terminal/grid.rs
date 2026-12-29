use super::*;
use config::ResolvedStyle;
use engine::ImageLayer;
use rune_ui::{SurfaceFit, TextStyle, el};
use saturn_ghostty_vt::CursorStyle;
use std::rc::Rc;

#[derive(Clone, Copy)]
pub struct Metrics {
    pub w: f32,
    pub h: f32,
    pub style: TextStyle,
}

impl Metrics {
    pub fn new(size: f32) -> Self {
        let h = (1.15 * size).round();
        let style = TextStyle::new(size, 400.).mono().lh(h);
        let advance = rune_ui::text::advance("0", style);
        let w = advance.round().max(1.);
        Self {
            w,
            h,
            style: TextStyle {
                tracking: w - advance,
                ..style
            },
        }
    }
    pub fn size(self, width: f32, height: f32) -> Point {
        (
            (height / self.h).floor().clamp(1., 500.) as u16,
            (width / self.w).floor().clamp(2., 1000.) as u16,
        )
    }
}

fn image_el(layer: &ImageLayer, m: Metrics) -> El {
    let x = layer.viewport_col as f32 * m.w + layer.x_offset as f32;
    let y = layer.viewport_row as f32 * m.h + layer.y_offset as f32;
    el().key(layer.key.clone())
        .absolute(x, y)
        .size(layer.pixel_width as f32, layer.pixel_height as f32)
        .pixels_fit(&layer.pixels, SurfaceFit::Fill)
}

pub(super) fn render(_s: &State, term: &Terminal, m: Metrics, style: &ResolvedStyle) -> El {
    let token = term.token;
    let (rows, cols) = term.engine.size();
    let mut lines = Vec::with_capacity(rows as usize);
    for y in 0..rows {
        let mut row = term.engine.render_row(y, m, style);
        if let Some((a, b)) = term.selection
            && y >= a.0
            && y <= b.0
        {
            row = row.fill(
                if y == a.0 { a.1 } else { 0 },
                if y == b.0 { b.1 } else { cols },
                c(style.selection_bg).alpha(0.33),
            );
        }
        lines.push(Rc::new(row));
    }
    let mut grid = rune_ui::grid(cols, m.w, m.h, lines)
        .key(term.key.clone())
        .label("Terminal")
        .focusable(true)
        .ime_cursor()
        .ime_option_as_alt(true)
        .on_focus_change(move |s: &mut State, focused, _| {
            pool::with(s, token, |s| s.terminal.focused = focused)
        })
        .on_key(move |s: &mut State, ev: &KeyEvent, tx: &mut Tx| {
            pool::with(s, token, |s| input::key(s, ev, tx))
        })
        .on_paste(move |s: &mut State, text: &str, tx: &mut Tx| {
            pool::with(s, token, |s| input::paste(s, text, tx))
        })
        .on_drag(move |s: &mut State, d, tx| {
            pool::with(s, token, |s| input::drag(s, d, m, tx))
        })
        .on_wheel(move |s: &mut State, e, tx| {
            pool::with(s, token, |s| input::wheel(s, e, m, tx))
        });

    let cursor = term.engine.cursor();
    let show_cursor =
        cursor.visible && matches!(term.phase, Phase::Ready | Phase::Demo(_)) && cols > 0;
    let mut custom_cursor = None;
    if show_cursor {
        let cx = cursor.col.min(cols.saturating_sub(1));
        let cy = cursor.row.min(rows.saturating_sub(1));
        let alpha = if term.focused { 1. } else { 0.44 };
        grid = grid.grid_caret(cx, cy);
        let eff_style = if !term.focused && cursor.style == CursorStyle::Block {
            CursorStyle::Hollow
        } else {
            cursor.style
        };
        match eff_style {
            CursorStyle::Block => {
                grid = grid.grid_caret_color(c(style.cursor).alpha(alpha));
            }
            CursorStyle::Bar => {
                custom_cursor = Some(
                    el().key("terminal-cursor-bar")
                        .absolute(f32::from(cx) * m.w, f32::from(cy) * m.h)
                        .size(2., m.h)
                        .fill(c(style.cursor).alpha(alpha)),
                );
            }
            CursorStyle::Underline => {
                custom_cursor = Some(
                    el().key("terminal-cursor-underline")
                        .absolute(f32::from(cx) * m.w, f32::from(cy) * m.h + (m.h - 2.).max(0.))
                        .size(m.w, 2.)
                        .fill(c(style.cursor).alpha(alpha)),
                );
            }
            CursorStyle::Hollow => {
                custom_cursor = Some(
                    el().key("terminal-cursor-hollow")
                        .absolute(f32::from(cx) * m.w, f32::from(cy) * m.h)
                        .size(m.w, m.h)
                        .border(1.5, c(style.cursor).alpha(alpha)),
                );
            }
        }
    }

    let images = term.engine.images();
    // Keep the grid at a stable path when the hollow cursor disappears
    // on focus or an image arrives. Reparenting loses keyboard focus.

    let total_w = f32::from(cols) * m.w;
    let total_h = f32::from(rows) * m.h;
    let mut stack = el().key("terminal-content").size(total_w, total_h);
    for img in images.iter().filter(|i| i.z_index < 0) {
        stack = stack.child(image_el(img, m));
    }
    stack = stack.child(grid);
    for img in images.iter().filter(|i| i.z_index >= 0) {
        stack = stack.child(image_el(img, m));
    }
    if let Some(cur) = custom_cursor {
        stack = stack.child(cur);
    }
    stack
}

#[cfg(test)]
mod tests {
    use crate::Appearance;
    use crate::terminal::engine::vt100_engine_color_test;
    use vt100::Color as Ansi;

    #[test]
    fn ansi_cube_and_rgb() {
        let palette = Appearance::default().ansi;
        let color = |v, fallback| vt100_engine_color_test(v, fallback, &palette);
        assert_eq!(color(Ansi::Idx(16), 0), 0);
        assert_eq!(color(Ansi::Idx(196), 0), 0xff0000);
        assert_eq!(color(Ansi::Idx(231), 0), 0xffffff);
        assert_eq!(color(Ansi::Idx(255), 0x0), 0xeeeeee);
        assert_eq!(color(Ansi::Rgb(1, 2, 3), 0), 0x010203);
    }
}
