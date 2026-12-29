//! The DevTools transport is an inherited, NUL-framed pipe. It never binds a
//! TCP socket and the web process has no access to the Saturn frontend bridge.
use super::profile::Profile;
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
use std::time::{Duration, Instant};

const MAX_PACKET: usize = 32 * 1024 * 1024;
const WAIT: Duration = Duration::from_secs(8);

fn read_packets(stdout: ChildStdout, send: SyncSender<Result<Vec<u8>>>) -> Result<()> {
    let mut pipe = BufReader::new(stdout);
    loop {
        let mut bytes = Vec::new();
        let size = (&mut pipe)
            .take((MAX_PACKET + 1) as u64)
            .read_until(0, &mut bytes)?;
        ensure!(
            size > 0,
            "Chromium disconnected. Check the browser executable and its sandbox."
        );
        ensure!(
            size <= MAX_PACKET && bytes.pop() == Some(0),
            "Invalid or oversized browser response"
        );
        if send.send(Ok(bytes)).is_err() {
            return Ok(());
        }
    }
}

fn executable() -> Result<OsString> {
    if let Some(bin) = std::env::var_os("SATURN_BROWSER_BIN").filter(|x| !x.is_empty()) {
        ensure!(
            std::path::Path::new(&bin).is_absolute(),
            "SATURN_BROWSER_BIN must be an absolute path"
        );
        return Ok(bin);
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    for bin in [
        "chromium",
        "chromium-browser",
        "google-chrome-stable",
        "google-chrome",
    ] {
        if let Some(bin) = std::env::split_paths(&path)
            .filter(|p| p.is_absolute())
            .map(|p| p.join(bin))
            .find(|x| x.is_file())
        {
            return Ok(bin.into_os_string());
        }
    }
    bail!("Install Chromium or set SATURN_BROWSER_BIN to a Chromium-compatible executable.")
}

pub struct Wire {
    child: Child,
    write: ChildStdin,
    read: Receiver<Result<Vec<u8>>>,
    events: VecDeque<Value>,
    next: u64,
    pub target: String,
    session: String,
}

impl Wire {
    pub fn spawn(profile: &Profile) -> Result<Self> {
        let mut cmd = Command::new("/bin/sh");
        cmd.env_clear()
            .env("HOME", &profile.home)
            .env("XDG_RUNTIME_DIR", &profile.home)
            .current_dir(&profile.home);
        for var in [
            "PATH",
            "LANG",
            "LC_ALL",
            "LC_CTYPE",
            "TZ",
            "FONTCONFIG_FILE",
            "FONTCONFIG_PATH",
            "SSL_CERT_FILE",
            "NIX_SSL_CERT_FILE",
        ] {
            if let Some(value) = std::env::var_os(var) {
                cmd.env(var, value);
            }
        }
        let mut child = cmd
            // A constant shell shim only renumbers the two inherited pipes.
            // Neither the executable path nor any page text is shell code.
            .args([
                "-c",
                r#"exec 3<&0 4>&1 </dev/null >/dev/null; exec "$@""#,
                "saturn-browser",
            ])
            .arg(executable()?)
            .args([
                "--headless=new",
                "--remote-debugging-pipe",
                "--no-startup-window",
                "--no-default-browser-check",
                "--no-first-run",
                "--disable-extensions",
                "--disable-default-apps",
                "--disable-background-networking",
                "--disable-component-update",
                "--disable-sync",
                "--disable-breakpad",
            ])
            .arg(format!(
                "--user-data-dir={}",
                profile.home.join("chromium").display()
            ))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("Start Chromium")?;
        let write = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();
        let (send, read) = mpsc::sync_channel(4);
        let mut wire = Self {
            child,
            write,
            read,
            events: VecDeque::new(),
            next: 0,
            target: String::new(),
            session: String::new(),
        };
        std::thread::Builder::new()
            .name("browser-pipe".into())
            .spawn(move || {
                if let Err(e) = read_packets(stdout, send.clone()) {
                    let _ = send.send(Err(e));
                }
            })?;
        let target = wire.call("Target.createTarget", json!({"url":"about:blank"}))?;
        wire.target = target["targetId"]
            .as_str()
            .context("Missing browser target")?
            .into();
        let attached = wire.call(
            "Target.attachToTarget",
            json!({"targetId":wire.target,"flatten":true}),
        )?;
        wire.session = attached["sessionId"]
            .as_str()
            .context("Missing browser session")?
            .into();
        Ok(wire)
    }

    pub fn send(&mut self, method: &str, params: Value) -> Result<u64> {
        self.next += 1;
        let mut request = json!({"id":self.next,"method":method,"params":params});
        if !method.starts_with("Browser.") && !method.starts_with("Target.") {
            request["sessionId"] = json!(self.session);
        }
        let mut data = serde_json::to_vec(&request)?;
        data.push(0);
        self.write.write_all(&data)?;
        Ok(self.next)
    }

    fn read(&mut self, timeout: Duration) -> Result<Option<Value>> {
        let bytes = match self.read.recv_timeout(timeout) {
            Err(RecvTimeoutError::Timeout) => return Ok(None),
            Err(RecvTimeoutError::Disconnected) => bail!("Browser closed the connection"),
            Ok(packet) => packet?,
        };
        let mut value: Value = serde_json::from_slice(&bytes)?;
        // Untrusted sites must never stall navigation with JS modal dialogs.
        if value["method"] == "Page.javascriptDialogOpening" {
            self.send("Page.handleJavaScriptDialog", json!({"accept":false}))?;
        }
        // Never buffer network headers, request bodies, remote object handles
        // or entire console traces while waiting for a synchronous response.
        super::logs::compact(&mut value);
        Ok(Some(value))
    }

    pub fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        let id = self.send(method, params)?;
        let deadline = Instant::now() + WAIT;
        loop {
            let time = deadline.saturating_duration_since(Instant::now());
            ensure!(!time.is_zero(), "Browser did not respond to {method}");
            let Some(mut value) = self.read(time)? else {
                bail!("Browser did not respond to {method}")
            };
            if value["id"] == id {
                if let Some(message) = value["error"]["message"].as_str() {
                    bail!("{method} failed. {message}")
                }
                return Ok(value["result"].take());
            }
            if value["method"].is_string() {
                ensure!(self.events.len() < 1024, "Too many browser events");
                self.events.push_back(value);
            }
        }
    }

    pub fn moved(&self) -> bool {
        self.events.iter().any(|e| {
            matches!(
                e["method"].as_str(),
                Some(
                    "Page.frameStartedLoading"
                        | "Page.frameNavigated"
                        | "Page.navigatedWithinDocument"
                )
            )
        })
    }
    pub fn event(&mut self, timeout: Duration) -> Result<Option<Value>> {
        if let Some(value) = self.events.pop_front() {
            return Ok(Some(value));
        }
        self.read(timeout)
    }
}

impl Drop for Wire {
    fn drop(&mut self) {
        let _ = self.send("Browser.close", json!({}));
        let until = Instant::now() + Duration::from_millis(950);
        while self.child.try_wait().ok() == Some(None) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(16));
        }
        if self.child.try_wait().ok() == Some(None) {
            let _ = self.child.kill();
        }
        let _ = self.child.wait();
    }
}
