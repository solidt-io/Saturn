use super::*;
use rune_ui::{Drag, Key, Mods, Phase as Gesture, WheelEvent};
use vt100::{MouseProtocolEncoding as Encoding, MouseProtocolMode as Mouse, Screen};

fn encode(ev: &KeyEvent, application: bool) -> Option<String> {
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

pub fn key(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if tx.focused() != Some(s.terminal.key.as_str()) || matches!(s.terminal.phase, Phase::Closed) {
        return false;
    }
    if s.commands.binding(ev,tx).is_some(){return false;}
    if ev.mods.ctrl && ev.key == Key::Insert {
        if let Some(text) = selected(&s.terminal) {
            tx.copy(text);
        }
        return true;
    }
    if ev.mods.shift && ev.key == Key::Insert {
        tx.request_paste();
        return true;
    }
    if ev.mods.shift && matches!(ev.key, Key::PageUp | Key::PageDown) {
        let n = s.terminal.parser.screen().size().0 as isize;
        scroll(&mut s.terminal, if ev.key == Key::PageUp { n } else { -n });
        return true;
    }
    let Some(input) = encode(ev, s.terminal.parser.screen().application_cursor()) else {
        return false;
    };
    write(s, &input);
    true
}

pub(super) fn paste(s: &mut State, text: &str, _tx: &mut Tx) {
    if text.is_empty() {
        return;
    }
    let mut buffer = text.replace("\r\n", "\r").replace('\n', "\r");
    if s.terminal.parser.screen().bracketed_paste() {
        buffer = format!("\x1b[200~{}\x1b[201~", buffer.replace('\x1b', ""));
    }
    write(s, &buffer);
}

pub(super) fn selected(term: &Terminal) -> Option<String> {
    let ((a, x), (b, y)) = term.selection?;
    let text = term.parser.screen().contents_between(a, x, b, y);
    (!text.trim().is_empty()).then_some(text)
}

fn scroll(term: &mut Terminal, lines: isize) {
    let screen = term.parser.screen_mut();
    let next = screen.scrollback().saturating_add_signed(lines);
    screen.set_scrollback(next);
    term.selection = None;
}

fn point(screen: &Screen, x: f32, y: f32, m: grid::Metrics, selection: bool) -> Point {
    let (rows, cols) = screen.size();
    let y = (y / m.h).floor().clamp(0., f32::from(rows - 1)) as u16;
    let x = if selection {
        (x / m.w).round().clamp(0., f32::from(cols))
    } else {
        (x / m.w).floor().clamp(0., f32::from(cols - 1))
    } as u16;
    (y, x)
}

fn mouse(screen: &Screen, (y, x): Point, mods: Mods, button: u8, release: bool) -> Option<String> {
    let mode = screen.mouse_protocol_mode();
    if matches!(mode, Mouse::None) || mods.shift || (release && mode == Mouse::Press) {
        return None;
    }
    let flags = 8 * u8::from(mods.alt) + 16 * u8::from(mods.ctrl);
    let x = x + 1;
    let y = y + 1;
    let phase = if release { 'm' } else { 'M' };
    let encoding = screen.mouse_protocol_encoding();
    if encoding == Encoding::Sgr {
        return Some(format!("\x1b[<{};{x};{y}{phase}", button + flags));
    }
    let code = 32 + flags + if release { 3 } else { button };
    let max = if encoding == Encoding::Default {
        95
    } else {
        2015
    };
    let coord = |n: u16| char::from_u32(u32::from(n.min(max)) + 32).unwrap();
    Some(format!("\x1b[M{}{}{}", code as char, coord(x), coord(y)))
}

pub(super) fn drag(s: &mut State, d: &mut Drag, m: grid::Metrics, tx: &mut Tx) {
    if d.phase == Gesture::Down {
        tx.focus(&s.terminal.key, false);
        if d.press_mods().ctrl || d.press_mods().logo {
            let screen = s.terminal.parser.screen();
            let (y, x) = point(screen, d.x, d.y, m, false);
            if let Some(url) = crate::browser::terminal_link(screen, y, x) {
                d.data = -1.;
                crate::browser::link(s, &url, tx);
                return;
            }
        }
    } else if d.data == -1. {
        return;
    }
    let screen = s.terminal.parser.screen();
    let mode = screen.mouse_protocol_mode();
    if mode != Mouse::None && !d.press_mods().shift {
        let (y, x) = point(screen, d.x, d.y, m, false);
        if d.phase == Gesture::Move
            && (!matches!(mode, Mouse::ButtonMotion | Mouse::AnyMotion)
                || d.data_xy == [x as f32, y as f32])
        {
            tx.live_only();
            return;
        }
        d.data_xy = [x as f32, y as f32];
        let button = if d.phase == Gesture::Move { 32 } else { 0 };
        if let Some(code) = mouse(
            screen,
            (y, x),
            d.press_mods(),
            button,
            d.phase == Gesture::Up,
        ) {
            write(s, &code);
        }
        return;
    }
    let mut a = point(screen, d.start_x, d.start_y, m, true);
    let mut b = point(screen, d.x, d.y, m, true);
    if b < a {
        std::mem::swap(&mut a, &mut b);
    }
    if d.clicks >= 3 {
        a.1 = 0;
        b.1 = screen.size().1;
    } else if d.clicks == 2 {
        let word = |row, col| {
            screen
                .cell(row, col)
                .is_some_and(|c| !c.contents().trim().is_empty())
        };
        while a.1 > 0 && word(a.0, a.1 - 1) {
            a.1 -= 1;
        }
        while b.1 < screen.size().1 && word(b.0, b.1) {
            b.1 += 1;
        }
    }
    s.terminal.selection = (a != b).then_some((a, b));
}

pub(super) fn wheel(s: &mut State, e: WheelEvent, m: grid::Metrics, _tx: &mut Tx) -> bool {
    let term = &mut s.terminal;
    term.wheel += e.dy / m.h;
    let lines = term.wheel.trunc() as isize;
    term.wheel -= lines as f32;
    if lines == 0 {
        return true;
    }
    let screen = term.parser.screen();
    let at = point(screen, e.x, e.y, m, false);
    let direction = if lines > 0 { 64 } else { 65 };
    let mut code = mouse(screen, at, e.mods, direction, false);
    if code.is_none() && screen.alternate_screen() && !e.mods.shift {
        let arrow = if lines > 0 { Key::Up } else { Key::Down };
        code = encode(
            &KeyEvent {
                key: arrow,
                mods: Mods::NONE,
            },
            screen.application_cursor(),
        );
    }
    if let Some(code) = code {
        write(s, &code.repeat(lines.unsigned_abs().min(64)));
    } else {
        scroll(term, lines);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cursor_keys_and_control_chords() {
        let key = |key, mods, app| encode(&KeyEvent { key, mods }, app).unwrap();
        assert_eq!(key(Key::Left, Mods::NONE, false), "\x1b[D");
        assert_eq!(key(Key::Left, Mods::NONE, true), "\x1bOD");
        assert_eq!(key(Key::Up, Mods::CTRL, true), "\x1b[1;5A");
        assert_eq!(key(Key::Command('c'), Mods::CTRL, false), "\x03");
        assert_eq!(key(Key::Text("ø".into()), Mods::NONE, false), "ø");
    }
}
