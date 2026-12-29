use super::{CursorState, DragPhase, ImageLayer, TerminalEngine, encode_legacy_key};
use crate::style::c;
use crate::terminal::config::{EngineKind, ResolvedStyle, bytes_rgb, rgb_bytes};
use crate::terminal::grid::Metrics;
use rune_ui::{Color, GridRow, Key, KeyEvent, Mods, Pixels, Span};
use saturn_ghostty_vt::{
    self as gvt, Cell, CellWide, KeyCode, KeyInput, Modifiers, MouseAction, MouseButton,
    MouseInput, Snapshot,
};
use std::collections::{HashMap, HashSet};
use std::sync::Once;

static INIT_PNG: Once = Once::new();

fn decode_png(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let img = image::load_from_memory_with_format(bytes, image::ImageFormat::Png).ok()?;
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    Some((w, h, rgba.into_raw()))
}

pub(super) struct GhosttyEngine {
    inner: gvt::Terminal,
    snapshot: Snapshot,
    pixel_cache: HashMap<(u32, u64, u32, u32, u32, u32), Pixels>,
    layers: Vec<ImageLayer>,
    last_kitty_gen: u64,
    last_scroll_offset: u64,
}

impl GhosttyEngine {
    pub fn new(
        rows: u16,
        cols: u16,
        cell_w_px: u32,
        cell_h_px: u32,
        style: &ResolvedStyle,
    ) -> Result<Self, String> {
        INIT_PNG.call_once(|| {
            gvt::install_png_decoder(decode_png);
        });
        let mut inner = gvt::Terminal::new(
            cols.max(2),
            rows.max(1),
            cell_w_px.max(1),
            cell_h_px.max(1),
            style.scrollback_bytes,
        )?;
        apply_style_to(&mut inner, style);
        let snapshot = inner.snapshot();
        Ok(Self {
            inner,
            snapshot,
            pixel_cache: HashMap::new(),
            layers: Vec::new(),
            last_kitty_gen: 0,
            last_scroll_offset: 0,
        })
    }

    fn refresh(&mut self) {
        self.snapshot = self.inner.snapshot();
        let scroll_offset = self.inner.scrollbar().offset;
        if self.snapshot.kitty_generation != self.last_kitty_gen
            || scroll_offset != self.last_scroll_offset
            || (!self.snapshot.placements.is_empty() && self.layers.is_empty())
        {
            self.last_kitty_gen = self.snapshot.kitty_generation;
            self.last_scroll_offset = scroll_offset;
            self.rebuild_layers();
        }
    }

    fn rebuild_layers(&mut self) {
        self.layers.clear();
        if self.snapshot.placements.is_empty() {
            self.pixel_cache.clear();
            return;
        }
        let mut active_keys = HashSet::new();
        for p in &self.snapshot.placements {
            let sx = p.source_x;
            let sy = p.source_y;
            let sw = if p.source_width == 0 {
                p.image_width
            } else {
                p.source_width
            };
            let sh = if p.source_height == 0 {
                p.image_height
            } else {
                p.source_height
            };
            if sw == 0 || sh == 0 || p.pixel_width == 0 || p.pixel_height == 0 {
                continue;
            }
            let cache_key = (p.image_id, p.generation, sx, sy, sw, sh);
            active_keys.insert(cache_key);
            if !self.pixel_cache.contains_key(&cache_key)
                && let Some((w, h, _gen, rgba)) = self.inner.image_rgba(p.image_id)
                && let Some((cw, ch, cropped)) = crop_rgba(&rgba, w, h, sx, sy, sw, sh)
            {
                let pixels = Pixels::new();
                pixels.set(cw, ch, cropped);
                self.pixel_cache.insert(cache_key, pixels);
            }
            if let Some(pixels) = self.pixel_cache.get(&cache_key) {
                self.layers.push(ImageLayer {
                    key: format!("kitty-img-{}-{}-{}", p.image_id, p.placement_id, p.generation),
                    z_index: p.z_index,
                    viewport_col: p.viewport_col,
                    viewport_row: p.viewport_row,
                    x_offset: p.x_offset,
                    y_offset: p.y_offset,
                    pixel_width: p.pixel_width,
                    pixel_height: p.pixel_height,
                    pixels: pixels.clone(),
                });
            }
        }
        self.pixel_cache.retain(|k, _| active_keys.contains(k));
    }
}

fn apply_style_to(inner: &mut gvt::Terminal, style: &ResolvedStyle) {
    let mut pal = [[0u8; 3]; 16];
    for (dst, &rgb) in pal.iter_mut().zip(style.ansi.iter()) {
        *dst = rgb_bytes(rgb);
    }
    inner.set_colors(
        rgb_bytes(style.fg),
        rgb_bytes(style.bg),
        Some(rgb_bytes(style.cursor)),
        Some(&pal),
        style.dark,
    );
    inner.set_cursor_style(style.cursor_style, Some(style.cursor_blink));
}

fn crop_rgba(
    rgba: &[u8],
    img_w: u32,
    img_h: u32,
    sx: u32,
    sy: u32,
    sw: u32,
    sh: u32,
) -> Option<(u32, u32, Vec<u8>)> {
    if img_w == 0 || img_h == 0 || sx >= img_w || sy >= img_h {
        return None;
    }
    let cw = sw.min(img_w - sx);
    let ch = sh.min(img_h - sy);
    if cw == 0 || ch == 0 {
        return None;
    }
    if sx == 0 && sy == 0 && cw == img_w && ch == img_h {
        return Some((img_w, img_h, rgba.to_vec()));
    }
    let stride = (img_w as usize) * 4;
    let row_bytes = (cw as usize) * 4;
    let mut out = Vec::with_capacity(row_bytes * (ch as usize));
    for y in sy..(sy + ch) {
        let start = (y as usize) * stride + (sx as usize) * 4;
        let end = start + row_bytes;
        if end > rgba.len() {
            return None;
        }
        out.extend_from_slice(&rgba[start..end]);
    }
    Some((cw, ch, out))
}

impl TerminalEngine for GhosttyEngine {
    fn kind(&self) -> EngineKind {
        EngineKind::Ghostty
    }

    fn feed(&mut self, bytes: &[u8]) {
        self.inner.feed(bytes);
        self.refresh();
    }

    fn take_replies(&mut self) -> Vec<u8> {
        self.inner.take_pty_writes()
    }

    fn clear_replies(&mut self) {
        self.inner.clear_pty_writes();
    }

    fn resize(&mut self, rows: u16, cols: u16, cell_w_px: u32, cell_h_px: u32) {
        self.inner.resize(cols.max(2), rows.max(1), cell_w_px.max(1), cell_h_px.max(1));
        self.refresh();
    }

    fn size(&self) -> (u16, u16) {
        self.inner.size()
    }

    fn cursor(&self) -> CursorState {
        let c = self.snapshot.cursor;
        CursorState {
            row: c.row,
            col: c.col,
            visible: c.visible && self.scrollback() == 0,
            style: c.style,
        }
    }

    fn scrollback(&self) -> usize {
        self.inner.scrollbar().scrollback_lines()
    }

    fn scroll_delta(&mut self, lines: isize) {
        // Saturn convention: positive = scroll up into history.
        // Ghostty convention: negative = scroll up into history.
        self.inner.scroll_delta(-lines);
        self.refresh();
    }

    fn scroll_bottom(&mut self) {
        self.inner.scroll_bottom();
        self.refresh();
    }

    fn alternate_screen(&self) -> bool {
        self.inner.alternate_screen()
    }

    fn bracketed_paste(&self) -> bool {
        self.inner.bracketed_paste()
    }

    fn mouse_tracking(&self) -> bool {
        self.inner.mouse_tracking()
    }

    fn apply_style(&mut self, style: &ResolvedStyle) {
        apply_style_to(&mut self.inner, style);
        self.refresh();
    }

    fn encode_key(&mut self, ev: &KeyEvent) -> Option<String> {
        let kitty_active = self.inner.kitty_keyboard_flags() != 0;
        // Preserve composed/AltGr UTF-8 text (e.g. Danish layout `ø`, `æ`, `å`, `|`, `@`)
        // verbatim when Kitty keyboard protocol is off.
        if !kitty_active
            && let Key::Text(s) = &ev.key
            && !ev.mods.ctrl
            && !ev.mods.alt
            && !ev.mods.logo
        {
            return Some(s.clone());
        }
        let mods = Modifiers {
            shift: ev.mods.shift,
            ctrl: ev.mods.ctrl,
            alt: ev.mods.alt,
            super_key: ev.mods.logo,
        };
        let (code, utf8, unshifted) = match &ev.key {
            Key::Up => (KeyCode::Up, None, None),
            Key::Down => (KeyCode::Down, None, None),
            Key::Left => (KeyCode::Left, None, None),
            Key::Right => (KeyCode::Right, None, None),
            Key::Home => (KeyCode::Home, None, None),
            Key::End => (KeyCode::End, None, None),
            Key::Insert => (KeyCode::Insert, None, None),
            Key::Delete => (KeyCode::Delete, None, None),
            Key::PageUp => (KeyCode::PageUp, None, None),
            Key::PageDown => (KeyCode::PageDown, None, None),
            Key::Enter => (KeyCode::Enter, None, None),
            Key::Tab => (KeyCode::Tab, None, None),
            Key::Backspace => (KeyCode::Backspace, None, None),
            Key::Escape => (KeyCode::Escape, None, None),
            Key::Function(n @ 1..=12) => (KeyCode::Function(*n), None, None),
            Key::Text(s) if s == " " => (KeyCode::Space, Some(" "), Some(' ')),
            Key::Text(s) if s.len() == 1 && s.as_bytes()[0].is_ascii_alphabetic() => {
                let b = s.as_bytes()[0];
                (
                    KeyCode::AsciiLetter(b),
                    (!ev.mods.ctrl && !ev.mods.alt).then_some(s.as_str()),
                    Some((b.to_ascii_lowercase()) as char),
                )
            }
            Key::Text(s) if !ev.mods.logo => (
                KeyCode::Unidentified,
                (!ev.mods.ctrl).then_some(s.as_str()),
                s.chars().next(),
            ),
            Key::Command(ch) if ch.is_ascii_alphabetic() => (
                KeyCode::AsciiLetter(*ch as u8),
                None,
                Some(ch.to_ascii_lowercase()),
            ),
            _ => return encode_legacy_key(ev, self.inner.application_cursor()),
        };

        if let Some(bytes) = self.inner.encode_key(KeyInput {
            code,
            mods,
            utf8,
            unshifted,
        }) && let Ok(s) = String::from_utf8(bytes)
        {
            return Some(s);
        }
        encode_legacy_key(ev, self.inner.application_cursor())
    }

    fn encode_mouse_drag(
        &mut self,
        _col: u16,
        _row: u16,
        x_px: f32,
        y_px: f32,
        mods: Mods,
        phase: DragPhase,
    ) -> Option<String> {
        if !self.inner.mouse_tracking() || mods.shift {
            return None;
        }
        let (action, button, pressed) = match phase {
            DragPhase::Press => (MouseAction::Press, Some(MouseButton::Left), true),
            DragPhase::Move => (MouseAction::Motion, Some(MouseButton::Left), true),
            DragPhase::Release => (MouseAction::Release, Some(MouseButton::Left), false),
        };
        let bytes = self.inner.encode_mouse(MouseInput {
            action,
            button,
            mods: Modifiers {
                shift: mods.shift,
                ctrl: mods.ctrl,
                alt: mods.alt,
                super_key: mods.logo,
            },
            x_px,
            y_px,
            any_button_pressed: pressed,
        })?;
        String::from_utf8(bytes).ok()
    }

    fn encode_mouse_wheel(
        &mut self,
        _col: u16,
        _row: u16,
        x_px: f32,
        y_px: f32,
        mods: Mods,
        up: bool,
    ) -> Option<String> {
        if !self.inner.mouse_tracking() || mods.shift {
            return None;
        }
        let bytes = self.inner.encode_mouse(MouseInput {
            action: MouseAction::Press,
            button: Some(if up {
                MouseButton::WheelUp
            } else {
                MouseButton::WheelDown
            }),
            mods: Modifiers {
                shift: mods.shift,
                ctrl: mods.ctrl,
                alt: mods.alt,
                super_key: mods.logo,
            },
            x_px,
            y_px,
            any_button_pressed: false,
        })?;
        String::from_utf8(bytes).ok()
    }

    fn render_row(&self, y: u16, m: Metrics, style: &ResolvedStyle) -> GridRow {
        let fg = style.fg;
        let cols = self.snapshot.cols;
        let Some(row_data) = self.snapshot.lines.get(y as usize) else {
            return GridRow::new(String::new(), vec![], m.style).color(c(fg));
        };
        let mut plain = String::with_capacity(cols as usize);
        let mut runs = Vec::<(u16, u16, Ink)>::new();
        let mut wide = vec![];
        for (xi, cell) in row_data.cells.iter().take(cols as usize).enumerate() {
            let x = xi as u16;
            let ink = Ink::new(cell, style);
            let is_cont = matches!(cell.wide, CellWide::SpacerTail | CellWide::SpacerHead);
            let raw = if cell.invisible { "" } else { cell.text.as_str() };
            if raw.is_empty() || is_cont {
                plain.push(' ');
            } else if raw.len() == 1 && cell.wide == CellWide::Narrow {
                plain.push_str(raw);
            } else {
                plain.push(' ');
                let width = if cell.wide == CellWide::Wide { 2 } else { 1 };
                wide.push((x, width, raw, ink));
            }
            if let Some((_, end, prev)) = runs.last_mut()
                && *prev == ink
            {
                *end = x + 1;
            } else {
                runs.push((x, x + 1, ink));
            }
        }
        while plain.len() < cols as usize {
            plain.push(' ');
        }
        let spans = runs
            .iter()
            .filter(|&&(_, _, ink)| {
                ink.fg != fg || ink.bold || ink.dim || ink.italic || ink.underline
            })
            .map(|&(start, end, ink)| ink.span(start as usize, end as usize))
            .collect();
        let mut row = GridRow::new(plain, spans, m.style)
            .color(c(fg))
            .wraps(row_data.wrapped)
            .byte_order(true);
        for (a, b, ink) in runs {
            if ink.bg != style.bg {
                row = row.fill(a, b, c(ink.bg));
            }
        }
        if !wide.is_empty() {
            row = row.reading_line(self.contents_between(y, 0, y, cols));
        }
        for (x, w, raw, ink) in wide {
            row = row.cell_rich(
                x,
                w,
                raw.to_owned(),
                vec![ink.span(0, raw.len())],
                m.style,
                ink.color(),
            );
        }
        row
    }

    #[cfg(test)]
    fn contents(&self) -> String {
        let mut lines: Vec<String> = Vec::with_capacity(self.snapshot.lines.len());
        let mut current = String::new();
        for row in &self.snapshot.lines {
            for cell in &row.cells {
                if matches!(cell.wide, CellWide::SpacerTail | CellWide::SpacerHead) {
                    continue;
                }
                if cell.text.is_empty() {
                    current.push(' ');
                } else {
                    current.push_str(&cell.text);
                }
            }
            if !row.wrapped {
                lines.push(current.trim_end().to_owned());
                current.clear();
            }
        }
        if !current.is_empty() {
            lines.push(current.trim_end().to_owned());
        }
        while lines.last().is_some_and(|l| l.is_empty()) {
            lines.pop();
        }
        lines.join("\n")
    }

    fn contents_between(&self, a_row: u16, a_col: u16, b_row: u16, b_col: u16) -> String {
        let (rows, cols) = (self.snapshot.rows, self.snapshot.cols);
        if rows == 0 || cols == 0 {
            return String::new();
        }
        let end_row = b_row.min(rows.saturating_sub(1));
        let mut out = String::new();
        for y in a_row..=end_row {
            let Some(row) = self.snapshot.lines.get(y as usize) else {
                break;
            };
            let start_x = if y == a_row { a_col } else { 0 };
            let end_x = if y == b_row { b_col.min(cols) } else { cols };
            let mut seg = String::new();
            for x in start_x..end_x {
                let Some(cell) = row.cells.get(x as usize) else {
                    break;
                };
                if matches!(cell.wide, CellWide::SpacerTail | CellWide::SpacerHead) {
                    continue;
                }
                if cell.text.is_empty() {
                    seg.push(' ');
                } else {
                    seg.push_str(&cell.text);
                }
            }
            if y < end_row && !row.wrapped {
                out.push_str(seg.trim_end());
                out.push('\n');
            } else if y == end_row {
                out.push_str(seg.trim_end());
            } else {
                out.push_str(&seg);
            }
        }
        out
    }

    fn row_wrapped(&self, row: u16) -> bool {
        self.snapshot
            .lines
            .get(row as usize)
            .is_some_and(|r| r.wrapped)
    }

    fn cell_contents(&self, row: u16, col: u16) -> Option<(&str, bool)> {
        let cell = self.snapshot.lines.get(row as usize)?.cells.get(col as usize)?;
        let is_cont = matches!(cell.wide, CellWide::SpacerTail | CellWide::SpacerHead);
        Some((cell.text.as_str(), is_cont))
    }

    fn hyperlink_at(&self, row: u16, col: u16) -> Option<String> {
        let cell = self.snapshot.lines.get(row as usize)?.cells.get(col as usize)?;
        if !cell.has_hyperlink {
            return None;
        }
        self.inner.hyperlink_at(row, col)
    }

    fn images(&self) -> &[ImageLayer] {
        &self.layers
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Ink {
    fg: u32,
    bg: u32,
    bold: bool,
    dim: bool,
    italic: bool,
    underline: bool,
}

impl Ink {
    fn new(cell: &Cell, style: &ResolvedStyle) -> Self {
        let mut fg = cell.fg.map(bytes_rgb).unwrap_or(style.fg);
        let mut bg = cell.bg.map(bytes_rgb).unwrap_or(style.bg);
        if cell.inverse {
            std::mem::swap(&mut fg, &mut bg);
        }
        Self {
            fg,
            bg,
            bold: cell.bold,
            dim: cell.dim,
            italic: cell.italic,
            underline: cell.underline,
        }
    }
    fn color(self) -> Color {
        c(self.fg).alpha(if self.dim { 0.62 } else { 1. })
    }
    fn span(self, start: usize, end: usize) -> Span {
        let mut span = Span::new(start, end).color(self.color());
        if self.bold {
            span = span.weight(700.);
        }
        if self.italic {
            span = span.italic();
        }
        if self.underline {
            span = span.underline(self.color());
        }
        span
    }
}
