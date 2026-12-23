//! Saturn's browser: a second webview laid over a spot in the main window that the UI keeps free for it. It has its
//! own cookies and storage under the data dir, and never sees Saturn's UI or its connection to saturnd.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use gtk::gdk::Rectangle;
use gtk::prelude::*;
use serde_json::{Value, json};
use tao::event_loop::EventLoopProxy;
use webkit2gtk::{
    LoadEvent, SnapshotOptions, SnapshotRegion, WebViewExt, WebsiteDataManagerExtManual,
    WebsiteDataTypes,
};
use wry::{
    NewWindowResponse, WebContext, WebView, WebViewBuilder, WebViewBuilderExtUnix, WebViewExtUnix,
};

use crate::{UserEvent, capture};

/// Set while you pick an element, so a page can't hand Saturn an element on its own.
static PICKING: AtomicU64 = AtomicU64::new(0);
static BATCH: AtomicU64 = AtomicU64::new(0);

const PICK_JS: &str = include_str!("pick.js");
/// Room around a picked element in its picture, in CSS pixels.
const PAD: f64 = 8.0;

struct Page {
    view: WebView,
    _context: WebContext,
}

pub struct Browser {
    stack: gtk::Overlay,
    holder: gtk::Box,
    rect: Rc<Cell<Rectangle>>,
    page: Option<Page>,
}

fn allowed(url: &str) -> bool {
    ["http:", "https:", "about:", "data:", "blob:", "file:"]
        .iter()
        .any(|s| url.starts_with(s))
}

// Wry falls back to the working directory on desktops without XDG download settings.
fn download_path(
    folder: &std::path::Path,
    suggested: &std::path::Path,
) -> Option<std::path::PathBuf> {
    let name = suggested.file_name()?;
    std::fs::create_dir_all(folder).ok()?;
    let file = folder.join(name);
    if !file.try_exists().ok()? {
        return Some(file);
    }
    let stem = file.file_stem()?.to_string_lossy();
    let ext = file
        .extension()
        .map(|s| format!(".{}", s.to_string_lossy()))
        .unwrap_or_default();
    (1..=9999)
        .map(|i| folder.join(format!("{stem} ({i}){ext}")))
        .find(|p| matches!(p.try_exists(), Ok(false)))
}

fn emit(proxy: &EventLoopProxy<UserEvent>, v: Value) {
    let _ = proxy.send_event(UserEvent::Emit("browser", v));
}

fn state(v: &webkit2gtk::WebView) -> Value {
    json!({
        "event": "state",
        "url": v.uri().map(|u| u.to_string()).unwrap_or_default(),
        "title": v.title().map(|t| t.to_string()).unwrap_or_default(),
        "loading": v.is_loading(),
        "progress": v.estimated_load_progress(),
        "back": v.can_go_back(),
        "forward": v.can_go_forward(),
    })
}

impl Browser {
    /// Puts an overlay in the window's box; Saturn's own webview goes into it as the main child.
    pub fn new(vbox: &gtk::Box) -> Self {
        let stack = gtk::Overlay::new();
        vbox.pack_start(&stack, true, true, 0);
        let holder = gtk::Box::new(gtk::Orientation::Vertical, 0);
        stack.add_overlay(&holder);
        let rect = Rc::new(Cell::new(Rectangle::new(0, 0, 1, 1)));
        let r = rect.clone();
        stack.connect_get_child_position(move |_, _| Some(r.get()));
        Self {
            stack,
            holder,
            rect,
            page: None,
        }
    }

    pub fn stack(&self) -> &gtk::Overlay {
        &self.stack
    }

    pub fn ready(&self) {
        self.stack.show_all();
        self.holder.hide();
    }

    /// Makes the view if there is none yet, starting at `first`; true when it was made now.
    fn open(&mut self, proxy: &EventLoopProxy<UserEvent>, first: &str) -> Result<bool, String> {
        let made = self.page.is_none();
        if made {
            let dir = saturn_base::paths::paths().data.join("browser");
            let mut context = WebContext::new(Some(dir));
            let (ipc, load, done) = (proxy.clone(), proxy.clone(), proxy.clone());
            let started = proxy.clone();
            let view = WebViewBuilder::new_with_web_context(&mut context)
                .with_devtools(true)
                .with_url(if allowed(first) { first } else { "about:blank" })
                .with_initialization_script_for_main_only(PICK_JS, true)
                .with_navigation_handler(|url| allowed(&url))
                .with_new_window_req_handler(move |url, _| {
                    if allowed(&url) {
                        let _ = load.send_event(UserEvent::BrowserLoad(url));
                    }
                    NewWindowResponse::Deny
                })
                .with_download_started_handler(move |_, path| {
                    use gtk::glib;
                    let dir = glib::user_special_dir(glib::UserDirectory::Downloads)
                        .filter(|p| p.is_absolute())
                        .unwrap_or_else(|| glib::home_dir().join("Downloads"));
                    let Some(dest) = download_path(&dir, path) else {
                        emit(&started, json!({"event":"downloaded","ok":false}));
                        return false;
                    };
                    *path = dest;
                    let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
                    emit(&started, json!({ "event": "download", "name": name }));
                    true
                })
                .with_download_completed_handler(move |_, path, ok| {
                    emit(
                        &done,
                        json!({ "event": "downloaded", "path": path, "ok": ok }),
                    );
                })
                .with_ipc_handler(move |req| message(req.body(), &ipc))
                .build_gtk(&self.holder)
                .map_err(|e| format!("could not open the browser: {e}"))?;
            let wv = view.webview();
            let p = proxy.clone();
            wv.connect_load_changed(move |v, e| {
                if e == LoadEvent::Committed {
                    PICKING.store(0, Ordering::SeqCst);
                }
                emit(&p, state(v));
            });
            let p = proxy.clone();
            wv.connect_uri_notify(move |v| emit(&p, state(v)));
            let p = proxy.clone();
            wv.connect_title_notify(move |v| emit(&p, state(v)));
            let p = proxy.clone();
            wv.connect_estimated_load_progress_notify(move |v| emit(&p, state(v)));
            self.holder.show_all();
            self.page = Some(Page {
                view,
                _context: context,
            });
        }
        Ok(made)
    }

    fn place(&self, p: &Value) {
        let Some(b) = p.get("bounds").and_then(Value::as_array) else {
            return;
        };
        // GTK uses logical pixels. WebKit CSS pixels can differ at non-default DPI.
        let scale = |i: usize, allocated: i32| {
            p["viewport"][i]
                .as_f64()
                .filter(|v| *v > 0.0 && allocated > 1)
                .map_or(1.0, |v| allocated as f64 / v)
        };
        let sx = scale(0, self.stack.allocated_width());
        let sy = scale(1, self.stack.allocated_height());
        let n = |i: usize| b.get(i).and_then(Value::as_f64).unwrap_or(0.0);
        let x = (n(0) * sx).round() as i32;
        let y = (n(1) * sy).round() as i32;
        let right = ((n(0) + n(2)) * sx).round() as i32;
        let bottom = ((n(1) + n(3)) * sy).round() as i32;
        self.rect.set(Rectangle::new(
            x,
            y,
            right.saturating_sub(x).max(1),
            bottom.saturating_sub(y).max(1),
        ));
        self.holder.queue_resize();
    }

    pub fn load(&self, url: &str) {
        if let Some(page) = &self.page {
            let _ = page.view.load_url(url);
        }
    }

    /// One request from the UI's browser pane; `reply` answers it.
    pub fn handle(
        &mut self,
        p: &Value,
        proxy: &EventLoopProxy<UserEvent>,
        reply: impl FnOnce(Result<Value, String>) + Send + 'static,
    ) {
        let op = p.get("op").and_then(Value::as_str).unwrap_or_default();
        let url = p.get("url").and_then(Value::as_str).unwrap_or_default();
        let r = match op {
            "show" => self.open(proxy, url).map(|made| {
                if !made && allowed(url) {
                    self.load(url);
                }
            }),
            "bounds" | "hide" | "close" | "clear" => Ok(()),
            _ if self.page.is_none() => Err("The browser is not open.".to_owned()),
            _ => Ok(()),
        };
        if let Err(e) = r {
            return reply(Err(e));
        }
        match op {
            "show" => {
                self.place(p);
                self.holder.show();
            }
            "bounds" => self.place(p),
            "hide" => {
                PICKING.store(0, Ordering::SeqCst);
                if let Some(page) = &self.page {
                    let _ = page.view.evaluate_script("window.__saturnPick?.(false)");
                }
                self.holder.hide();
            }
            "close" => {
                PICKING.store(0, Ordering::SeqCst);
                self.holder.hide();
                self.page = None;
            }
            "clear" => return self.clear(reply),
            _ => {
                let page = self.page.as_ref().unwrap();
                let (view, wv) = (&page.view, page.view.webview());
                match op {
                    "navigate" if allowed(url) => {
                        let _ = view.load_url(url);
                    }
                    "navigate" => return reply(Err(format!("Saturn's browser can't open {url}"))),
                    "back" => wv.go_back(),
                    "forward" => wv.go_forward(),
                    "reload" => wv.reload(),
                    "stop" => wv.stop_loading(),
                    "zoom" => {
                        let level = p.get("level").and_then(Value::as_f64).unwrap_or(1.0);
                        let _ = view.zoom(level.clamp(0.3, 3.0));
                    }
                    "pick" => {
                        let on = p.get("on").and_then(Value::as_bool).unwrap_or(false);
                        let id = p["id"].as_u64().unwrap_or_default();
                        let batch = p["batch"].as_bool().unwrap_or(false);
                        BATCH.store(if batch { id } else { 0 }, Ordering::SeqCst);
                        PICKING.store(if on { id } else { 0 }, Ordering::SeqCst);
                        let _ = view
                            .evaluate_script(&format!("window.__saturnPick?.({on},{id},{batch})"));
                        if on {
                            let _ = view.focus();
                        }
                    }
                    "review" => {
                        let id = p["id"].as_u64().unwrap_or_default();
                        if id != 0 && PICKING.load(Ordering::SeqCst) == id {
                            let _ = view.evaluate_script(&format!("window.__saturnReview?.({id})"));
                        }
                    }
                    "focus" => {
                        let _ = view.focus();
                    }
                    "inspect" => view.open_devtools(),
                    other => return reply(Err(format!("unknown browser request: {other}"))),
                }
            }
        }
        reply(Ok(Value::Null));
    }

    /// Forgets every site's cookies, storage and cache.
    fn clear(&self, reply: impl FnOnce(Result<Value, String>) + Send + 'static) {
        let manager = self
            .page
            .as_ref()
            .and_then(|p| p.view.webview().website_data_manager());
        match manager {
            Some(m) => m.clear(
                WebsiteDataTypes::all(),
                webkit2gtk::glib::TimeSpan(0),
                None::<&webkit2gtk::gio::Cancellable>,
                move |r| reply(r.map(|_| Value::Null).map_err(|e| e.to_string())),
            ),
            None => {
                let dir = saturn_base::paths::paths().data.join("browser");
                let r = match std::fs::remove_dir_all(dir) {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
                    _ => Ok(Value::Null),
                };
                reply(r);
            }
        }
    }

    /// Takes a picture of the page around the element you picked, and tells the UI about both.
    pub fn picked(&self, pick: Value, proxy: &EventLoopProxy<UserEvent>) {
        let Some(page) = &self.page else { return };
        let p = proxy.clone();
        page.view.webview().snapshot(
            SnapshotRegion::Visible,
            SnapshotOptions::NONE,
            None::<&webkit2gtk::gio::Cancellable>,
            move |r| {
                let file = r.map_err(|e| e.to_string()).and_then(|s| crop(s, if pick["batch"] == true { &Value::Null } else { &pick["picks"][0] }));
                emit(
                    &p,
                    match file {
                        Ok(f) => json!({ "event": "pick", "id":pick["id"], "picks":pick["picks"], "file": f }),
                        Err(e) => json!({ "event": "pick", "id":pick["id"], "picks":pick["picks"], "error": e }),
                    },
                );
            },
        );
    }
}

/// What a page's pick script says. Picks only count while you are picking.
fn message(body: &str, proxy: &EventLoopProxy<UserEvent>) {
    if body.len() > 128 * 1024 {
        return;
    }
    let Ok(v) = serde_json::from_str::<Value>(body) else {
        return;
    };
    match v.get("saturn").and_then(Value::as_str) {
        Some("pick" | "pickEnd") => {
            let Some(id) = v["id"].as_u64().filter(|id| *id != 0) else {
                return;
            };
            if PICKING
                .compare_exchange(id, 0, Ordering::SeqCst, Ordering::SeqCst)
                .is_err()
            {
                return;
            }
            if v["saturn"] == "pick"
                && body.len() <= 128 * 1024
                && v["picks"].as_array().is_some_and(|a| {
                    a.len() <= 12
                        && (BATCH.load(Ordering::SeqCst) == id
                            || (a.len() == 1 && a[0].is_object()))
                })
            {
                let _ = proxy.send_event(UserEvent::BrowserPick(
                    json!({"id":id,"batch":BATCH.load(Ordering::SeqCst)==id,"picks":v["picks"]}),
                ));
            } else {
                emit(
                    proxy,
                    json!({ "event": "pickEnd", "id":id, "moved":v["moved"] == true }),
                );
            }
        }
        Some("key") => {
            let key = match v.get("key").and_then(Value::as_str) {
                Some("url") => "url",
                Some("toggle") => "toggle",
                _ => return,
            };
            let _ = proxy.send_event(UserEvent::BrowserKey(key));
        }
        _ => {}
    }
}

fn capture_bounds(w: f64, h: f64, pick: &Value) -> Result<(f64, f64, f64, f64), String> {
    if pick.is_null() {
        return Ok((0., 0., w, h));
    }
    let num = |k: &str, i: usize| {
        pick[k][i]
            .as_f64()
            .filter(|n| n.is_finite())
            .ok_or("Invalid element bounds")
    };
    let (vw, vh) = (num("size", 0)?, num("size", 1)?);
    let (x, y, width, height) = (
        num("rect", 0)?,
        num("rect", 1)?,
        num("rect", 2)?,
        num("rect", 3)?,
    );
    if vw <= 0.
        || vh <= 0.
        || width <= 0.
        || height <= 0.
        || x >= vw
        || y >= vh
        || x + width <= 0.
        || y + height <= 0.
    {
        return Err("The element is outside the visible page".into());
    }
    let (sx, sy) = (w / vw, h / vh);
    Ok((
        ((x - PAD) * sx).floor().clamp(0., w),
        ((y - PAD) * sy).floor().clamp(0., h),
        ((x + width + PAD) * sx).ceil().clamp(0., w),
        ((y + height + PAD) * sy).ceil().clamp(0., h),
    ))
}

#[test]
fn annotation_keeps_the_viewport_and_single_pick_only_the_element() {
    assert_eq!(
        capture_bounds(1200., 900., &Value::Null).unwrap(),
        (0., 0., 1200., 900.)
    );
    let pick = json!({"size":[600,450],"rect":[30,40,120,24]});
    assert_eq!(
        capture_bounds(1200., 900., &pick).unwrap(),
        (44., 64., 316., 144.)
    );
    assert!(capture_bounds(1200., 900., &json!({})).is_err());
    assert!(
        capture_bounds(
            1200.,
            900.,
            &json!({"size":[600,450],"rect":[650,200,30,30]})
        )
        .is_err()
    );
}

fn crop(s: gtk::cairo::Surface, pick: &Value) -> Result<capture::Captured, String> {
    let img = gtk::cairo::ImageSurface::try_from(s).map_err(|_| "the page gave no picture")?;
    img.set_device_scale(1.0, 1.0);
    let (x0, y0, x1, y1) = capture_bounds(img.width() as f64, img.height() as f64, pick)?;
    let pb = gtk::gdk::pixbuf_get_from_surface(
        &img,
        x0 as i32,
        y0 as i32,
        (x1 - x0) as i32,
        (y1 - y0) as i32,
    )
    .ok_or("could not cut out the element")?;
    let path = capture::dir()?.join(format!("pick-{}.png", capture::stamp()));
    pb.savev(&path, "png", &[]).map_err(|e| e.to_string())?;
    capture::captured(&path, "image")
}

#[test]
fn downloads_use_the_selected_folder_and_preserve_existing_files() {
    let tmp = tempfile::tempdir().unwrap();
    let folder = tmp.path().join("Downloads");
    let file = download_path(&folder, std::path::Path::new("/other/report.pdf")).unwrap();
    assert_eq!(file, folder.join("report.pdf"));
    std::fs::write(&file, b"first").unwrap();
    assert_eq!(
        download_path(&folder, &file).unwrap(),
        folder.join("report (1).pdf")
    );
    assert_eq!(std::fs::read(file).unwrap(), b"first");
}
