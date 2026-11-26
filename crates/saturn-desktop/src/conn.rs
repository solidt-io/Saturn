use std::fs::OpenOptions;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use saturn_base::config::{RemoteMachine, load_config};
use saturn_base::{paths, token::read_token};
use serde::Serialize;

#[derive(Serialize)]
pub struct Connection {
    pub url: String,
    pub token: Option<String>,
    pub local: bool,
    pub error: Option<String>,
    pub machines: Vec<Machine>,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Machine {
    pub name: String,
    pub url: String,
    pub token: Option<String>,
    pub icon: Option<String>,
    pub error: Option<String>,
}

fn machines(list: &[RemoteMachine]) -> Vec<Machine> {
    list.iter()
        .map(|m| {
            let file = m.token_file.as_ref().map(|f| {
                std::fs::read_to_string(f)
                    .map(|t| t.trim().to_string())
                    .map_err(|e| format!("could not read {f}: {e}"))
            });
            let (token, error) = match (&m.token, file) {
                (Some(t), _) => (Some(t.clone()), None),
                (None, Some(Ok(t))) => (Some(t), None),
                (None, Some(Err(e))) => (None, Some(e)),
                (None, None) => (None, None),
            };
            Machine {
                name: m.name.clone(),
                url: m.url.clone(),
                token,
                icon: m.icon.clone(),
                error,
            }
        })
        .collect()
}

/// `SATURN_URL` points at a remote saturnd; otherwise the local one, started first if it isn't answering.
/// Either way the other machines come from `[machines]` in the local config.
pub fn connection() -> anyhow::Result<Connection> {
    let p = paths::paths();
    let cfg = load_config(&p.config)?;
    if let Ok(url) = std::env::var("SATURN_URL") {
        return Ok(Connection {
            url,
            token: std::env::var("SATURN_TOKEN").ok(),
            local: false,
            error: None,
            machines: machines(&cfg.machines),
        });
    }
    let error = if healthy(cfg.port) {
        None
    } else {
        start_local_daemon(&p, cfg.port)
    };
    Ok(Connection {
        url: format!("ws://127.0.0.1:{}", cfg.port),
        token: read_token(&p),
        local: true,
        error,
        machines: machines(&cfg.machines),
    })
}

fn healthy(port: u16) -> bool {
    let deadline = Instant::now() + Duration::from_millis(800);
    let probe = || -> std::io::Result<bool> {
        let mut s = TcpStream::connect_timeout(
            &SocketAddr::from(([127, 0, 0, 1], port)),
            Duration::from_millis(800),
        )?;
        let left = deadline
            .saturating_duration_since(Instant::now())
            .max(Duration::from_millis(1));
        s.set_read_timeout(Some(left))?;
        s.set_write_timeout(Some(left))?;
        s.write_all(b"GET /health HTTP/1.0\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")?;
        let mut head = [0u8; 16];
        let mut n = 0;
        while n < head.len() {
            match s.read(&mut head[n..])? {
                0 => break,
                k => n += k,
            }
        }
        let line = String::from_utf8_lossy(&head[..n]);
        Ok(line.starts_with("HTTP/1.") && line.as_bytes().get(9) == Some(&b'2'))
    };
    probe().unwrap_or(false)
}

/// What starts saturnd: `SATURN_DAEMON` (a saturnd binary, or a .ts/.js entry run with `SATURN_BUN` or `bun`),
/// by default the saturnd installed next to this binary, so a package or `cargo build` keeps the two in step.
fn daemon_command() -> (PathBuf, Option<String>) {
    let sibling = || {
        std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(|d| d.join("saturnd")))
    };
    let entry = std::env::var_os("SATURN_DAEMON")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(sibling)
        .unwrap_or_else(|| PathBuf::from("saturnd"));
    let script = matches!(
        entry.extension().and_then(|e| e.to_str()),
        Some("ts" | "js" | "mjs")
    );
    let bun = script.then(|| {
        std::env::var("SATURN_BUN")
            .ok()
            .filter(|b| !b.is_empty())
            .unwrap_or_else(|| "bun".into())
    });
    (entry, bun)
}

fn start_local_daemon(p: &paths::Paths, port: u16) -> Option<String> {
    if let Err(e) = paths::ensure_dirs(p) {
        return Some(format!("could not create {}: {e}", p.state.display()));
    }
    let (entry, bun) = daemon_command();
    if !entry.exists() {
        return Some(format!("saturnd not found at {}", entry.display()));
    }
    let log_path = p.state.join("saturnd.log");
    let log = match OpenOptions::new().create(true).append(true).open(&log_path) {
        Ok(f) => f,
        Err(e) => return Some(format!("could not open {}: {e}", log_path.display())),
    };
    let (program, args): (&Path, Vec<&Path>) = match &bun {
        Some(b) => (Path::new(b), vec![entry.as_path()]),
        None => (entry.as_path(), vec![]),
    };
    let out = match log.try_clone() {
        Ok(f) => f,
        Err(e) => return Some(format!("could not open {}: {e}", log_path.display())),
    };
    let mut cmd = Command::new(program);
    cmd.args(args).stdin(Stdio::null()).stdout(out).stderr(log);
    // SAFETY: setsid is async-signal-safe; it detaches saturnd from our session so it outlives the window.
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            return Some(format!(
                "could not start saturnd with {}: {e}",
                program.display()
            ));
        }
    };
    let mut up = false;
    for _ in 0..50 {
        if healthy(port) {
            up = true;
            break;
        }
        if matches!(child.try_wait(), Ok(Some(_))) {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    std::thread::spawn(move || child.wait());
    (!up).then(|| format!("saturnd did not start; see {}", log_path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn machine_tokens_come_from_the_config_or_a_file() {
        let dir = std::env::temp_dir().join(format!("saturn-conn-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("odin.token");
        std::fs::write(&file, "secret\n").unwrap();
        let m = |token: Option<&str>, token_file: Option<String>| RemoteMachine {
            name: "odin".into(),
            url: "ws://odin:7318".into(),
            token: token.map(Into::into),
            token_file,
            icon: None,
        };
        let got = machines(&[
            m(Some("inline"), None),
            m(None, Some(file.display().to_string())),
            m(None, Some(dir.join("missing").display().to_string())),
        ]);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(got[0].token.as_deref(), Some("inline"));
        assert_eq!(got[1].token.as_deref(), Some("secret"));
        assert_eq!(got[2].token, None);
        assert!(
            got[2]
                .error
                .as_deref()
                .unwrap()
                .starts_with("could not read")
        );
    }

    #[test]
    fn health_probe_reads_the_status_line() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let t = std::thread::spawn(move || {
            for reply in [
                "HTTP/1.1 200 OK\r\n\r\nok",
                "HTTP/1.1 503 Service Unavailable\r\n\r\n",
            ] {
                let (mut s, _) = l.accept().unwrap();
                let mut buf = [0u8; 256];
                let _ = s.read(&mut buf).unwrap();
                s.write_all(reply.as_bytes()).unwrap();
            }
        });
        assert!(healthy(port));
        assert!(!healthy(port));
        t.join().unwrap();
    }
}
