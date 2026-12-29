use super::*;
use rune_ui::{Color, GridRow, Span, TextStyle};
use std::rc::Rc;
use vt100::Color as Ansi;

fn color(value: Ansi, fallback: u32, palette: &[u32; 16]) -> u32 {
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

#[derive(Clone, Copy)]
pub(super) struct Metrics {
    pub w: f32,
    pub h: f32,
    style: TextStyle,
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
    fn new(cell: &vt100::Cell, theme: &Appearance) -> Self {
        let mut fg = color(cell.fgcolor(), theme.term_foreground, &theme.ansi);
        let mut bg = color(cell.bgcolor(), theme.term_background, &theme.ansi);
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

// Shape the regular mono row at once. Pin non-ASCII clusters to their
// terminal cell so fallback faces cannot move subsequent columns.
pub(super) fn line(screen: &vt100::Screen, y: u16, m: Metrics, theme: &Appearance) -> GridRow {
    let fg = theme.term_foreground;
    let (_, cols) = screen.size();
    let mut plain = String::with_capacity(cols as usize);
    let mut runs = Vec::<(u16, u16, Ink)>::new();
    let mut wide = vec![];
    for x in 0..cols {
        let Some(cell) = screen.cell(y, x) else {
            break;
        };
        let raw = cell.contents();
        let ink = Ink::new(cell, theme);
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
        .filter(|&&(_, _, ink)| ink.fg != fg || ink.bold || ink.dim || ink.italic || ink.underline)
        .map(|&(start, end, ink)| ink.span(start as usize, end as usize))
        .collect();
    let mut row = GridRow::new(plain, spans, m.style)
        .color(c(fg))
        .wraps(screen.row_wrapped(y))
        .byte_order(true);
    for (a, b, ink) in runs {
        if ink.bg != theme.term_background {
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

pub(super) fn render(s: &State,term:&Terminal,m: Metrics) -> El {
    let token=term.token;
    let screen = term.parser.screen();
    let (rows, cols) = screen.size();
    let mut lines = Vec::with_capacity(rows as usize);
    for y in 0..rows {
        let mut row = line(screen, y, m, &s.theme);
        if let Some((a, b)) = term.selection
            && y >= a.0
            && y <= b.0
        {
            row = row.fill(
                if y == a.0 { a.1 } else { 0 },
                if y == b.0 { b.1 } else { cols },
                c(s.theme.term_selection).alpha(0.33),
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
        .on_focus_change(move|s: &mut State, focused, _|pool::with(s,token,|s|s.terminal.focused=focused))
        .on_key(move|s:&mut State,ev:&KeyEvent,tx:&mut Tx|pool::with(s,token,|s|input::key(s,ev,tx)))
        .on_paste(move|s:&mut State,text:&str,tx:&mut Tx|pool::with(s,token,|s|input::paste(s,text,tx)))
        .on_drag(move |s: &mut State, d, tx|pool::with(s,token,|s|input::drag(s, d, m, tx)))
        .on_wheel(move |s: &mut State, e, tx|pool::with(s,token,|s|input::wheel(s, e, m, tx)));
    if screen.scrollback() == 0
        && !screen.hide_cursor()
        && matches!(term.phase, Phase::Ready | Phase::Demo(_))
    {
        let (y, x) = screen.cursor_position();
        let alpha = if term.focused { 1. } else { 0.44 };
        grid = grid
            .grid_caret(x.min(cols - 1), y)
            .grid_caret_color(c(s.theme.term_cursor).alpha(alpha));
    }
    grid
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ansi_cube_and_rgb() {
        let palette = Appearance::default().ansi;
        let color = |v, fallback| color(v, fallback, &palette);
        assert_eq!(color(Ansi::Idx(16), 0), 0);
        assert_eq!(color(Ansi::Idx(196), 0), 0xff0000);
        assert_eq!(color(Ansi::Idx(231), 0), 0xffffff);
        assert_eq!(color(Ansi::Idx(255), 0), 0xeeeeee);
        assert_eq!(color(Ansi::Rgb(1, 2, 3), 0), 0x010203);
    }
}
