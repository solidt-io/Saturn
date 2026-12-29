use saturn_base::config::{Config, load_config};
use saturn_base::paths::{Paths, ensure_dirs, paths};
use saturn_daemon::server::{BindOptions, bind_daemon};
use saturn_daemon::shell_env;

fn flag(name: &str) -> Option<String> {
    let args: Vec<String> = std::env::args().collect();
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1).cloned())
}

fn main() {
    if std::env::args().any(|a| a == shell_env::PRINT_FLAG) {
        shell_env::print_env();
        return;
    }
    shell_env::default_shell();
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
    shell_env::adopt(&cfg.shell);
    let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
    rt.block_on(run(p, cfg));
}

async fn run(p: Paths, cfg: Config) {
    let host = flag("--host").unwrap_or(cfg.host.clone());
    let port: u16 = match flag("--port").map(|s| s.parse()) {
        Some(Ok(n)) => n,
        Some(Err(_)) => {
            eprintln!("saturnd: --port takes a number");
            std::process::exit(1);
        }
        None => cfg.port,
    };
    let also_loopback = std::env::args_os().any(|a| a == "--also-loopback");
    let options = BindOptions {
        disable_rune: std::env::args_os().any(|a| a == "--no-rune"),
        also_loopback,
    };
    let d = match bind_daemon(p.clone(), &host, port, options).await {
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
    if also_loopback && !matches!(host.as_str(), "127.0.0.1" | "localhost") {
        println!("saturnd: also listening on 127.0.0.1:{}", d.port);
    }
    if !matches!(host.as_str(), "127.0.0.1" | "localhost" | "::1") {
        println!(
            "saturnd: listening beyond localhost. Keep it behind Tailscale or a firewall; the token is the only lock."
        );
    }
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .expect("signal handler");
    // Packaged desktop clients own their private daemon. Closing the pipe
    // also works when the launcher exits unexpectedly or runs through WSL.
    let (parent, closed) = tokio::sync::oneshot::channel::<()>();
    let attached = std::env::args().any(|arg| arg == "--desktop-child");
    if attached {
        std::thread::spawn(move || {
            let _ = std::io::copy(&mut std::io::stdin().lock(), &mut std::io::sink());
            let _ = parent.send(());
        });
    }
    tokio::select! {
        _ = closed, if attached => {}
        _ = tokio::signal::ctrl_c() => {}
        _ = term.recv() => {}
    }
    d.close().await;
    let _ = std::fs::remove_file(&pid_file);
    std::process::exit(0);
}
