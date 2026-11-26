//! Saturn's browser: a second webview laid over a spot in the main window that the UI keeps free for it. It has its
//! own cookies and storage under the data dir, and never sees Saturn's UI or its connection to saturnd.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};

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
static PICKING: AtomicBool = AtomicBool::new(false);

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
                    PICKING.store(false, Ordering::SeqCst);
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
        let n = |i: usize| b.get(i).and_then(Value::as_f64).unwrap_or(0.0).round() as i32;
        self.rect
            .set(Rectangle::new(n(0), n(1), n(2).max(1), n(3).max(1)));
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
                PICKING.store(false, Ordering::SeqCst);
                self.holder.hide();
            }
            "close" => {
                PICKING.store(false, Ordering::SeqCst);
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
                        PICKING.store(on, Ordering::SeqCst);
                        let _ = view.evaluate_script(&format!("window.__saturnPick?.({on})"));
                        if on {
                            let _ = view.focus();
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
                let file = r.map_err(|e| e.to_string()).and_then(|s| crop(s, &pick));
                emit(
                    &p,
                    match file {
                        Ok(f) => json!({ "event": "pick", "pick": pick, "file": f }),
                        Err(e) => json!({ "event": "pick", "pick": pick, "error": e }),
                    },
                );
            },
        );
    }
}

/// What a page's pick script says. Picks only count while you are picking.
fn message(body: &str, proxy: &EventLoopProxy<UserEvent>) {
    let Ok(v) = serde_json::from_str::<Value>(body) else {
        return;
    };
    match v.get("saturn").and_then(Value::as_str) {
        Some("pick") if PICKING.swap(false, Ordering::SeqCst) => {
            if let Some(pick) = v.get("pick") {
                let _ = proxy.send_event(UserEvent::BrowserPick(pick.clone()));
            }
        }
        Some("pickEnd") if PICKING.swap(false, Ordering::SeqCst) => {
            emit(proxy, json!({ "event": "pickEnd" }))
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

fn crop(s: gtk::cairo::Surface, pick: &Value) -> Result<capture::Captured, String> {
    let img = gtk::cairo::ImageSurface::try_from(s).map_err(|_| "the page gave no picture")?;
    img.set_device_scale(1.0, 1.0);
    let (w, h) = (img.width() as f64, img.height() as f64);
    let num = |k: &str, i: usize| pick[k][i].as_f64().unwrap_or(0.0);
    let scale = if num("size", 0) > 0.0 {
        w / num("size", 0)
    } else {
        1.0
    };
    let (x, y) = (num("rect", 0), num("rect", 1));
    let mut x0 = ((x - PAD) * scale).clamp(0.0, w);
    let mut y0 = ((y - PAD) * scale).clamp(0.0, h);
    let mut x1 = ((x + num("rect", 2) + PAD) * scale).clamp(0.0, w);
    let mut y1 = ((y + num("rect", 3) + PAD) * scale).clamp(0.0, h);
    if x1 - x0 < 4.0 || y1 - y0 < 4.0 {
        (x0, y0, x1, y1) = (0.0, 0.0, w, h);
    }
    let pb = gtk::gdk::pixbuf_get_from_surface(
        &img,
        x0 as i32,
        y0 as i32,
        (x1 - x0) as i32,
        (y1 - y0) as i32,
    )
    .ok_or("could not cut out the element")?;
    std::fs::create_dir_all(capture::dir()).map_err(|e| e.to_string())?;
    let path = capture::dir().join(format!("pick-{}.png", capture::stamp()));
    pb.savev(&path, "png", &[]).map_err(|e| e.to_string())?;
    capture::captured(&path, "image")
}
