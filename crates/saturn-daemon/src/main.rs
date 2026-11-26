use saturn_base::config::load_config;
use saturn_base::paths::{ensure_dirs, paths};
use saturn_daemon::server::start_daemon;

fn flag(name: &str) -> Option<String> {
    let args: Vec<String> = std::env::args().collect();
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1).cloned())
}

#[tokio::main]
async fn main() {
    let p = paths();
    if let Err(e) = ensure_dirs(&p) {
        eprintln!("saturnd: {e}");
        std::process::exit(1);
    }
    let cfg = match load_config(&p.config) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("saturnd: {e}");
            std::process::exit(1);
        }
    };
    let host = flag("--host").unwrap_or(cfg.host.clone());
    let port: u16 = match flag("--port").map(|s| s.parse()) {
        Some(Ok(n)) => n,
        Some(Err(_)) => {
            eprintln!("saturnd: --port takes a number");
            std::process::exit(1);
        }
        None => cfg.port,
    };
    let d = match start_daemon(p.clone(), &host, port).await {
        Ok(d) => d,
        Err(e) => {
            if e.downcast_ref::<std::io::Error>()
                .is_some_and(|io| io.kind() == std::io::ErrorKind::AddrInUse)
            {
                eprintln!("saturnd: {host}:{port} is in use. Is saturnd already running?");
            } else {
                eprintln!("saturnd: {e}");
            }
            std::process::exit(1);
        }
    };
    let pid_file = p.state.join("saturnd.pid");
    let _ = std::fs::write(&pid_file, std::process::id().to_string());
    println!("saturnd {} listening on {host}:{}", cfg.machine, d.port);
    if !matches!(host.as_str(), "127.0.0.1" | "localhost" | "::1") {
        println!(
            "saturnd: listening beyond localhost. Keep it behind Tailscale or a firewall; the token is the only lock."
        );
    }
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .expect("signal handler");
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = term.recv() => {}
    }
    d.close().await;
    let _ = std::fs::remove_file(&pid_file);
    std::process::exit(0);
}
