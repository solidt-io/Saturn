#[cfg(not(target_os = "linux"))]
compile_error!("saturn-desktop is built on WebKitGTK and runs on Linux only");

mod conn;
mod env;
mod native;
mod ui;

use std::rc::Rc;

use serde::Deserialize;
use serde_json::Value;
use tao::dpi::{LogicalPosition, LogicalSize};
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::platform::unix::WindowExtUnix;
use tao::window::WindowBuilder;
use wry::http::{Request, Response, header::CONTENT_TYPE};
use wry::{NewWindowResponse, WebViewBuilder, WebViewBuilderExtUnix};

enum UserEvent {
    Reply(u64, Result<Value, String>),
    Devtools,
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

    let dist = ui::dist_dir();
    if let Err(tried) = &dist {
        eprintln!("saturn-desktop: no built UI in {tried:?}");
    }
    let url = match &origins.dev {
        Some(dev) => format!("{dev}/"),
        None => format!("{}/index.html", ui::ORIGIN),
    };

    let nav = origins.clone();
    let ipc = origins.clone();
    let parent = window.gtk_window().clone();
    let webview = WebViewBuilder::new()
        .with_background_color((15, 17, 21, 255))
        .with_devtools(true)
        .with_custom_protocol(ui::SCHEME.into(), move |_, req| match &dist {
            Ok(root) => ui::serve(root, &req),
            Err(tried) => Response::builder()
                .header(CONTENT_TYPE, "text/html; charset=utf-8")
                .body(ui::missing_page(tried).into_bytes().into())
                .unwrap_or_else(|_| Response::new(Vec::new().into())),
        })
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
                Ok(call) => dispatch(call, &proxy, &parent),
                Err(e) => eprintln!("saturn-desktop: bad host request: {e}"),
            }
        })
        .with_url(url)
        .build_gtk(
            window
                .default_vbox()
                .ok_or_else(|| anyhow::anyhow!("the window has no GTK box for the webview"))?,
        )?;

    event_loop.run(move |event, _, flow| {
        *flow = ControlFlow::Wait;
        match event {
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
            std::thread::spawn(move || {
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
        "devtools" => {
            let _ = proxy.send_event(UserEvent::Devtools);
            reply(Ok(Value::Null));
        }
        other => reply(Err(format!("unknown host request: {other}"))),
    }
}
