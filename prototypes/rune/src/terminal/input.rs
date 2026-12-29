use super::*;
use engine::{DragPhase, TerminalEngine};
use rune_ui::{Drag, Key, Mods, Phase as Gesture, WheelEvent};

pub fn key(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if tx.focused() != Some(s.terminal.key.as_str()) || matches!(s.terminal.phase, Phase::Closed) {
        return false;
    }
    if s.commands.binding(ev, tx).is_some() {
        return false;
    }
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
        let n = s.terminal.engine.size().0 as isize;
        scroll(&mut s.terminal, if ev.key == Key::PageUp { n } else { -n });
        return true;
    }
    let Some(input) = s.terminal.engine.encode_key(ev) else {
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
    if s.terminal.engine.bracketed_paste() {
        buffer = format!("\x1b[200~{}\x1b[201~", buffer.replace('\x1b', ""));
    }
    write(s, &buffer);
}

pub(super) fn selected(term: &Terminal) -> Option<String> {
    let ((a, x), (b, y)) = term.selection?;
    let text = term.engine.contents_between(a, x, b, y);
    (!text.trim().is_empty()).then_some(text)
}

fn scroll(term: &mut Terminal, lines: isize) {
    term.engine.scroll_delta(lines);
    term.selection = None;
}

fn point(engine: &dyn TerminalEngine, x: f32, y: f32, m: grid::Metrics, selection: bool) -> Point {
    let (rows, cols) = engine.size();
    let y = (y / m.h).floor().clamp(0., f32::from(rows.saturating_sub(1))) as u16;
    let x = if selection {
        (x / m.w).round().clamp(0., f32::from(cols))
    } else {
        (x / m.w).floor().clamp(0., f32::from(cols.saturating_sub(1)))
    } as u16;
    (y, x)
}

pub(super) fn drag(s: &mut State, d: &mut Drag, m: grid::Metrics, tx: &mut Tx) {
    if d.phase == Gesture::Down {
        tx.focus(&s.terminal.key, false);
        if d.press_mods().ctrl || d.press_mods().logo {
            let (y, x) = point(&*s.terminal.engine, d.x, d.y, m, false);
            if let Some(url) = crate::browser::terminal_link(&*s.terminal.engine, y, x) {
                d.data = -1.;
                crate::browser::link(s, &url, tx);
                return;
            }
        }
    } else if d.data == -1. {
        return;
    }
    if s.terminal.engine.mouse_tracking() && !d.press_mods().shift {
        let (y, x) = point(&*s.terminal.engine, d.x, d.y, m, false);
        let phase = match d.phase {
            Gesture::Down => DragPhase::Press,
            Gesture::Move => DragPhase::Move,
            Gesture::Up => DragPhase::Release,
        };
        if let Some(code) = s
            .terminal
            .engine
            .encode_mouse_drag(x, y, d.x, d.y, d.press_mods(), phase)
        {
            write(s, &code);
        } else if d.phase == Gesture::Move {
            tx.live_only();
        }
        return;
    }
    let eng = &*s.terminal.engine;
    let mut a = point(eng, d.start_x, d.start_y, m, true);
    let mut b = point(eng, d.x, d.y, m, true);
    if b < a {
        std::mem::swap(&mut a, &mut b);
    }
    let cols = eng.size().1;
    if d.clicks >= 3 {
        a.1 = 0;
        b.1 = cols;
    } else if d.clicks == 2 {
        let word = |row, col| {
            eng.cell_contents(row, col)
                .is_some_and(|(text, _)| !text.trim().is_empty())
        };
        while a.1 > 0 && word(a.0, a.1 - 1) {
            a.1 -= 1;
        }
        while b.1 < cols && word(b.0, b.1) {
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
    let (y, x) = point(&*term.engine, e.x, e.y, m, false);
    let up = lines > 0;
    let mut code = term
        .engine
        .encode_mouse_wheel(x, y, e.x, e.y, e.mods, up);
    if code.is_none() && term.engine.alternate_screen() && !e.mods.shift {
        let arrow = if up { Key::Up } else { Key::Down };
        code = term.engine.encode_key(&KeyEvent {
            key: arrow,
            mods: Mods::NONE,
        });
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
    use crate::terminal::engine::encode_legacy_key;

    #[test]
    fn cursor_keys_and_control_chords() {
        let key = |key, mods, app| encode_legacy_key(&KeyEvent { key, mods }, app).unwrap();
        assert_eq!(key(Key::Left, Mods::NONE, false), "\x1b[D");
        assert_eq!(key(Key::Left, Mods::NONE, true), "\x1bOD");
        assert_eq!(key(Key::Up, Mods::CTRL, true), "\x1b[1;5A");
        assert_eq!(key(Key::Command('c'), Mods::CTRL, false), "\x03");
        assert_eq!(key(Key::Text("ø".into()), Mods::NONE, false), "ø");
    }
}
