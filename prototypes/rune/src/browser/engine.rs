//! Browser backend. A worker owns the Chromium process and DevTools pipe.
//! The UI sees typed commands, a bounded event log and only the newest frame.
//! Web content never receives an IPC object, a daemon socket or a client token.
mod capture;
mod logs;
mod profile;
mod wire;

use super::address;
use anyhow::{Context, Result, bail, ensure};
use image::RgbaImage;
use rune_ui::Waker;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver, SyncSender, TryRecvError},
};
use std::time::{Duration, Instant};
use wire::Wire;

#[derive(Default, Clone, Debug)]
pub struct Navigation {
    pub epoch: u64,
    pub url: String,
    pub title: String,
    pub loading: bool,
    pub back: bool,
    pub forward: bool,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Pick {
    pub selector: String,
    pub html: String,
    pub css: String,
    /// Coordinates relative to the captured viewport, including offscreen edges.
    pub rect: [f32; 4],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Inspect,
    Single,
    Multiple,
    Screenshot,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    pub serial: u64,
    pub epoch: u64,
    pub mode: Mode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size {
    pub width: u32,
    pub height: u32,
    pub zoom: u32,
}

impl Size {
    pub fn from_view(w: f32, h: f32, zoom: u32) -> Self {
        let scale = (w / 2560.).max(h / 1800.).max(1.);
        Self {
            width: (w / scale).round().clamp(64., 2560.) as u32,
            height: (h / scale).round().clamp(64., 1800.) as u32,
            zoom: zoom.clamp(30, 300),
        }
    }
    fn css(self) -> [u32; 2] {
        [self.width, self.height].map(|n| (n * 100 / self.zoom).max(1))
    }
    fn accepts_frame(self, (width, height): (u32, u32)) -> bool {
        let [w, h] = self.css().map(|css| (css * self.zoom + 50) / 100);
        width.abs_diff(w) <= 1 && height.abs_diff(h) <= 1
    }
    pub fn at(self, x: f32, y: f32, w: f32, h: f32) -> [f32; 2] {
        let [width, height] = self.css();
        [x / w.max(1.) * width as f32, y / h.max(1.) * height as f32]
    }
}

#[derive(Clone, Debug)]
pub struct Download {
    pub id: String,
    pub name: String,
    pub bytes: u64,
    pub origin: String,
}

pub enum Command {
    Navigate(String),
    History(i32),
    Reload,
    Stop,
    Size(Size),
    Visible(bool),
    Devtools(bool),
    Pick(Selection, [f32; 2]),
    Capture(Selection),
    Find(String, bool),
    Copy(u64),
    Input(&'static str, Value),
    Grant(String, Vec<String>),
    Download(String, bool),
    ChooseFiles(u64, u64, Vec<PathBuf>),
}

pub enum Event {
    Error(String),
    Closed(String),
    Notice(String),
    Picked(Selection, Vec<Pick>),
    Captured(Selection, Vec<Pick>, RgbaImage),
    Copy(u64, String),
    Search(bool),
    Popup(String),
    Download(Download),
    FileRequest(u64, u64, bool),
    Permissions(String, Vec<String>),
    Log(&'static str, String),
    Cleared,
}

#[derive(Default)]
pub struct Updates {
    pub nav: Option<Navigation>,
    pub frame: Option<RgbaImage>,
    pub events: VecDeque<Event>,
}

#[derive(Clone)]
struct Out {
    data: Arc<Mutex<Updates>>,
    wake: Waker,
    closed: Arc<AtomicBool>,
}

impl Out {
    fn update(&self, f: impl FnOnce(&mut Updates)) {
        if self.closed.load(Ordering::Acquire) {
            return;
        }
        if let Ok(mut updates) = self.data.lock() {
            f(&mut updates);
        }
        (self.wake)();
    }
    fn emit(&self, event: Event) {
        self.update(|u| {
            if matches!(event, Event::Log(..)) && u.events.len() >= 64 {
                return;
            }
            if u.events.len() >= 128 {
                u.events.pop_front();
            }
            u.events.push_back(event)
        })
    }
}

pub struct Engine {
    tx: SyncSender<Command>,
    out: Out,
}

impl Engine {
    pub fn start(wake: Waker, root: PathBuf, initial: Option<(Size, String)>) -> Result<Self> {
        let out = Out {
            data: Arc::default(),
            wake,
            closed: Arc::new(AtomicBool::new(false)),
        };
        let (tx, rx) = mpsc::sync_channel(256);
        let handle = out.clone();
        std::thread::Builder::new()
            .name("saturn-browser".into())
            .spawn(move || {
                let result = if let Some((size, url)) = initial {
                    Page::open(&root, size, handle.clone()).and_then(|mut page| page.run(rx, url))
                } else {
                    profile::Profile::clear(&root).map(|_| handle.emit(Event::Cleared))
                };
                if let Err(e) = result {
                    handle.emit(Event::Closed(format!("{e:#}")))
                }
            })?;
        Ok(Self { tx, out })
    }

    pub fn send(&self, command: Command) -> Result<()> {
        self.tx
            .try_send(command)
            .map_err(|_| anyhow::anyhow!("Browser is busy. Try again."))
    }
    pub fn updates(&self) -> Updates {
        self.out
            .data
            .lock()
            .map(|mut u| std::mem::take(&mut *u))
            .unwrap_or_default()
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.out.closed.store(true, Ordering::Release)
    }
}

struct Page {
    // Drop the transport before releasing the profile lease.
    wire: Wire,
    profile: profile::Profile,
    out: Out,
    size: Size,
    visible: bool,
    nav: Navigation,
    frame: String,
    history: Vec<i64>,
    index: usize,
    downloads: BTreeMap<String, Download>,
    next_frame: Instant,
    next_title: Instant,
    pending_frame: Option<Value>,
}

impl Page {
    fn open(root: &std::path::Path, size: Size, out: Out) -> Result<Self> {
        let profile = profile::Profile::open(root)?;
        let mut wire = Wire::spawn(&profile)?;
        wire.call("Page.enable", json!({}))?;
        wire.call("Target.setDiscoverTargets", json!({"discover":true}))?;
        wire.call(
            "Page.setInterceptFileChooserDialog",
            json!({"enabled":true}),
        )?;
        wire.call("Browser.grantPermissions", json!({"permissions":[]}))?;
        wire.call("Browser.setDownloadBehavior",json!({
            "behavior":"allowAndName","downloadPath":profile.downloads.path(),"eventsEnabled":true
        }))?;
        let frame = wire.call("Page.getFrameTree", json!({}))?["frameTree"]["frame"]["id"]
            .as_str()
            .context("Missing page frame")?
            .to_owned();
        let mut page = Self {
            wire,
            profile,
            out,
            size,
            frame,
            nav: Navigation::default(),
            visible: false,
            history: vec![],
            index: 0,
            downloads: BTreeMap::new(),
            next_frame: Instant::now(),
            next_title: Instant::now(),
            pending_frame: None,
        };
        page.resize(size)?;
        page.visible(true)?;
        Ok(page)
    }

    fn resize(&mut self, size: Size) -> Result<()> {
        let [w, h] = size.css();
        self.wire.call(
            "Emulation.setDeviceMetricsOverride",
            json!({
                "mobile":false,"width":w,"height":h,"deviceScaleFactor":size.zoom as f64/100.0,
                "screenWidth":w,"screenHeight":h
            }),
        )?;
        self.size = size;
        self.pending_frame = None;
        Ok(())
    }

    fn visible(&mut self, on: bool) -> Result<()> {
        if on != self.visible {
            if on {
                self.wire.call(
                    "Page.startScreencast",
                    json!({"format":"jpeg","quality":90,"everyNthFrame":1}),
                )?;
            } else {
                self.wire.call("Page.stopScreencast", json!({}))?;
            }
            self.visible = on;
        }
        Ok(())
    }

    fn run(&mut self, commands: Receiver<Command>, url: String) -> Result<()> {
        self.navigate(&url)?;
        while !self.out.closed.load(Ordering::Acquire) {
            let mut active = false;
            for _ in 0..24 {
                let command = match commands.try_recv() {
                    Ok(command) => command,
                    Err(TryRecvError::Disconnected) => return Ok(()),
                    Err(TryRecvError::Empty) => break,
                };
                if let Err(e) = self.command(command) {
                    self.out.emit(Event::Error(format!("{e:#}")))
                }
                active = true;
            }
            for _ in 0..48 {
                let timeout = if active {
                    Duration::ZERO
                } else {
                    Duration::from_millis(12)
                };
                let Some(message) = self.wire.event(timeout)? else {
                    break;
                };
                self.event(message)?;
                active = true;
            }
            self.draw()?;
            if self.visible && !self.nav.loading && Instant::now() >= self.next_title {
                self.refresh_title();
            }
        }
        Ok(())
    }

    fn navigate(&mut self, url: &str) -> Result<()> {
        if url != "about:blank" {
            address::web(url)?;
        }
        self.wire
            .send("Page.navigate", json!({"url":url,"transitionType":"typed"}))?;
        Ok(())
    }

    fn command(&mut self, command: Command) -> Result<()> {
        match command {
            Command::Navigate(url) => self.navigate(&url)?,
            Command::Stop => {
                self.wire.send("Page.stopLoading", json!({}))?;
            }
            Command::Reload => {
                self.wire.send("Page.reload", json!({}))?;
            }
            Command::History(delta) => {
                let entry = self
                    .index
                    .checked_add_signed(delta as isize)
                    .and_then(|i| self.history.get(i))
                    .context("No page in that direction")?;
                self.wire
                    .send("Page.navigateToHistoryEntry", json!({"entryId":entry}))?;
            }
            Command::Size(size) => self.resize(size)?,
            Command::Visible(on) => self.visible(on)?,
            Command::Devtools(on) => logs::enable(&mut self.wire, on)?,
            Command::Pick(tag, point) => self.pick(tag, point)?,
            Command::Capture(tag) => self.capture(tag)?,
            Command::Find(search, reverse) => {
                let found = self
                    .evaluate(json!({"action":"find","search":search,"reverse":reverse}))?
                    == true;
                self.out.emit(Event::Search(found));
            }
            Command::Copy(epoch) if self.nav.epoch == epoch => {
                if let Some(text) = self
                    .evaluate(json!({"action":"copy"}))?
                    .as_str()
                    .filter(|s| !s.is_empty())
                {
                    self.out.emit(Event::Copy(epoch, text.to_owned()))
                }
            }
            Command::Input(method, params) => {
                if matches!(params["type"].as_str(), Some("mouseReleased" | "keyUp"))
                    || method == "Input.insertText"
                {
                    self.next_title = Instant::now() + Duration::from_millis(90);
                }
                self.wire.send(method, params)?;
            }
            Command::Grant(origin, permissions) => {
                ensure!(
                    address::web(&self.nav.url)?.origin().ascii_serialization() == origin,
                    "The page changed. Review permissions again."
                );
                self.wire.call(
                    "Browser.grantPermissions",
                    json!({"origin":origin,"permissions":permissions}),
                )?;
                self.out.emit(Event::Permissions(origin, permissions))
            }
            Command::Download(id, allow) => {
                let download = self.downloads.remove(&id).context("The download expired")?;
                let path = self.profile.downloads.path().join(&id);
                if allow {
                    let folder = saturn_base::paths::home().join("Downloads");
                    let dest = profile::save(&path, &download.name, &folder)?;
                    self.out
                        .emit(Event::Notice(format!("Saved {}", dest.display())))
                } else {
                    std::fs::remove_file(path)?;
                }
            }
            Command::ChooseFiles(epoch, node, files) if self.nav.epoch == epoch => {
                ensure!(
                    files.len() <= 64 && files.iter().all(|p| p.is_absolute() && p.is_file()),
                    "Choose at most 64 regular files"
                );
                self.wire.call(
                    "DOM.setFileInputFiles",
                    json!({"backendNodeId":node,"files":files}),
                )?;
            }
            Command::Copy(_) | Command::ChooseFiles(..) => {}
        }
        Ok(())
    }

    fn publish(&self) {
        self.out.update(|u| u.nav = Some(self.nav.clone()));
    }

    fn history(&mut self) -> Result<()> {
        let value = self.wire.call("Page.getNavigationHistory", json!({}))?;
        self.index = value["currentIndex"].as_u64().unwrap_or(0) as usize;
        self.history = value["entries"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v["id"].as_i64())
            .collect();
        self.nav.back = self.index > 0;
        self.nav.forward = self.index + 1 < self.history.len();
        self.publish();
        Ok(())
    }

    fn event(&mut self, mut message: Value) -> Result<()> {
        let p = &message["params"];
        match message["method"].as_str().unwrap_or_default() {
            "Page.screencastFrame" => {
                let id = p["sessionId"].clone();
                if self.visible {
                    self.pending_frame = Some(message["params"].take());
                }
                self.wire
                    .send("Page.screencastFrameAck", json!({"sessionId":id}))?;
            }
            "Page.loadEventFired" => self.refresh_title(),
            "Page.frameStartedLoading" if p["frameId"] == self.frame => {
                self.nav.loading = true;
                self.nav.epoch += 1;
                self.publish();
            }
            "Page.frameNavigated" if p["frame"].get("parentId").is_none() => {
                let frame = &p["frame"];
                self.frame = frame["id"]
                    .as_str()
                    .context("Missing top-level frame")?
                    .to_owned();
                self.nav.url = frame["unreachableUrl"]
                    .as_str()
                    .or_else(|| frame["url"].as_str())
                    .unwrap_or_default()
                    .into();
                self.nav.title.clear();
                self.nav.epoch += 1;
                self.pending_frame = None;
                self.publish();
            }
            "Page.navigatedWithinDocument" if p["frameId"] == self.frame => {
                self.nav.url = p["url"].as_str().unwrap_or_default().into();
                self.nav.epoch += 1;
                self.history()?;
            }
            "Page.frameStoppedLoading" if p["frameId"] == self.frame => {
                self.nav.loading = false;
                self.history()?;
            }
            "Target.targetInfoChanged" if p["targetInfo"]["targetId"] == self.wire.target => {
                self.nav.title = p["targetInfo"]["title"]
                    .as_str()
                    .unwrap_or_default()
                    .chars()
                    .take(180)
                    .collect();
                self.publish();
            }
            "Target.targetCreated"
                if p["targetInfo"]["type"] == "page"
                    && p["targetInfo"]["targetId"] != self.wire.target =>
            {
                self.wire.send(
                    "Target.closeTarget",
                    json!({"targetId":p["targetInfo"]["targetId"]}),
                )?;
            }
            "Target.targetDestroyed" if p["targetId"] == self.wire.target => {
                bail!("The page closed. Enter an address to reopen the browser.")
            }
            "Page.windowOpen" if p["userGesture"] == true => {
                if let Some(url) = p["url"].as_str().and_then(|u| address::web(u).ok()) {
                    self.out.emit(Event::Popup(url.to_string()))
                }
            }
            "Page.javascriptDialogOpening" => self
                .out
                .emit(Event::Notice("A site dialog was dismissed.".into())),
            "Page.fileChooserOpened" if p["frameId"] == self.frame => {
                if let Some(node) = p["backendNodeId"].as_u64() {
                    self.out.emit(Event::FileRequest(
                        self.nav.epoch,
                        node,
                        p["mode"] == "selectMultiple",
                    ))
                }
            }
            "Browser.downloadWillBegin" => {
                if let Some(id) = p["guid"]
                    .as_str()
                    .filter(|id| uuid::Uuid::parse_str(id).is_ok())
                {
                    if self.downloads.len() >= 8 {
                        self.wire
                            .send("Browser.cancelDownload", json!({"guid":id}))?;
                        self.out
                            .emit(Event::Error("Review earlier downloads first.".into()));
                    } else {
                        let name = profile::suggested_name(
                            p["suggestedFilename"].as_str().unwrap_or_default(),
                        );
                        let origin = address::web(p["url"].as_str().unwrap_or_default())
                            .map(|url| url.origin().ascii_serialization())
                            .unwrap_or_else(|_| "Page".into());
                        self.downloads.insert(
                            id.into(),
                            Download {
                                id: id.into(),
                                name: name.clone(),
                                bytes: 0,
                                origin,
                            },
                        );
                        self.out.emit(Event::Notice(format!("Downloading {name}…")));
                    }
                }
            }
            "Browser.downloadProgress" => {
                let id = p["guid"].as_str().unwrap_or_default();
                if let Some(download) = self.downloads.get_mut(id) {
                    let size = p["totalBytes"]
                        .as_f64()
                        .unwrap_or_default()
                        .max(p["receivedBytes"].as_f64().unwrap_or_default())
                        as u64;
                    if size > 512 << 20 {
                        self.wire
                            .send("Browser.cancelDownload", json!({"guid":id}))?;
                        self.downloads.remove(id);
                        self.out
                            .emit(Event::Error("The download exceeds 512 MiB.".into()))
                    } else if p["state"] == "completed" {
                        download.bytes = size;
                        self.out.emit(Event::Download(download.clone()))
                    } else if p["state"] == "canceled" {
                        self.downloads.remove(id);
                        self.out
                            .emit(Event::Error("The download was cancelled.".into()))
                    }
                }
            }
            "diagnostic" => {
                let category = if p["category"] == "Requests" {
                    "Requests"
                } else {
                    "Console"
                };
                self.out.emit(Event::Log(
                    category,
                    p["text"].as_str().unwrap_or_default().into(),
                ))
            }
            _ => {
                if let Some(error) = message["result"]["errorText"]
                    .as_str()
                    .filter(|s| *s != "net::ERR_ABORTED")
                {
                    self.nav.loading = false;
                    self.publish();
                    self.out.emit(Event::Error(error.into()))
                }
            }
        }
        Ok(())
    }

    fn refresh_title(&mut self) {
        // Headless Chromium does not always publish targetInfoChanged after
        // document.title changes without a new navigation.
        self.next_title = Instant::now() + Duration::from_secs(2);
        if let Ok(Value::String(title)) = self.evaluate(json!({"action":"title"}))
            && title != self.nav.title
        {
            self.nav.title = title;
            self.publish();
        }
    }

    fn draw(&mut self) -> Result<()> {
        if self.visible
            && Instant::now() >= self.next_frame
            && let Some(data) = self.pending_frame.take()
        {
            let image = crate::markup::decode(&data, image::ImageFormat::Jpeg)
                .map_err(anyhow::Error::msg)?;
            // Chromium can send one JPEG from the previous surface (even
            // with the new dimensions in metadata). Never stretch it under
            // the pointer. The frame was already acknowledged in event().
            if !self.size.accepts_frame(image.dimensions()) {
                return Ok(());
            }
            self.out.update(|u| u.frame = Some(image));
            self.next_frame = Instant::now() + Duration::from_millis(28);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn viewport_zoom_scales_both_input_and_page() {
        let size = Size::from_view(500., 800., 125);
        assert_eq!(size.css(), [400, 640]);
        assert_eq!(size.at(250., 200., 500., 800.), [200., 160.]);
    }

    #[test]
    fn only_a_frame_for_the_current_surface_is_presented() {
        let size = Size::from_view(640., 480., 100);
        assert!(size.accepts_frame((640, 480)));
        assert!(!size.accepts_frame((640, 405)));
        let fractional = Size::from_view(639., 479., 125);
        assert!(fractional.accepts_frame((638, 479)));
        assert!(!fractional.accepts_frame((511, 383)));
        let zoomed = Size::from_view(640., 480., 200);
        assert!(zoomed.accepts_frame((640, 480)));
    }

    #[test]
    #[ignore = "requires a sandboxed Chromium, launches only an isolated local fixture"]
    fn chromium_frame_inspection_input_zoom_and_capture() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let out = Out {
            data: Arc::default(),
            wake: Arc::new(|| {}),
            closed: Arc::new(AtomicBool::new(false)),
        };
        let size = Size::from_view(640., 480., 100);
        let mut page = Page::open(&dir.path().join("browser"), size, out.clone())?;
        page.wire.call("Page.setDocumentContent",json!({"frameId":page.frame,"html":r#"
            <!doctype html><style>body{margin:0}button{width:120px;height:60px;background:#0153dc}</style>
            <button id="test" onclick="this.textContent='Selected'">Pick</button>
            <input id="pass" type="password" value="sensitive">
            <script>document.title=window.saturnHost?'unsafe':'fixture'</script>
            "#}))?;
        let until = Instant::now() + Duration::from_secs(8);
        while Instant::now() < until {
            if let Some(message) = page.wire.event(Duration::from_millis(32))? {
                page.event(message)?;
            }
            page.draw()?;
            if !page.nav.loading
                && page.nav.title == "fixture"
                && out.data.lock().unwrap().frame.is_some()
                && !page.wire.moved()
            {
                break;
            }
        }
        assert_eq!(page.nav.title, "fixture");
        assert_eq!(
            out.data
                .lock()
                .unwrap()
                .frame
                .as_ref()
                .unwrap()
                .dimensions(),
            (640, 480)
        );
        let point = [15., 15.];
        let single = Selection {
            serial: 1,
            epoch: page.nav.epoch,
            mode: Mode::Single,
        };
        page.pick(single, point)?;
        let Event::Captured(_, elements, image) =
            out.data.lock().unwrap().events.pop_back().unwrap()
        else {
            bail!("No capture")
        };
        assert_eq!(image.dimensions(), (120, 60));
        assert_eq!(elements[0].selector, "button#test");
        assert!(elements[0].html.contains("Pick"));
        assert!(!elements[0].html.contains("onclick"));
        assert!(elements[0].css.contains("rgb(1, 83, 220)"));
        page.command(Command::Size(Size::from_view(640., 480., 200)))?;
        for kind in ["mousePressed", "mouseReleased"] {
            page.wire.call(
                "Input.dispatchMouseEvent",
                json!({"type":kind,"x":15,"y":15,"button":"left","clickCount":1}),
            )?;
        }
        page.pick(single, point)?;
        let Event::Captured(_, elements, image) =
            out.data.lock().unwrap().events.pop_back().unwrap()
        else {
            bail!("No zoomed capture")
        };
        assert_eq!(image.dimensions(), (240, 120));
        assert!(elements[0].html.contains("Selected"));
        let batch = Selection {
            mode: Mode::Multiple,
            serial: 2,
            ..single
        };
        page.pick(batch, point)?;
        page.capture(batch)?;
        let Event::Captured(_, elements, image) =
            out.data.lock().unwrap().events.pop_back().unwrap()
        else {
            bail!("No selection")
        };
        assert_eq!(image.dimensions(), (640, 480));
        assert_eq!(elements.len(), 1);
        assert_eq!(elements[0].selector, "button#test");
        page.pick(batch, point)?;
        let Event::Picked(_, elements) = out.data.lock().unwrap().events.pop_back().unwrap() else {
            bail!("No selection")
        };
        assert!(elements.is_empty());
        Ok(())
    }
}
