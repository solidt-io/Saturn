use super::*;
use rune_ui::{Mods, WheelEvent};

fn mods(m: Mods) -> u8 {
    u8::from(m.alt) + 2 * u8::from(m.ctrl) + 4 * u8::from(m.logo) + 8 * u8::from(m.shift)
}

pub(super) fn find(s: &mut State, tx: &mut Tx) {
    let b = &mut s.browser;
    b.menu = Menu::Closed;
    b.finding = true;
    b.found = true;
    b.search.set_selection(0, b.search.text.len());
    tx.focus_when_shown("browser-find", false);
}

pub(super) fn search(s: &mut State, reverse: bool) {
    let b = &mut s.browser;
    b.send(Command::Find(
        b.search.text.chars().take(4096).collect(),
        reverse,
    ));
}

pub(super) fn end_find(s: &mut State, tx: &mut Tx) {
    s.browser.finding = false;
    s.browser.send(Command::Find(String::new(), false));
    tx.focus("browser-screen", false);
}

pub(crate) fn key(s: &mut State, e: &KeyEvent, tx: &mut Tx) -> bool {
    if !visible(s) || !view::components::wraps(s, "browser") || overlay(s) {
        return false;
    }
    let scoped = tx.focused().is_some_and(|id| id.starts_with("browser-"));
    if e.key == Key::Escape {
        if s.browser.menu != Menu::Closed {
            s.browser.menu = Menu::Closed
        } else if s.browser.picking.is_some() {
            s.browser.cancel()
        } else if scoped && s.browser.finding {
            end_find(s, tx)
        } else if tx.focused() == Some("browser-address") {
            let value = s.browser.nav.url.clone();
            s.browser.load(&value);
            tx.focus("browser-screen", false);
        } else {
            return false;
        }
        return true;
    }
    if e.is_command('l') && !e.mods.shift && (scoped || !tx.text_focused()) {
        s.browser.select_address(tx);
        return true;
    }
    if !scoped {
        return false;
    }
    if e.mods.alt && matches!(e.key, Key::Left | Key::Right) {
        s.browser
            .send(Command::History(if e.key == Key::Left { -1 } else { 1 }));
    } else if e.is_command('r') && !e.mods.shift || e.key == Key::Function(5) {
        s.browser.send(Command::Reload);
    } else if e.is_command('f') && !e.mods.shift {
        find(s, tx)
    } else if e.is_command('i') && e.mods.shift || e.key == Key::Function(12) {
        let inspector = if s.browser.inspector == Inspector::Closed {
            Inspector::Elements
        } else {
            Inspector::Closed
        };
        s.browser.inspect(inspector);
    } else if e.is_command('-') {
        s.browser.step(-1)
    } else if e.is_command('+') || e.is_command('=') {
        s.browser.step(1)
    } else if e.is_command('0') {
        s.browser.zoom(100)
    } else {
        return false;
    }
    true
}

pub(super) fn page_key(s: &mut State, e: &KeyEvent, tx: &mut Tx) -> bool {
    if key(s, e, tx) {
        return true;
    }
    let b = &mut s.browser;
    if e.is_command('c') || e.key == Key::Insert && e.mods.ctrl {
        b.send(Command::Copy(b.nav.epoch));
        return true;
    }
    if e.is_command('v') || e.key == Key::Insert && e.mods.shift {
        tx.request_paste();
        return true;
    }
    // Preserve user bindings such as Ctrl+Shift+O while focus is on a site.
    if e.mods.shift && (e.mods.ctrl || e.mods.logo) && s.commands.binding(e, tx).is_some() {
        return false;
    }
    let (key, code, vk, text) = match &e.key {
        Key::Text(t) => {
            if t.chars().count() != 1 || !t.is_ascii() {
                paste(s, t, tx);
                return true;
            }
            let ch = t.to_ascii_uppercase().chars().next().unwrap();
            let code = if ch.is_ascii_alphabetic() {
                format!("Key{ch}")
            } else if ch.is_ascii_digit() {
                format!("Digit{ch}")
            } else if ch == ' ' {
                "Space".into()
            } else {
                String::new()
            };
            (t.clone(), code, ch as u32, t.clone())
        }
        Key::Command(c) => {
            if !matches!(c, 'a' | 'x' | 'y' | 'z') && s.commands.binding(e, tx).is_some() {
                return false;
            }
            (
                c.to_string(),
                format!("Key{}", c.to_ascii_uppercase()),
                c.to_ascii_uppercase() as u32,
                String::new(),
            )
        }
        key => {
            let (name, vk) = match key {
                Key::Enter => ("Enter", 13),
                Key::Backspace => ("Backspace", 8),
                Key::Tab => ("Tab", 9),
                Key::Escape => ("Escape", 27),
                Key::PageUp => ("PageUp", 33),
                Key::PageDown => ("PageDown", 34),
                Key::End => ("End", 35),
                Key::Home => ("Home", 36),
                Key::Left => ("ArrowLeft", 37),
                Key::Up => ("ArrowUp", 38),
                Key::Right => ("ArrowRight", 39),
                Key::Down => ("ArrowDown", 40),
                Key::Insert => ("Insert", 45),
                Key::Delete => ("Delete", 46),
                _ => return false,
            };
            (
                name.into(),
                name.into(),
                vk,
                if vk == 13 { "\r".into() } else { String::new() },
            )
        }
    };
    let mut event = json!({"type":"keyDown","key":key,"code":code,"windowsVirtualKeyCode":vk,"modifiers":mods(e.mods)});
    event["text"] = json!(text);
    if e.is_command('a') {
        event["commands"] = json!(["SelectAll"])
    }
    b.send(Command::Input("Input.dispatchKeyEvent", event.clone()));
    event["type"] = json!("keyUp");
    event["text"] = json!("");
    event["commands"] = json!([]);
    b.send(Command::Input("Input.dispatchKeyEvent", event));
    true
}

pub(super) fn paste(s: &mut State, text: &str, _: &mut Tx) {
    if text.len() <= 1024 * 1024 {
        s.browser
            .send(Command::Input("Input.insertText", json!({"text":text})))
    } else {
        s.browser
            .error("Paste a smaller selection (1 MiB maximum).")
    }
}

pub(super) fn drag(s: &mut State, d: &mut Drag, tx: &mut Tx) {
    let b = &mut s.browser;
    if d.phase == Phase::Down {
        tx.focus("browser-screen", false);
        b.menu = Menu::Closed;
        b.pressed = b.picking.is_none();
    }
    let Some(size) = b.size else { return };
    let [x, y] = size.at(d.x, d.y, d.w, d.h);
    if let Some(p) = &mut b.picking {
        if d.phase == Phase::Down && !p.busy {
            p.busy = true;
            let tag = p.tag;
            b.send(Command::Pick(tag, [x, y]));
        }
        return;
    }
    if !b.pressed {
        return;
    }
    let kind = match d.phase {
        Phase::Down => "mousePressed",
        Phase::Move => "mouseMoved",
        Phase::Up => {
            b.pressed = false;
            "mouseReleased"
        }
    };
    b.send(Command::Input(
        "Input.dispatchMouseEvent",
        json!({
            "type":kind,"x":x,"y":y,"button":"left","buttons":u8::from(b.pressed),
            "modifiers":mods(d.press_mods()),"clickCount":d.clicks.clamp(1,3)
        }),
    ))
}

pub(super) fn hover(s: &mut State, x: f32, y: f32, tx: &mut Tx) {
    let b = &mut s.browser;
    let Some(size) = b.size else { return };
    if b.pressed || b.picking.is_some() || tx.clock() - b.last_motion < 0.015 {
        return;
    }
    b.last_motion = tx.clock();
    let [w, h] = b.viewport;
    let [x, y] = size.at(x, y, w, h);
    b.send(Command::Input(
        "Input.dispatchMouseEvent",
        json!({"type":"mouseMoved","x":x,"y":y}),
    ));
    tx.live_only();
}

pub(super) fn wheel(s: &mut State, e: WheelEvent, _: &mut Tx) -> bool {
    let b = &mut s.browser;
    let Some(size) = b.size else { return false };
    if e.mods.ctrl {
        b.step(if e.dy > 0. { 1 } else { -1 });
        return true;
    }
    // Avoid reusing stale selection geometry after a viewport scroll.
    if b.picking.as_ref().is_some_and(|p| !p.picks.is_empty()) {
        b.note("Review or cancel the selected elements before scrolling.");
        return true;
    }
    let [w, h] = b.viewport;
    let [x, y] = size.at(e.x, e.y, w, h);
    b.send(Command::Input(
        "Input.dispatchMouseEvent",
        json!({
            "type":"mouseWheel","x":x,"y":y,"deltaX":-e.dx,"deltaY":-e.dy,"modifiers":mods(e.mods)
        }),
    ));
    true
}
