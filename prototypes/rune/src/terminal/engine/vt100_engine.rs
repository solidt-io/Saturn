use super::{CursorState, DragPhase, ImageLayer, TerminalEngine, encode_legacy_key};
use crate::style::c;
use crate::terminal::config::{EngineKind, ResolvedStyle};
use crate::terminal::grid::Metrics;
use rune_ui::{Color, GridRow, KeyEvent, Mods, Span};
use saturn_ghostty_vt::CursorStyle;
use vt100::{Color as Ansi, MouseProtocolEncoding as Encoding, MouseProtocolMode as Mouse, Parser};

const SCROLLBACK: usize = 10_000;

// Only answer terminal status queries. In particular OSC 52 must never read
// from or write to the desktop clipboard on behalf of remote programs.
#[derive(Default)]
struct Devices(String);

impl vt100::Callbacks for Devices {
    fn unhandled_csi(
        &mut self,
        screen: &mut vt100::Screen,
        first: Option<u8>,
        second: Option<u8>,
        params: &[&[u16]],
        command: char,
    ) {
        if first.is_some() || second.is_some() {
            return;
        }
        let arg = params
            .first()
            .and_then(|p| p.first())
            .copied()
            .unwrap_or_default();
        match (command, arg) {
            ('n', 5) => self.0.push_str("\x1b[0n"),
            ('n', 6) => {
                let (y, x) = screen.cursor_position();
                self.0.push_str(&format!("\x1b[{};{}R", y + 1, x + 1));
            }
            ('c', 0) => self.0.push_str("\x1b[?1;2c"),
            _ => {}
        }
    }
}

pub(super) struct Vt100Engine {
    parser: Parser<Devices>,
    last_motion: Option<(u16, u16)>,
}

impl Vt100Engine {
    pub fn new(rows: u16, cols: u16) -> Self {
        Self {
            parser: Parser::new_with_callbacks(rows.max(1), cols.max(2), SCROLLBACK, Devices::default()),
            last_motion: None,
        }
    }

    fn encode_mouse_raw(
        &self,
        row: u16,
        col: u16,
        mods: Mods,
        button: u8,
        release: bool,
    ) -> Option<String> {
        let screen = self.parser.screen();
        let mode = screen.mouse_protocol_mode();
        if matches!(mode, Mouse::None) || mods.shift || (release && mode == Mouse::Press) {
            return None;
        }
        let flags = 8 * u8::from(mods.alt) + 16 * u8::from(mods.ctrl);
        let x = col + 1;
        let y = row + 1;
        let phase = if release { 'm' } else { 'M' };
        let encoding = screen.mouse_protocol_encoding();
        if encoding == Encoding::Sgr {
            return Some(format!("\x1b[<{};{x};{y}{phase}", button + flags));
        }
        let code = 32 + flags + if release { 3 } else { button };
        let max = if encoding == Encoding::Default { 95 } else { 2015 };
        let coord = |n: u16| char::from_u32(u32::from(n.min(max)) + 32).unwrap();
        Some(format!("\x1b[M{}{}{}", code as char, coord(x), coord(y)))
    }
}

impl TerminalEngine for Vt100Engine {
    fn kind(&self) -> EngineKind {
        EngineKind::Vt100
    }

    fn feed(&mut self, bytes: &[u8]) {
        self.parser.process(bytes);
    }

    fn take_replies(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.parser.callbacks_mut().0).into_bytes()
    }

    fn clear_replies(&mut self) {
        self.parser.callbacks_mut().0.clear();
    }

    fn resize(&mut self, rows: u16, cols: u16, _cell_w_px: u32, _cell_h_px: u32) {
        self.parser.screen_mut().set_size(rows.max(1), cols.max(2));
    }

    fn size(&self) -> (u16, u16) {
        self.parser.screen().size()
    }

    fn cursor(&self) -> CursorState {
        let screen = self.parser.screen();
        let (row, col) = screen.cursor_position();
        CursorState {
            row,
            col,
            visible: screen.scrollback() == 0 && !screen.hide_cursor(),
            style: CursorStyle::Block,
        }
    }

    fn scrollback(&self) -> usize {
        self.parser.screen().scrollback()
    }

    fn scroll_delta(&mut self, lines: isize) {
        let screen = self.parser.screen_mut();
        let next = screen.scrollback().saturating_add_signed(lines);
        screen.set_scrollback(next);
    }

    fn scroll_bottom(&mut self) {
        self.parser.screen_mut().set_scrollback(0);
    }

    fn alternate_screen(&self) -> bool {
        self.parser.screen().alternate_screen()
    }

    fn bracketed_paste(&self) -> bool {
        self.parser.screen().bracketed_paste()
    }

    fn mouse_tracking(&self) -> bool {
        self.parser.screen().mouse_protocol_mode() != Mouse::None
    }

    fn apply_style(&mut self, _style: &ResolvedStyle) {}

    fn encode_key(&mut self, ev: &KeyEvent) -> Option<String> {
        encode_legacy_key(ev, self.parser.screen().application_cursor())
    }

    fn encode_mouse_drag(
        &mut self,
        col: u16,
        row: u16,
        _x_px: f32,
        _y_px: f32,
        mods: Mods,
        phase: DragPhase,
    ) -> Option<String> {
        let mode = self.parser.screen().mouse_protocol_mode();
        if mode == Mouse::None || mods.shift {
            return None;
        }
        if phase == DragPhase::Move {
            if !matches!(mode, Mouse::ButtonMotion | Mouse::AnyMotion)
                || self.last_motion == Some((col, row))
            {
                return None;
            }
        }
        self.last_motion = Some((col, row));
        let button = if phase == DragPhase::Move { 32 } else { 0 };
        self.encode_mouse_raw(row, col, mods, button, phase == DragPhase::Release)
    }

    fn encode_mouse_wheel(
        &mut self,
        col: u16,
        row: u16,
        _x_px: f32,
        _y_px: f32,
        mods: Mods,
        up: bool,
    ) -> Option<String> {
        let direction = if up { 64 } else { 65 };
        self.encode_mouse_raw(row, col, mods, direction, false)
    }

    fn render_row(&self, y: u16, m: Metrics, style: &ResolvedStyle) -> GridRow {
        let screen = self.parser.screen();
        let fg = style.fg;
        let (_, cols) = screen.size();
        let mut plain = String::with_capacity(cols as usize);
        let mut runs = Vec::<(u16, u16, Ink)>::new();
        let mut wide = vec![];
        for x in 0..cols {
            let Some(cell) = screen.cell(y, x) else {
                break;
            };
            let raw = cell.contents();
            let ink = Ink::new(cell, style);
            if raw.is_empty() || cell.is_wide_continuation() {
                plain.push(' ');
            } else if raw.len() == 1 {
                plain.push_str(raw);
            } else {
                plain.push(' ');
                wide.push((x, if cell.is_wide() { 2 } else { 1 }, raw, ink));
            }
            if let Some((_, end, prev)) = runs.last_mut()
                && *prev == ink
            {
                *end = x + 1;
            } else {
                runs.push((x, x + 1, ink));
            }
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
            .wraps(screen.row_wrapped(y))
            .byte_order(true);
        for (a, b, ink) in runs {
            if ink.bg != style.bg {
                row = row.fill(a, b, c(ink.bg));
            }
        }
        if !wide.is_empty() {
            row = row.reading_line(screen.contents_between(y, 0, y, cols));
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
        self.parser.screen().contents()
    }

    fn contents_between(&self, a_row: u16, a_col: u16, b_row: u16, b_col: u16) -> String {
        self.parser.screen().contents_between(a_row, a_col, b_row, b_col)
    }

    fn row_wrapped(&self, row: u16) -> bool {
        self.parser.screen().row_wrapped(row)
    }

    fn cell_contents(&self, row: u16, col: u16) -> Option<(&str, bool)> {
        let cell = self.parser.screen().cell(row, col)?;
        Some((cell.contents(), cell.is_wide_continuation()))
    }

    fn hyperlink_at(&self, _row: u16, _col: u16) -> Option<String> {
        None
    }

    fn images(&self) -> &[ImageLayer] {
        &[]
    }
}

pub(crate) fn ansi_color(value: Ansi, fallback: u32, palette: &[u32; 16]) -> u32 {
    match value {
        Ansi::Default => fallback,
        Ansi::Rgb(r, g, b) => u32::from_be_bytes([0, r, g, b]),
        Ansi::Idx(v @ 0..=15) => palette[v as usize],
        Ansi::Idx(v @ 16..=231) => {
            let v = v - 16;
            let step = |i: u8| if i == 0 { 0 } else { 55 + 40 * i };
            u32::from_be_bytes([0, step(v / 36), step(v / 6 % 6), step(v % 6)])
        }
        Ansi::Idx(v) => u32::from(8 + 10 * (v - 232)) * 0x010101,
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
    fn new(cell: &vt100::Cell, style: &ResolvedStyle) -> Self {
        let mut fg = ansi_color(cell.fgcolor(), style.fg, &style.ansi);
        let mut bg = ansi_color(cell.bgcolor(), style.bg, &style.ansi);
        if cell.inverse() {
            std::mem::swap(&mut fg, &mut bg);
        }
        Self {
            fg,
            bg,
            bold: cell.bold(),
            dim: cell.dim(),
            italic: cell.italic(),
            underline: cell.underline(),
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
