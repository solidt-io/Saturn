//! Android pane. Only the session's Saturn daemon may talk to a device. Each
//! stream is scoped to one machine/serial, and has at most one frame in flight.
mod input;
mod markup;
mod view;

use crate::State;
use input::Input;
use markup::Markup;
use rune_ui::{Pixels, TextEdit, Tx};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{HashSet, VecDeque};

pub use view::render;

#[derive(Default, Deserialize)]
struct List {
    running: Vec<Emulator>,
    avds: Vec<Avd>,
    problem: Option<String>,
    sdk: Option<String>,
}

#[derive(Deserialize)]
struct Emulator {
    serial: String,
    avd: String,
    title: String,
    width: u32,
    height: u32,
    viewable: bool,
    booted: bool,
}

#[derive(Deserialize)]
struct Avd {
    name: String,
    title: String,
    api: Option<String>,
}

#[derive(Deserialize)]
struct Apps {
    project: Vec<ProjectApp>,
    installed: Vec<String>,
    apks: Vec<Apk>,
}
#[derive(Deserialize)]
struct ProjectApp {
    name: String,
    package: String,
    dir: String,
}
#[derive(Deserialize)]
struct Apk {
    name: String,
    path: String,
}

#[derive(Default, Clone, Copy, PartialEq)]
enum Menu {
    #[default]
    Closed,
    Devices,
    More,
    Apps,
    Settings,
}

#[derive(Default)]
pub struct Device {
    opened: bool,
    machine: String,
    session: Option<String>,
    generation: u64,
    busy: HashSet<&'static str>,
    list: Option<List>,
    next_list: f64,
    serial: Option<String>,
    starting: Option<String>,
    seq: u64,
    next_frame: f64,
    frame: Option<Pixels>,
    dimensions: [u32; 2],
    viewport: [f32; 2],
    inputs: VecDeque<Input>,
    sending: bool,
    menu: Menu,
    apps: Option<Apps>,
    sdk: TextEdit,
    sample_sdk: String,
    mark: Option<Markup>,
    error: Option<String>,
}

impl Device {
    fn current(&self) -> Option<&Emulator> {
        let serial = self.serial.as_ref()?;
        self.list
            .as_ref()?
            .running
            .iter()
            .find(|e| &e.serial == serial && e.viewable)
    }

    fn choose(&mut self, serial: Option<String>) {
        self.menu = Menu::Closed;
        if serial == self.serial {
            return;
        }
        self.generation = self.generation.wrapping_add(1);
        self.busy.clear();
        self.serial = serial;
        self.starting = None;
        self.seq = 0;
        self.next_frame = 0.;
        self.frame = None;
        self.dimensions = [0, 0];
        self.mark = None;
        self.apps = None;
        self.error = None;
        self.inputs.clear();
        self.sending = false;
    }

    fn set_list(&mut self, list: List) {
        let next = list
            .running
            .iter()
            .filter(|e| e.viewable)
            .min_by_key(|e| self.serial.as_ref() != Some(&e.serial))
            .map(|e| e.serial.clone());
        self.list = Some(list);
        // A list may arrive between the daemon starting an emulator and its
        // start reply. That reply determines which serial to select.
        if self.serial != next && self.starting.is_none() && !self.busy.contains("device.stop") {
            self.choose(next);
        }
    }

    fn reset(&mut self) {
        *self = Self {
            generation: self.generation.wrapping_add(1),
            sample_sdk: std::mem::take(&mut self.sample_sdk),
            ..Default::default()
        };
    }

    fn fit(&self) -> [f32; 2] {
        let mut size = self.dimensions;
        if let Some(mark) = &self.mark {
            size = mark.dimensions();
        } else if size.contains(&0)
            && let Some(e) = self.current()
        {
            size = [e.width, e.height];
        }
        let [w, h] = if size.contains(&0) {
            [1080., 2400.]
        } else {
            size.map(|n| n as f32)
        };
        let [width, height] = self.viewport;
        let reserved = if self.mark.is_some() { 138. } else { 56. };
        let scale = ((width - 44.).max(40.) / w).min((height - 32. - reserved).max(64.) / h);
        [(w * scale).round(), (h * scale).round()]
    }
}

pub fn open(s: &mut State, tx: &mut Tx) {
    let machine = s
        .active
        .as_ref()
        .map(|id| s.machine(id))
        .unwrap_or_default()
        .to_owned();
    if s.device.opened && s.device.machine == machine && s.device.session == s.active {
        return;
    }
    s.device.reset();
    s.device.opened = true;
    s.device.machine = machine;
    s.device.session = s.active.clone();
    refresh(s, tx);
}

pub fn close(s: &mut State, _tx: &mut Tx) {
    // Closing a viewer never powers down an emulator.
    s.device.reset();
}

pub(crate) fn changed(s: &mut State, machine: &str, tx: &mut Tx) {
    if s.device.opened && s.device.machine == machine && !s.sample {
        s.device.next_list = 0.;
        tx.request_poll();
    }
}

pub fn tick(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    if !s.device.opened || s.sample {
        return false;
    }
    if now >= s.device.next_list && !s.device.busy.contains("device.list") {
        refresh(s, tx);
    }
    if now >= s.device.next_frame
        && s.device.mark.is_none()
        && s.device.current().is_some()
        && !s.device.busy.contains("device.frame")
    {
        frame(s, tx);
    }
    false
}

fn request(
    s: &mut State,
    method: &'static str,
    params: Value,
    tx: &mut Tx,
    done: impl FnOnce(&mut State, Value, &mut Tx) -> Result<(), String> + 'static,
) {
    if !s.device.opened || !s.device.busy.insert(method) {
        return;
    }
    let generation = s.device.generation;
    let finish = move |s: &mut State, result: Result<Value, String>, tx: &mut Tx| {
        if generation != s.device.generation {
            return;
        }
        s.device.busy.remove(method);
        if let Err(error) = result.and_then(|v| done(s, v, tx)) {
            s.device.error = Some(error);
            match method {
                "device.start" => s.device.starting = None,
                "device.frame" => {
                    s.device.seq = 0;
                    s.device.next_frame = tx.clock() + 1.5;
                    tx.wake_at(s.device.next_frame);
                }
                "device.apps" | "app.get" => s.device.menu = Menu::Closed,
                _ => {}
            }
        }
    };
    if s.sample {
        let result = match method {
            "device.list" => Ok(json!({"avds":[],"running":[],"sdk":null,"problem":null})),
            "app.get" => Ok(json!({"device_sdk":s.device.sample_sdk})),
            "app.set" => {
                s.device.sample_sdk = params["patch"]["device_sdk"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                Ok(params["patch"].clone())
            }
            _ => Err("Emulator access requires a connected session.".into()),
        };
        finish(s, result, tx);
    } else {
        let machine = s.device.machine.clone();
        s.request(&machine, method, params, finish);
    }
}

fn refresh(s: &mut State, tx: &mut Tx) {
    s.device.next_list = tx.clock() + 5.;
    if !s.sample {
        tx.wake_at(s.device.next_list);
    }
    request(s, "device.list", json!({}), tx, |s, v, tx| {
        let list: List = serde_json::from_value(v).map_err(|e| e.to_string())?;
        if s.device.list.is_none() {
            s.device.error = None;
        }
        s.device.set_list(list);
        if s.device.current().is_some() {
            tx.wake_at(tx.clock());
        }
        Ok(())
    });
}

fn start(s: &mut State, avd: &str, tx: &mut Tx) {
    if s.device.starting.is_some() {
        return;
    }
    s.device.menu = Menu::Closed;
    s.device.starting = Some(avd.to_owned());
    s.device.error = None;
    request(s, "device.start", json!({"avd":avd}), tx, |s, v, tx| {
        let e: Emulator = serde_json::from_value(v).map_err(|e| e.to_string())?;
        s.device.starting = None;
        s.device.choose(Some(e.serial));
        refresh(s, tx);
        Ok(())
    });
}

fn stop(s: &mut State, serial: &str, restart: Option<String>, tx: &mut Tx) {
    s.device.menu = Menu::Closed;
    let id = serial.to_owned();
    request(
        s,
        "device.stop",
        json!({"serial":serial}),
        tx,
        move |s, _, tx| {
            if s.device.serial.as_ref() == Some(&id) {
                s.device.choose(None);
            }
            if let Some(avd) = restart {
                start(s, &avd, tx);
            } else {
                refresh(s, tx);
            }
            Ok(())
        },
    );
}

fn frame(s: &mut State, tx: &mut Tx) {
    let d = &s.device;
    let width = (d.viewport[0] * 2.).round().clamp(120., 2000.) as u32;
    request(
        s,
        "device.frame",
        json!({"serial":d.serial,"after":d.seq,"width":width}),
        tx,
        |s, v, tx| {
            if !v.is_null() {
                let frame = markup::decode(&v, image::ImageFormat::Jpeg)?;
                s.device.seq = v["seq"].as_u64().ok_or("Missing frame sequence")?;
                s.device.dimensions = [frame.width(), frame.height()];
                s.device.frame.get_or_insert_with(Pixels::new).set(
                    frame.width(),
                    frame.height(),
                    frame.into_raw(),
                );
            }
            s.device.next_frame = tx.clock() + 0.02;
            tx.wake_at(s.device.next_frame);
            Ok(())
        },
    );
}

fn apps(s: &mut State, tx: &mut Tx) {
    s.device.menu = Menu::Apps;
    s.device.apps = None;
    request(
        s,
        "device.apps",
        json!({"serial":s.device.serial,"session":s.active}),
        tx,
        |s, v, _| {
            s.device.apps = Some(serde_json::from_value(v).map_err(|e| e.to_string())?);
            Ok(())
        },
    );
}

fn launch(s: &mut State, package: Option<&str>, apk: Option<&str>, tx: &mut Tx) {
    let serial = &s.device.serial;
    s.device.menu = Menu::Closed;
    let (method, params) = if let Some(path) = apk {
        (
            "device.install",
            json!({"serial":serial,"path":path,"package":package}),
        )
    } else {
        ("device.launch", json!({"serial":serial,"package":package}))
    };
    request(s, method, params, tx, |_, _, tx| {
        tx.focus(input::SCREEN, false);
        Ok(())
    });
}

fn settings(s: &mut State, tx: &mut Tx) {
    s.device.menu = Menu::Settings;
    request(s, "app.get", json!({}), tx, |s, v, tx| {
        if s.device.menu == Menu::Settings {
            s.device
                .sdk
                .replace_text(v["device_sdk"].as_str().unwrap_or_default());
            tx.focus("device-sdk", false);
        }
        Ok(())
    });
}

fn save_sdk(s: &mut State, tx: &mut Tx) {
    if s.device.busy.contains("app.get") {
        return;
    }
    request(
        s,
        "app.set",
        json!({"patch":{"device_sdk":s.device.sdk.text.trim()}}),
        tx,
        |s, _, tx| {
            s.device.menu = Menu::Closed;
            refresh(s, tx);
            Ok(())
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listing(serials: &[(&str, bool)]) -> List {
        List {
            running: serials
                .iter()
                .map(|(serial, viewable)| Emulator {
                    serial: serial.to_string(),
                    viewable: *viewable,
                    avd: "test".into(),
                    title: "test".into(),
                    width: 1080,
                    height: 2160,
                    booted: true,
                })
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn keeps_visible_serial_and_invalidates_old_frames_on_switch() {
        let mut d = Device {
            opened: true,
            viewport: [370., 1000.],
            ..Default::default()
        };
        d.set_list(listing(&[("a", false), ("b", true)]));
        assert_eq!(d.serial.as_deref(), Some("b"));
        assert_eq!(d.fit(), [326., 652.]);
        let generation = d.generation;
        d.seq = 11;
        d.inputs.push_back(Input::Key("Enter"));
        d.set_list(listing(&[("a", true), ("b", true)]));
        assert_eq!(d.generation, generation);
        assert_eq!(d.seq, 11);
        d.set_list(listing(&[("a", true)]));
        assert_ne!(d.generation, generation);
        assert!(d.inputs.is_empty());
        assert_eq!(d.seq, 0);
        assert_eq!(d.serial.as_deref(), Some("a"));
        d.set_list(listing(&[]));
        assert!(d.serial.is_none());
    }

    #[test]
    fn polling_does_not_invalidate_pending_start_or_stop_replies() {
        let mut d = Device {
            starting: Some("selected".into()),
            ..Default::default()
        };
        d.set_list(listing(&[("other", true), ("selected", true)]));
        assert!(d.serial.is_none());
        assert_eq!(d.starting.as_deref(), Some("selected"));
        assert_eq!(d.generation, 0);

        d.choose(Some("selected".into()));
        assert!(d.starting.is_none());
        d.busy.insert("device.stop");
        let generation = d.generation;
        d.set_list(listing(&[("other", true)]));
        assert_eq!(d.serial.as_deref(), Some("selected"));
        assert_eq!(d.generation, generation);
        assert!(d.busy.contains("device.stop"));
    }
}
