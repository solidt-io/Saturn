//! Saturn hosts navigation, permissions, inspection and review in native Rune
//! UI. A separate, sandboxed process draws untrusted web content into pixels.
mod address;
mod engine;
mod input;
mod panel;
mod review;
mod settings;
mod static_html;

use crate::settings::{self as preferences, packages};
use crate::style::{c, icon, label, mono, spring};
use crate::{Appearance, Cx, El, Key, KeyEvent, State, Tx, chat, paths, view};
use engine::{Command, Engine, Event, Mode, Navigation, Pick, Selection, Size};
use rune_ui::{
    Color, Cursor, Drag, Phase, Pixels, ScrollSpec, TextEdit, TextStyle, col, el, row, text_input,
};
use saturn_base::protocol::SessionView;
use serde_json::{Value, json};
use std::collections::{BTreeMap, VecDeque};

pub(crate) use input::key;
pub(crate) use panel::{dock, width};
pub(crate) fn terminal_link(
    engine: &dyn crate::terminal::engine::TerminalEngine,
    row: u16,
    col: u16,
) -> Option<String> {
    address::terminal(engine, row, col)
}
pub(crate) use settings::{settings, setup};
pub(crate) use static_html::preview;
pub(crate) const HTML_PREVIEW: Option<fn(&mut State, &str, &mut Tx)> = Some(preview);
const ZOOMS: [u32; 13] = [30, 50, 67, 80, 90, 100, 110, 125, 150, 175, 200, 250, 300];

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Menu {
    #[default]
    Closed,
    Actions,
    Permissions,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Inspector {
    #[default]
    Closed,
    Elements,
    Console,
    Requests,
}

#[derive(Clone, PartialEq)]
struct Target {
    session: String,
    machine: String,
    chat: bool,
}

impl Target {
    fn current(s: &State) -> Option<Self> {
        let row = s.active().filter(|a| !a.archived)?;
        Some(Self {
            session: row.id.clone(),
            machine: s.machine(&row.id).into(),
            chat: row.view == SessionView::Chat,
        })
    }
}

struct Picking {
    target: Target,
    tag: Selection,
    picks: Vec<Pick>,
    busy: bool,
}

#[derive(Default)]
pub(crate) struct Browser {
    open: bool,
    engine: Option<Engine>,
    streaming: bool,
    width: f32,
    viewport: [f32; 2],
    size: Option<Size>,
    resize_at: Option<f64>,
    zoom: u32,
    nav: Navigation,
    address: TextEdit,
    home: TextEdit,
    pixels: Option<Pixels>,
    menu: Menu,
    inspector: Inspector,
    element: Option<Pick>,
    logs: VecDeque<(&'static str, String)>,
    finding: bool,
    search: TextEdit,
    found: bool,
    picking: Option<Picking>,
    serial: u64,
    review: Option<review::Review>,
    html: Option<saturn_design::Preview>,
    html_zoom: u32,
    message: Option<(String, bool)>,
    downloads: VecDeque<engine::Download>,
    permissions: BTreeMap<String, Vec<String>>,
    popup: Option<String>,
    file_request: Option<(u64, u64, bool)>,
    confirm_clear: bool,
    clearing: bool,
    pressed: bool,
    last_motion: f64,
}

pub(crate) fn available(s: &State) -> bool {
    if !packages::visible(s, "browser") {
        return false;
    }
    if !view::components::wraps(s, "browser") {
        return true;
    }
    let Some(list) = packages::catalog(s)["packages"].as_array() else {
        return !packages::supported(s);
    };
    !packages::supported(s)
        || list.iter().any(|entry| {
            let has = |field: &str, needle: &str| {
                entry["manifest"][field]
                    .as_array()
                    .is_some_and(|items| items.iter().any(|v| v == needle))
            };
            entry["installed"] == true
                && entry["enabled"] == true
                && has("views", "browser")
                && has("grants", "browser.open")
        })
}

pub(crate) fn visible(s: &State) -> bool {
    s.browser.open && s.active.is_some() && s.page.is_empty() && available(s)
}

pub(crate) fn overlay(s: &State) -> bool {
    s.browser.html.is_some() || s.browser.review.is_some()
}

pub(crate) fn modal(s: &State, cx: &Cx<State>) -> Option<El> {
    static_html::render(s, cx).or_else(|| review::render(s, cx))
}

fn root() -> std::path::PathBuf {
    paths::paths().data.join("browser-rune")
}

impl Browser {
    fn note(&mut self, text: impl Into<String>) {
        self.message = Some((text.into(), false));
    }
    fn error(&mut self, text: impl Into<String>) {
        self.message = Some((text.into(), true));
    }
    fn send(&mut self, cmd: Command) {
        if let Some(engine) = &self.engine
            && let Err(e) = engine.send(cmd)
        {
            self.error(e.to_string())
        }
    }
    fn reset(&mut self) {
        *self = Self {
            width: self.width,
            home: std::mem::take(&mut self.home),
            serial: self.serial.wrapping_add(1),
            html: self.html.take(),
            html_zoom: self.html_zoom,
            ..Self::default()
        };
    }
    fn cancel(&mut self) {
        self.picking = None;
        self.review = None;
        self.serial = self.serial.wrapping_add(1);
    }
    fn load(&mut self, value: &str) {
        self.address = TextEdit::new(value);
    }
    fn current_size(&self) -> Size {
        let [w, h] = self.viewport;
        Size::from_view(
            if w > 0. { w } else { 560. },
            if h > 0. { h } else { 740. },
            self.zoom,
        )
    }
    fn target(&self) -> Option<&Target> {
        self.picking
            .as_ref()
            .map(|x| &x.target)
            .or_else(|| self.review.as_ref().map(|r| &r.target))
    }
    fn origin(&self) -> Option<String> {
        address::web(&self.nav.url)
            .ok()
            .map(|u| u.origin().ascii_serialization())
    }
    fn current(&self, tag: Selection) -> bool {
        self.nav.epoch == tag.epoch && self.picking.as_ref().is_some_and(|p| p.tag == tag)
    }
    fn zoom(&mut self, next: u32) {
        self.zoom = next.clamp(30, 300);
        if self.engine.is_some() {
            let size = self.current_size();
            self.size = Some(size);
            self.send(Command::Size(size));
        }
    }
    fn step(&mut self, delta: i32) {
        let zoom = if delta > 0 {
            ZOOMS.into_iter().find(|z| *z > self.zoom)
        } else {
            ZOOMS.into_iter().rev().find(|z| *z < self.zoom)
        };
        if let Some(z) = zoom {
            self.zoom(z);
        }
    }
    fn inspect(&mut self, next: Inspector) {
        self.menu = Menu::Closed;
        if (self.inspector == Inspector::Closed) != (next == Inspector::Closed) {
            self.send(Command::Devtools(next != Inspector::Closed));
        }
        self.inspector = next;
    }
    fn select_address(&mut self, tx: &mut Tx) {
        self.address.set_selection(0, self.address.text.len());
        tx.focus_when_shown("browser-address", false);
    }
}

fn open(s: &mut State, url: Option<String>, tx: &mut Tx) {
    if s.active.is_none() {
        s.error = Some("Open a session to use the browser.".into());
        return;
    }
    if !available(s) {
        s.error = Some("Enable a browser provider in Plugins first.".into());
        return;
    }
    if s.browser.clearing {
        s.error = Some("Wait for site data to be cleared.".into());
        return;
    }
    let fresh = !s.browser.open;
    s.page.clear();
    if fresh {
        s.browser.open = true;
        s.browser.width = s.number_preference("browser_width", 560).clamp(320, 3000) as f32;
        s.browser.zoom = s.number_preference("browser_zoom", 100).clamp(30, 300) as u32;
    }
    if !view::components::wraps(s, "browser") {
        return;
    }
    if let Some(url) = url {
        navigate(s, &url, tx)
    } else if fresh && !s.preference("browser_home").trim().is_empty() {
        navigate(s, &s.preference("browser_home").to_owned(), tx)
    } else {
        s.browser.select_address(tx)
    }
}

fn close(s: &mut State, tx: &mut Tx) {
    if s.browser.clearing {
        return;
    }
    s.browser.reset();
    if s.active.is_some() && s.page.is_empty() {
        s.dispatch("focus_chat", tx)
    }
}

pub(crate) fn toggle(s: &mut State, tx: &mut Tx) {
    if visible(s) {
        close(s, tx)
    } else {
        open(s, None, tx)
    }
}

fn navigate(s: &mut State, input: &str, tx: &mut Tx) {
    let target = match address::resolve(input, s.preference("browser_search")) {
        Ok(url) => url,
        Err(e) => {
            s.browser.error(e.to_string());
            return;
        }
    };
    let browser = &mut s.browser;
    browser.cancel();
    browser.element = None;
    browser.menu = Menu::Closed;
    browser.message = None;
    browser.popup = None;
    browser.load(&target);
    browser.nav.url = target.clone();
    browser.nav.loading = true;
    if browser.engine.is_some() {
        browser.send(Command::Navigate(target))
    } else if let Some(wake) = s.settings.layout_wake.clone() {
        let size = browser.current_size();
        match Engine::start(wake, root(), Some((size, target))) {
            Ok(engine) => {
                browser.engine = Some(engine);
                browser.streaming = true;
                browser.size = Some(size);
            }
            Err(e) => {
                browser.error(e.to_string());
                browser.nav.loading = false
            }
        }
    }
    tx.focus_when_shown("browser-screen", false);
}

pub(crate) fn link(s: &mut State, url: &str, tx: &mut Tx) {
    let Ok(url) = address::web(url) else {
        s.error = Some("Invalid web link.".into());
        return;
    };
    let route = s.preference("browser_links");
    if (route == "all" || route == "local" && address::local(&url))
        && s.active.is_some()
        && available(s)
        && view::components::wraps(s, "browser")
    {
        open(s, Some(url.into()), tx);
    } else if let Err(e) = tx.open_url(url.as_str()) {
        s.error = Some(e.to_string())
    }
}

/// A daemon may announce a one-use ticket. Only an approved local owner with
/// the right session active can claim it. Never navigate from the event body.
pub(crate) fn handoff(s: &mut State, data: &Value, tx: &mut Tx) {
    let Some(target) = Target::current(s) else {
        return;
    };
    if !target.machine.is_empty()
        || !s.commands.trusted
        || data["sessionId"] != target.session
        || !data["id"].is_string()
        || !available(s)
        || !view::components::wraps(s, "browser")
    {
        return;
    }
    s.request("", "mcp.browserClaim", data.clone(), move |s, reply, tx| {
        if Target::current(s).as_ref() != Some(&target) || !available(s) || !s.commands.trusted {
            return;
        }
        if let Ok(result) = reply
            && let Some(url) = result["url"].as_str().and_then(|u| address::web(u).ok())
        {
            open(s, Some(url.into()), tx)
        }
    });
    tx.request_poll();
}

fn pick(s: &mut State, mode: Mode, tx: &mut Tx) {
    let Some(target) = Target::current(s) else {
        s.browser.error("Open a session first.");
        return;
    };
    let b = &mut s.browser;
    b.menu = Menu::Closed;
    b.message = None;
    if b.picking.as_ref().is_some_and(|p| p.tag.mode == mode) {
        b.cancel();
        return;
    }
    if b.nav.loading || b.pixels.is_none() {
        b.error("Wait for the page to finish loading.");
        return;
    }
    b.cancel();
    if mode == Mode::Inspect {
        b.inspect(Inspector::Elements)
    }
    let tag = Selection {
        serial: b.serial,
        epoch: b.nav.epoch,
        mode,
    };
    b.picking = Some(Picking {
        target,
        tag,
        picks: Vec::new(),
        busy: false,
    });
    if mode == Mode::Screenshot {
        capture(s)
    }
    tx.focus("browser-screen", false);
}

fn capture(s: &mut State) {
    let b = &mut s.browser;
    let Some(p) = &mut b.picking else { return };
    if p.busy {
        return;
    }
    p.busy = true;
    if p.picks.is_empty() {
        p.tag.mode = Mode::Screenshot
    }
    let tag = p.tag;
    b.send(Command::Capture(tag));
}

pub(crate) fn tick(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    let mut dirty = false;
    if s.browser.open && !available(s) {
        s.browser.reset();
        return true;
    }
    let native = view::components::wraps(s, "browser");
    if !native && s.browser.engine.is_some() && !s.browser.clearing {
        s.browser.reset();
        s.browser.open = true;
        return true;
    }
    let attached = visible(s) && native;
    if s.browser
        .target()
        .is_some_and(|target| !attached || Target::current(s).as_ref() != Some(target))
    {
        s.browser.cancel();
        dirty = true;
    }
    let b = &mut s.browser;
    if b.engine.is_none() {
        return dirty;
    }
    let streaming = attached && b.review.is_none() && b.html.is_none() && !b.clearing;
    if b.streaming != streaming {
        b.streaming = streaming;
        b.send(Command::Visible(streaming));
    }
    if b.resize_at.is_some_and(|at| at <= now) && streaming {
        b.resize_at = None;
        let size = b.current_size();
        if Some(size) != b.size {
            b.size = Some(size);
            b.send(Command::Size(size));
        }
    }
    let updates = b.engine.as_ref().unwrap().updates();
    if let Some(nav) = updates.nav {
        if b.nav.epoch != nav.epoch {
            b.cancel();
            b.element = None;
            b.popup = None;
            b.file_request = None;
        }
        if !b.address.focused && !nav.url.is_empty() {
            b.load(&nav.url)
        }
        b.nav = nav;
        dirty = true;
    }
    if let Some(image) = updates.frame {
        let px = b.pixels.get_or_insert_with(Pixels::new);
        px.set(image.width(), image.height(), image.into_raw());
        dirty = true;
    }
    for event in updates.events {
        dirty = true;
        let b = &mut s.browser;
        match event {
            Event::Closed(error) => {
                b.engine = None;
                b.clearing = false;
                b.streaming = false;
                b.nav.loading = false;
                b.pixels = None;
                b.cancel();
                b.error(error)
            }
            Event::Error(e) => {
                if let Some(p) = &mut b.picking {
                    p.busy = false
                }
                b.error(e)
            }
            Event::Notice(note) => b.note(note),
            Event::Cleared => {
                b.reset();
                s.notice = Some("Saturn browser cookies, storage and cache cleared.".into());
            }
            Event::Copy(epoch, text) if epoch == b.nav.epoch => tx.copy(&text),
            Event::Search(found) => b.found = found,
            Event::Log(category, text) => {
                if b.inspector != Inspector::Closed {
                    if b.logs.len() >= 160 {
                        b.logs.pop_front();
                    }
                    b.logs.push_back((category, text));
                }
            }
            Event::Permissions(origin, permissions) => {
                b.permissions.insert(origin, permissions);
            }
            Event::Popup(url) => b.popup = Some(url),
            Event::Download(download) => {
                b.message = None;
                b.downloads.push_back(download)
            }
            Event::FileRequest(epoch, node, multiple) if epoch == b.nav.epoch => {
                b.file_request = Some((epoch, node, multiple))
            }
            Event::Picked(tag, picks) if b.current(tag) => {
                if tag.mode == Mode::Inspect {
                    b.element = picks.into_iter().next();
                    b.cancel()
                } else if let Some(p) = &mut b.picking {
                    p.picks = picks;
                    p.busy = false
                }
            }
            Event::Captured(tag, picks, image) if b.current(tag) => {
                let target = b.picking.take().unwrap().target;
                review::open(s, target, tag, picks, image, tx);
            }
            _ => {}
        }
    }
    dirty
}

/// Plugins can see which controls to enable without reading any page text,
/// clipboard, URL, image bytes, inspection output or browsing history.
pub(crate) fn selector(s: &State, key: &str) -> Value {
    let b = &s.browser;
    match key {
        "browser.active" => json!(visible(s)),
        "browser.hasPage" => json!(b.pixels.is_some()),
        "browser.back" => json!(b.nav.back),
        "browser.forward" => json!(b.nav.forward),
        "browser.loading" => json!(b.nav.loading),
        "browser.zoom" => json!(if b.open { b.zoom } else { 100 }),
        "browser.picking" => json!(b.picking.is_some()),
        _ => Value::Null,
    }
}

pub(crate) fn offers(s: &State, id: &str) -> bool {
    if id == "browser.preview" {
        return true;
    }
    if !available(s) {
        return false;
    }
    if id == "browser" {
        return true;
    }
    if !view::components::wraps(s, "browser") {
        return false;
    }
    match id {
        "browser.settings" | "browser.address" => true,
        "browser.cancel" => s.browser.picking.is_some(),
        "browser.review" => s
            .browser
            .picking
            .as_ref()
            .is_some_and(|p| p.tag.mode == Mode::Multiple),
        _ => visible(s) && s.browser.engine.is_some(),
    }
}

pub(crate) fn action(s: &mut State, id: &str, tx: &mut Tx) {
    if !offers(s, id) {
        s.notice = Some("Open a page in the browser first.".into());
        return;
    }
    match id {
        "browser.preview" => static_html::file(s, tx),
        "browser.settings" => preferences::open(s, "browser", tx),
        "browser.address" => open(s, None, tx),
        "browser.back" => s.browser.send(Command::History(-1)),
        "browser.forward" => s.browser.send(Command::History(1)),
        "browser.reload" => s.browser.send(Command::Reload),
        "browser.stop" => s.browser.send(Command::Stop),
        "browser.find" => input::find(s, tx),
        "browser.inspect" => pick(s, Mode::Inspect, tx),
        "browser.devtools" => {
            let next = if s.browser.inspector == Inspector::Closed {
                Inspector::Elements
            } else {
                Inspector::Closed
            };
            s.browser.inspect(next);
        }
        "browser.pick" => pick(s, Mode::Single, tx),
        "browser.annotate" => pick(s, Mode::Multiple, tx),
        "browser.screenshot" => pick(s, Mode::Screenshot, tx),
        "browser.review" => capture(s),
        "browser.cancel" => s.browser.cancel(),
        "browser.zoomIn" => s.browser.step(1),
        "browser.zoomOut" => s.browser.step(-1),
        "browser.zoomReset" => s.browser.zoom(100),
        "browser.permissions" => s.browser.menu = Menu::Permissions,
        _ => s.error = Some(format!("Unknown browser command {id}")),
    }
}
