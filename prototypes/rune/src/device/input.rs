use super::*;
use rune_ui::{Drag, Key, KeyEvent, Phase};

pub(super) const SCREEN: &str = "device-screen";

#[derive(Debug, PartialEq)]
pub(super) enum Input {
    Touch([f32; 2], Phase),
    Wheel([f32; 2], f32),
    Text(String),
    Key(&'static str),
    Rotate,
}

impl Input {
    fn request(&self, serial: &str) -> (&'static str, Value) {
        match self {
            Self::Touch([x, y], phase) => (
                "device.touch",
                json!({"serial":serial,"x":x,"y":y,"down":*phase!=Phase::Up}),
            ),
            Self::Wheel([x, y], dy) => {
                ("device.wheel", json!({"serial":serial,"x":x,"y":y,"dy":dy}))
            }
            Self::Text(text) => ("device.key", json!({"serial":serial,"text":text})),
            Self::Key(key) => ("device.key", json!({"serial":serial,"key":key})),
            Self::Rotate => ("device.rotate", json!({"serial":serial})),
        }
    }

    /// Keep a finger down/up pair in order. When a remote host is slow only
    /// adjacent motion samples may be coalesced, never the surrounding keys.
    fn push(self, queue: &mut VecDeque<Self>) {
        match (queue.back_mut(), self) {
            (Some(Self::Touch(old, Phase::Move)), Self::Touch(p, Phase::Move)) => *old = p,
            (Some(Self::Wheel(old, total)), Self::Wheel(p, dy)) => {
                *old = p;
                *total += dy;
            }
            (Some(Self::Text(old)), Self::Text(next)) => old.push_str(&next),
            (_, next) => queue.push_back(next),
        }
    }
}

pub(super) fn enqueue(s: &mut State, input: Input) {
    if s.sample || s.device.current().is_none() {
        return;
    }
    input.push(&mut s.device.inputs);
    drain(s);
}

fn drain(s: &mut State) {
    let d = &mut s.device;
    if d.sending {
        return;
    }
    let Some(serial) = &d.serial else {
        return;
    };
    let Some(next) = d.inputs.pop_front() else {
        return;
    };
    let (method, params) = next.request(serial);
    let generation = d.generation;
    let machine = d.machine.clone();
    d.sending = true;
    s.request(&machine, method, params, move |s, reply, _| {
        if generation != s.device.generation {
            return;
        }
        s.device.sending = false;
        if let Err(message) = reply {
            s.device.error = Some(message);
        }
        drain(s);
    });
}

pub(super) fn at(x: f32, y: f32, w: f32, h: f32) -> [f32; 2] {
    [(x / w.max(1.)).clamp(0., 1.), (y / h.max(1.)).clamp(0., 1.)]
}

pub(super) fn touch(s: &mut State, drag: &mut Drag, tx: &mut Tx) {
    if drag.phase == Phase::Down {
        tx.focus(SCREEN, false);
    }
    enqueue(
        s,
        Input::Touch(at(drag.x, drag.y, drag.w, drag.h), drag.phase),
    );
}

pub(super) fn key(s: &mut State, event: &KeyEvent, _tx: &mut Tx) -> bool {
    let key = match &event.key {
        Key::Text(text) => {
            enqueue(s, Input::Text(text.clone()));
            return true;
        }
        Key::Enter => "Enter",
        Key::Escape => "Escape",
        Key::Backspace => "Backspace",
        Key::Delete => "Delete",
        Key::Tab => "Tab",
        Key::Left => "ArrowLeft",
        Key::Right => "ArrowRight",
        Key::Up => "ArrowUp",
        Key::Down => "ArrowDown",
        Key::Home => "Home",
        Key::End => "End",
        Key::PageUp => "PageUp",
        Key::PageDown => "PageDown",
        _ => return false,
    };
    enqueue(s, Input::Key(key));
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gesture_queue_preserves_transitions() {
        let mut queued = VecDeque::new();
        for point in [
            Input::Touch([0., 0.], Phase::Down),
            Input::Touch([0.3, 0.2], Phase::Move),
            Input::Touch([0.5, 0.4], Phase::Move),
            Input::Touch([0.6, 0.3], Phase::Up),
            Input::Text("æ".into()),
            Input::Text("ø".into()),
            Input::Key("GoBack"),
        ] {
            point.push(&mut queued);
        }
        assert_eq!(queued.len(), 5);
        assert_eq!(queued[1], Input::Touch([0.5, 0.4], Phase::Move));
        assert_eq!(queued[2].request("sample").1["down"], false);
        assert_eq!(queued[3], Input::Text("æø".into()));
        assert_eq!(queued[4], Input::Key("GoBack"));
        assert_eq!(at(55., -2., 45., 24.), [1., 0.]);
    }
}
