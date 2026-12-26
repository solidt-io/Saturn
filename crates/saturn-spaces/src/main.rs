use anyhow::{Result, bail, ensure};
use axum::{
    Router,
    extract::Request,
    http::header,
    middleware::{self, Next},
    response::Response,
    routing::get,
};
use saturn_hub::{api, issues::Hub};
use std::{
    net::SocketAddr,
    path::PathBuf,
    sync::{Arc, Mutex},
};

const WEB: &[(&str, &str, &[u8])] = include!(concat!(env!("OUT_DIR"), "/web.rs"));
const USAGE: &str = "saturn-spaces [--data DIR] init NAME | invite MEMBER | revoke MEMBER | members | serve [IP:PORT]";

async fn headers(req: Request, next: Next) -> Response {
    let mut response = next.run(req).await;
    let h = response.headers_mut();
    h.insert(header::X_CONTENT_TYPE_OPTIONS, "nosniff".parse().unwrap());
    h.insert(header::X_FRAME_OPTIONS, "DENY".parse().unwrap());
    response
}

#[tokio::main]
async fn main() -> Result<()> {
    let mut args = std::env::args().skip(1).peekable();
    let dir = if args.peek().is_some_and(|s| s == "--data") {
        args.next();
        PathBuf::from(args.next().ok_or_else(|| anyhow::anyhow!(USAGE))?)
    } else {
        PathBuf::from("spaces-data")
    };
    let action = args.next().unwrap_or_default();
    let arg = args.next();
    ensure!(args.next().is_none(), USAGE);
    let path = dir.join("spaces.sqlite");
    if action == "init" {
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.recursive(true).create(&dir)?;
    } else if action.is_empty() || action == "--help" {
        println!("{USAGE}");
        return Ok(());
    } else {
        ensure!(path.is_file(), "Run init NAME first");
    }
    let hub = Hub::open(&path)?;
    match (action.as_str(), arg.as_deref()) {
        ("init", Some(name)) => {
            hub.configure(true, name)?;
        }
        ("invite", Some(name)) => println!("{}", hub.invite(name)?),
        ("revoke", Some(name)) => {
            hub.revoke(name)?;
        }
        ("members", None) => {
            for member in hub.settings()?.members {
                println!("{member}")
            }
        }
        ("serve", bind) => {
            ensure!(hub.settings()?.enabled, "Run init NAME first");
            let addr: SocketAddr = bind.unwrap_or("127.0.0.1:7490").parse()?;
            let listener = tokio::net::TcpListener::bind(addr).await?;
            let mut router = Router::new()
                .route("/health", get(|| async { "ok" }))
                .merge(api::router(Arc::new(Mutex::new(hub))));
            if WEB.is_empty() {
                eprintln!(
                    "API only. Set SATURN_SPACES_UI at build time to include the web client."
                );
            }
            for &(path, mime, bytes) in WEB {
                let route = get(move || async move { ([(header::CONTENT_TYPE, mime)], bytes) });
                if path == "/index.html" {
                    router = router.route("/", route.clone());
                }
                router = router.route(path, route);
            }
            eprintln!("Spaces listening at http://{}", listener.local_addr()?);
            axum::serve(listener, router.layer(middleware::from_fn(headers))).await?;
        }
        _ => bail!(USAGE),
    }
    Ok(())
}
