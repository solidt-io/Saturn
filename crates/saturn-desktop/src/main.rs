#[cfg(not(target_os = "linux"))]
compile_error!("saturn-desktop is built on WebKitGTK and runs on Linux only");

mod browser;
mod capture;
mod conn;
mod env;
mod native;
mod shortcuts;
mod ui;
mod voice;
mod workspace_export;

use std::rc::Rc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde::Deserialize;
use serde_json::Value;
use tao::dpi::{LogicalPosition, LogicalSize};
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy, EventLoopWindowTarget};
use tao::platform::unix::{WindowBuilderExtUnix, WindowExtUnix};
use tao::window::{Window, WindowBuilder};
use wry::http::{Request, Response, header::CONTENT_TYPE};
use wry::{NewWindowResponse, WebView, WebViewBuilder, WebViewBuilderExtUnix};

enum UserEvent {
    Reply(u64, Result<Value, String>),
    Devtools,
    /// Tells the page something it didn't ask for, through window.__saturnEvent.
    Emit(&'static str, Value),
    OverlayOpen(capture::Client, u64),
    OverlayClose,
    OverlayScript(String),
    OverlayInput(bool),
    /// A request for the browser pane, which lives on the main thread with the window.
    Browser(Value, u64),
    /// A page in the browser asked to open another; it opens in the same view.
    BrowserLoad(String),
    BrowserPick(Value),
    /// One of Saturn's shortcuts, pressed while the browser had the keyboard.
    BrowserKey(&'static str),
}

/// The see-through window over the window being captured, where you draw.
struct Overlay {
    webview: WebView,
    window: Window,
}

/// The overlay's Hyprland address and the window under it, once it is placed.
static PLACED: Mutex<Option<(String, String)>> = Mutex::new(None);
/// Bumped each time an overlay opens or closes, so the thread keeping an old one in place stops.
static GENERATION: AtomicU64 = AtomicU64::new(0);

type Dist = std::sync::Arc<Result<std::path::PathBuf, Vec<std::path::PathBuf>>>;

fn serve(dist: &Dist, req: &Request<Vec<u8>>) -> Response<std::borrow::Cow<'static, [u8]>> {
    match &**dist {
        Ok(root) => ui::serve(root, req),
        Err(tried) => Response::builder()
            .header(CONTENT_TYPE, "text/html; charset=utf-8")
            .body(ui::missing_page(tried).into_bytes().into())
            .unwrap_or_else(|_| Response::new(Vec::new().into())),
    }
}

#[derive(Deserialize)]
struct Call {
    id: u64,
    method: String,
    #[serde(default)]
    params: Value,
}

/// Where the page may be: the bundled UI, or the vite dev server named by SATURN_DEV_URL.
struct Origins {
    dev: Option<String>,
}

impl Origins {
    fn inside(&self, url: &str) -> bool {
        let under = |base: &str| {
            url == base
                || url
                    .strip_prefix(base)
                    .is_some_and(|rest| rest.starts_with('/'))
        };
        under(ui::ORIGIN) || self.dev.as_deref().is_some_and(under)
    }
}

fn main() -> anyhow::Result<()> {
    env::prepare();
    gtk::glib::set_prgname(Some("saturn"));
    gtk::glib::set_application_name("Saturn");

    let origins = Rc::new(Origins {
        dev: std::env::var("SATURN_DEV_URL")
            .ok()
            .filter(|u| !u.is_empty())
            .map(|u| u.trim_end_matches('/').to_owned()),
    });
    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    let window = WindowBuilder::new()
        .with_title("Saturn")
        .with_inner_size(LogicalSize::new(1440.0, 900.0))
        .with_position(LogicalPosition::new(80.0, 60.0))
        .build(&event_loop)?;

    let dist: Dist = std::sync::Arc::new(ui::dist_dir());
    if let Err(tried) = &*dist {
        eprintln!("saturn-desktop: no built UI in {tried:?}");
    }
    let base = origins.dev.clone().unwrap_or_else(|| ui::ORIGIN.to_owned());
    let url = match &origins.dev {
        Some(dev) => format!("{dev}/"),
        None => format!("{}/index.html", ui::ORIGIN),
    };
    let overlay_dist = dist.clone();
    let overlay_origins = origins.clone();
    let main_proxy = proxy.clone();

    let nav = origins.clone();
    let ipc = origins.clone();
    let parent = window.gtk_window().clone();
    let mut browser = browser::Browser::new(
        window
            .default_vbox()
            .ok_or_else(|| anyhow::anyhow!("the window has no GTK box for the webview"))?,
    );
    let webview = WebViewBuilder::new()
        .with_background_color((15, 17, 21, 255))
        .with_initialization_script_for_main_only(workspace_export::INIT,true)
        .with_devtools(true)
        .with_custom_protocol(ui::SCHEME.into(), move |_, req| serve(&dist, &req))
        // The page never leaves Saturn; a web link it tries to follow opens in the browser instead.
        .with_navigation_handler(move |url| {
            let ok = nav.inside(&url);
            if !ok {
                native::open_external(&url);
            }
            ok
        })
        .with_new_window_req_handler(|url, _| {
            native::open_external(&url);
            NewWindowResponse::Deny
        })
        .with_ipc_handler(move |req: Request<String>| {
            if !ipc.inside(&req.uri().to_string()) {
                return;
            }
            match serde_json::from_str::<Call>(req.body()) {
                Ok(call) if call.method=="workspace.exportV1" => {
                    if let Err(e)=workspace_export::write(&saturn_base::paths::paths().state,call.params){
                        eprintln!("saturn-desktop: workspace migration: {e:#}");
                    }
                }
                Ok(call) => dispatch(call, &proxy, &parent),
                Err(e) => eprintln!("saturn-desktop: bad host request: {e}"),
            }
        })
        .with_url(url)
        .build_gtk(browser.stack())?;
    browser.ready();

    let mut overlay: Option<Overlay> = None;
    event_loop.run(move |event, target, flow| {
        *flow = ControlFlow::Wait;
        match event {
            Event::UserEvent(UserEvent::Emit(name, value)) => {
                let _ = webview.evaluate_script(&format!(
                    "window.__saturnEvent?.({}, {value})",
                    Value::from(name)
                ));
            }
            Event::UserEvent(UserEvent::OverlayOpen(over, id)) => {
                close_overlay(&mut overlay);
                let r = open_overlay(
                    target,
                    window.gtk_window(),
                    &over,
                    &overlay_dist,
                    &overlay_origins,
                    &format!("{base}/overlay.html"),
                    &main_proxy,
                );
                match r {
                    Ok(o) => {
                        overlay = Some(o);
                        keep_placed(over, id, main_proxy.clone());
                    }
                    Err(e) => {
                        let _ = main_proxy.send_event(UserEvent::Reply(id, Err(e)));
                    }
                }
            }
            Event::UserEvent(UserEvent::OverlayClose) => close_overlay(&mut overlay),
            Event::UserEvent(UserEvent::Browser(params, id)) => {
                let p = main_proxy.clone();
                browser.handle(&params, &main_proxy, move |r| {
                    let _ = p.send_event(UserEvent::Reply(id, r));
                });
            }
            Event::UserEvent(UserEvent::BrowserLoad(url)) => browser.load(&url),
            Event::UserEvent(UserEvent::BrowserPick(pick)) => browser.picked(pick, &main_proxy),
            Event::UserEvent(UserEvent::BrowserKey(key)) => {
                let _ = webview.focus();
                let _ = webview.evaluate_script(&format!(
                    "window.__saturnEvent?.(\"browser\", {})",
                    serde_json::json!({ "event": "key", "key": key })
                ));
            }
            Event::UserEvent(UserEvent::OverlayScript(js)) => {
                if let Some(o) = &overlay {
                    let _ = o.webview.evaluate_script(&js);
                }
            }
            Event::UserEvent(UserEvent::OverlayInput(on)) => {
                if let Some(o) = &overlay {
                    let _ = o.window.set_ignore_cursor_events(!on);
                }
            }
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                window_id,
                ..
            } if overlay.as_ref().is_some_and(|o| o.window.id() == window_id) => {
                close_overlay(&mut overlay);
                let _ = main_proxy.send_event(UserEvent::Emit(
                    "capture",
                    serde_json::json!({ "event": "closed" }),
                ));
            }
            Event::UserEvent(UserEvent::Reply(id, result)) => {
                let (ok, value) = match result {
                    Ok(v) => (true, v),
                    Err(e) => (false, Value::String(e)),
                };
                if let Err(e) =
                    webview.evaluate_script(&format!("window.__saturnReply?.({id}, {ok}, {value})"))
                {
                    eprintln!("saturn-desktop: could not answer host request {id}: {e}");
                }
            }
            Event::UserEvent(UserEvent::Devtools) => {
                if webview.is_devtools_open() {
                    webview.close_devtools();
                } else {
                    webview.open_devtools();
                }
            }
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                window_id,
                ..
            } if window_id == window.id() => {
                close_overlay(&mut overlay);
                voice::shutdown();
                shortcuts::disable();
                capture::shutdown();
                *flow = ControlFlow::Exit;
            }
            _ => {}
        }
    });
}

/// The host requests the UI makes through src/host.ts; each one is answered with a Reply event.
fn dispatch(call: Call, proxy: &EventLoopProxy<UserEvent>, parent: &gtk::ApplicationWindow) {
    let id = call.id;
    let p = proxy.clone();
    let reply = move |r: Result<Value, String>| {
        let _ = p.send_event(UserEvent::Reply(id, r));
    };
    let param = |k: &str| match call.params.get(k) {
        Some(Value::String(s)) => s.clone(),
        Some(v) => v.to_string(),
        None => String::new(),
    };
    match call.method.as_str() {
        "connection" => {
            // A reloaded renderer has lost its recording state. Do not leave an
            // invisible recorder, microphone or global binding behind.
            shortcuts::disable();
            let _ = proxy.send_event(UserEvent::OverlayClose);
            std::thread::spawn(move || {
                voice::shutdown();
                capture::shutdown();
                let r = conn::connection().map_err(|e| format!("{e:#}"));
                reply(r.and_then(|c| serde_json::to_value(c).map_err(|e| e.to_string())));
            });
        }
        "pickFolder" => native::pick_folder(parent, move |r| reply(r.map(Value::from))),
        "clipboardRead" => native::clipboard_read(move |t| reply(Ok(Value::String(t)))),
        "clipboardWrite" => {
            native::clipboard_write(&param("text"));
            reply(Ok(Value::Null));
        }
        "openExternal" => {
            native::open_external(&param("url"));
            reply(Ok(Value::Null));
        }
        "voiceStart" => reply(voice::start().map(Value::from)),
        "voiceStop" => {
            let id = call.params["id"].as_u64().unwrap_or_default();
            let discard = call.params["discard"] == true;
            std::thread::spawn(move || reply(voice::finish(id, discard).map(Value::from)));
        }
        "captureCheck" => reply(Ok(capture::check())),
        "captureGlobal" if call.params["enabled"] == true => shortcuts::enable(proxy.clone(), id),
        "captureGlobal" => {
            shortcuts::disable();
            reply(Ok(Value::Null));
        }
        "captureWindows" => {
            std::thread::spawn(move || {
                reply(
                    capture::windows()
                        .and_then(|w| serde_json::to_value(w).map_err(|e| e.to_string())),
                )
            });
        }
        "captureOverlay" => {
            let target = param("target");
            let p = proxy.clone();
            if target.is_empty() || target == "null" {
                let _ = p.send_event(UserEvent::OverlayClose);
                return reply(Ok(Value::Null));
            }
            std::thread::spawn(move || match capture::client(&target) {
                Ok(c) => {
                    let _ = p.send_event(UserEvent::OverlayOpen(c, id));
                }
                Err(e) => reply(Err(e)),
            });
        }
        "captureDraw" => {
            let on = call
                .params
                .get("draw")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let _ = proxy.send_event(UserEvent::OverlayInput(on));
            let _ = proxy.send_event(UserEvent::OverlayScript(format!(
                "window.__overlay?.({})",
                call.params
            )));
            std::thread::spawn(move || {
                if let Some((over, under)) = PLACED.lock().unwrap().clone() {
                    capture::focus(if on { &over } else { &under });
                }
                reply(Ok(Value::Null));
            });
        }
        "captureOverlayCommand" => {
            let _ = proxy.send_event(UserEvent::OverlayScript(format!(
                "window.__overlay?.({})",
                call.params
            )));
            reply(Ok(Value::Null));
        }
        "captureShoot" => {
            let target = param("target");
            let p = proxy.clone();
            std::thread::spawn(move || {
                let r = {
                    // The drawing stays in the picture; the overlay's own frame and hint don't.
                    let _ = p.send_event(UserEvent::OverlayScript(bare(true)));
                    std::thread::sleep(Duration::from_millis(150));
                    let r = capture::shoot(&target);
                    let _ = p.send_event(UserEvent::OverlayScript(bare(false)));
                    r
                };
                reply(r.and_then(|c| serde_json::to_value(c).map_err(|e| e.to_string())));
            });
        }
        "captureRecord" => {
            let target = param("target");
            let microphone = call
                .params
                .get("microphone")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let fps = call.params.get("fps").and_then(Value::as_u64).unwrap_or(30) as u32;
            let p = proxy.clone();
            std::thread::spawn(move || {
                let _ = p.send_event(UserEvent::OverlayScript(
                    "window.__overlay?.({bare:true,recording:true})".into(),
                ));
                std::thread::sleep(Duration::from_millis(150));
                let r = capture::client(&target).and_then(|c| capture::record(&c, fps, microphone));
                if r.is_err() {
                    let _ = p.send_event(UserEvent::OverlayScript(bare(false)));
                }
                reply(r.map(|_| Value::Null));
            });
        }
        "captureStop" => {
            let p = proxy.clone();
            std::thread::spawn(move || {
                let r = capture::stop();
                let _ = p.send_event(UserEvent::OverlayScript(bare(false)));
                reply(r.and_then(|c| serde_json::to_value(c).map_err(|e| e.to_string())));
            });
        }
        "captureRead" => {
            let file = param("file");
            let num = |k: &str| call.params.get(k).and_then(Value::as_u64).unwrap_or(0);
            let (offset, len) = (num("offset"), num("length"));
            std::thread::spawn(move || reply(capture::read(&file, offset, len)));
        }
        "captureDiscard" => reply(capture::discard(&param("file")).map(|_| Value::Null)),
        "browser" => {
            let _ = proxy.send_event(UserEvent::Browser(call.params, id));
        }
        "devtools" => {
            let _ = proxy.send_event(UserEvent::Devtools);
            reply(Ok(Value::Null));
        }
        other => reply(Err(format!("unknown host request: {other}"))),
    }
}

fn bare(on: bool) -> String {
    format!("window.__overlay?.({{\"bare\":{on},\"recording\":false}})")
}

fn close_overlay(overlay: &mut Option<Overlay>) {
    GENERATION.fetch_add(1, Ordering::SeqCst);
    *PLACED.lock().unwrap() = None;
    if let Some(o) = overlay.take() {
        drop(o.webview);
        drop(o.window);
    }
}

fn open_overlay(
    target: &EventLoopWindowTarget<UserEvent>,
    parent: &gtk::ApplicationWindow,
    over: &capture::Client,
    dist: &Dist,
    origins: &Rc<Origins>,
    url: &str,
    proxy: &EventLoopProxy<UserEvent>,
) -> Result<Overlay, String> {
    // A window with a parent floats in Hyprland instead of being tiled next to the others.
    let window = WindowBuilder::new()
        .with_title(capture::OVERLAY_TITLE)
        .with_decorations(false)
        .with_transparent(true)
        .with_always_on_top(true)
        .with_inner_size(LogicalSize::new(over.size[0] as f64, over.size[1] as f64))
        .with_transient_for(parent)
        .with_skip_taskbar(true)
        .with_rgba_visual(true)
        .with_app_paintable(true)
        .build(target)
        .map_err(|e| format!("could not open the overlay: {e}"))?;
    let dist = dist.clone();
    let nav = origins.clone();
    let ipc = origins.clone();
    let p = proxy.clone();
    let webview = WebViewBuilder::new()
        .with_transparent(true)
        .with_background_color((0, 0, 0, 0))
        .with_custom_protocol(ui::SCHEME.into(), move |_, req| serve(&dist, &req))
        .with_navigation_handler(move |u| nav.inside(&u))
        .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
        .with_ipc_handler(move |req: Request<String>| {
            if !ipc.inside(&req.uri().to_string()) {
                return;
            }
            if let Ok(v) = serde_json::from_str::<Value>(req.body()) {
                let _ = p.send_event(UserEvent::Emit("capture", v));
            }
        })
        .with_url(url)
        .build_gtk(
            window
                .default_vbox()
                .ok_or_else(|| "the overlay has no GTK box for the webview".to_owned())?,
        )
        .map_err(|e| format!("could not open the overlay: {e}"))?;
    let _ = window.set_ignore_cursor_events(true);
    Ok(Overlay { webview, window })
}

/// Places the overlay over the window once Hyprland has mapped it, and keeps it there while the window moves. When
/// the window closes, so does the overlay.
fn keep_placed(under: capture::Client, id: u64, proxy: EventLoopProxy<UserEvent>) {
    let mine = GENERATION.load(Ordering::SeqCst);
    std::thread::spawn(move || {
        let Some(over) = capture::find_overlay(Duration::from_secs(3)) else {
            let _ = proxy.send_event(UserEvent::OverlayClose);
            let _ = proxy.send_event(UserEvent::Reply(
                id,
                Err("The overlay did not show up.".into()),
            ));
            return;
        };
        if let Err(e) = capture::place(&over, &under) {
            let _ = proxy.send_event(UserEvent::OverlayClose);
            let _ = proxy.send_event(UserEvent::Reply(id, Err(e)));
            return;
        }
        capture::focus(&under.address);
        *PLACED.lock().unwrap() = Some((over.clone(), under.address.clone()));
        let _ = proxy.send_event(UserEvent::Reply(id, Ok(Value::Null)));
        let mut last = (under.at, under.size, under.workspace.clone());
        while GENERATION.load(Ordering::SeqCst) == mine {
            std::thread::sleep(Duration::from_millis(400));
            match capture::client(&under.address) {
                Ok(c) => {
                    let now = (c.at, c.size, c.workspace.clone());
                    if now != last && GENERATION.load(Ordering::SeqCst) == mine {
                        // wf-recorder crops a fixed rectangle. Avoid sending another window after a move.
                        if capture::recording() {
                            let _ = proxy.send_event(UserEvent::Emit(
                                "capture",
                                serde_json::json!({"event":"moved"}),
                            ));
                        }
                        let _ = capture::place(&over, &c);
                        last = now;
                    }
                }
                Err(_) => {
                    if GENERATION.load(Ordering::SeqCst) == mine {
                        let _ = proxy.send_event(UserEvent::OverlayClose);
                        let _ = proxy.send_event(UserEvent::Emit(
                            "capture",
                            serde_json::json!({ "event": "gone" }),
                        ));
                    }
                    return;
                }
            }
        }
    });
}
