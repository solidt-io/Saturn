//! Snapshots on Hyprland: hyprctl finds windows and places the drawing overlay, grim takes a screenshot of a window's
//! area and wf-recorder records it. Files wait in a folder of this process until the UI has sent them to the session.

use std::io::{BufRead, BufReader, Read};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const OVERLAY_TITLE: &str = "Saturn overlay";

#[derive(Deserialize, Clone, Debug)]
pub struct Client {
    pub address: String,
    pub at: [i32; 2],
    pub size: [i32; 2],
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub class: String,
    #[serde(default)]
    pub pid: i64,
    #[serde(default = "yes")]
    pub mapped: bool,
    #[serde(default)]
    pub hidden: bool,
    pub workspace: Workspace,
    #[serde(default)]
    pub monitor: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Monitor {
    id: i64,
    name: String,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    scale: f64,
    transform: i32,
    active_workspace: Workspace,
    special_workspace: Option<Workspace>,
}

impl Monitor {
    fn screen(self) -> Option<Client> {
        if self.width <= 0 || self.height <= 0 || self.scale <= 0.0 || !self.scale.is_finite() {
            return None;
        }
        let mut size = [self.width, self.height].map(|v| (v as f64 / self.scale).round() as i32);
        if self.transform % 2 != 0 {
            size.swap(0, 1);
        }
        Some(Client {
            address: format!("screen:{}", self.name),
            at: [self.x, self.y],
            size,
            title: format!("Entire screen · {}", self.name),
            class: "Display".into(),
            pid: 0,
            mapped: true,
            hidden: false,
            workspace: self.active_workspace,
            monitor: self.id,
        })
    }
}

fn monitors() -> Result<Vec<Monitor>, String> {
    let out = run(Command::new("hyprctl").args(["monitors", "-j"]))?;
    serde_json::from_str(&out)
        .map_err(|e| format!("hyprctl monitors gave something unexpected: {e}"))
}

fn yes() -> bool {
    true
}

#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct Workspace {
    pub id: i64,
    #[serde(default)]
    pub name: String,
}

impl Client {
    pub fn geometry(&self) -> String {
        format!(
            "{},{} {}x{}",
            self.at[0], self.at[1], self.size[0], self.size[1]
        )
    }
    fn ours(&self) -> bool {
        self.pid == std::process::id() as i64
    }
    pub fn is_overlay(&self) -> bool {
        self.ours() && self.title == OVERLAY_TITLE
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Win {
    id: String,
    title: String,
    app: String,
    workspace: String,
    width: i32,
    height: i32,
    saturn: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Captured {
    file: String,
    size: u64,
    kind: &'static str,
}

fn on_path(bin: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(bin).is_file()))
}

fn hyprland() -> bool {
    std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some_and(|v| !v.is_empty())
        && on_path("hyprctl")
}

/// What Snapshots can do on this desktop, and what is missing for the rest.
pub fn check() -> Value {
    let (h, g, r) = (hyprland(), on_path("grim"), on_path("wf-recorder"));
    let missing: Vec<&str> = [(!h, "Hyprland"), (!g, "grim"), (!r, "wf-recorder")]
        .into_iter()
        .filter_map(|(m, n)| m.then_some(n))
        .collect();
    json!({ "region": h && g && on_path("slurp"), "screenshot": h && g, "record": h && r, "missing": missing })
}

fn need(ok: bool, what: &str) -> Result<(), String> {
    if ok {
        Ok(())
    } else {
        Err(format!(
            "Snapshots need {what}. They work on Hyprland, with grim for screenshots and wf-recorder for recordings."
        ))
    }
}

fn run(cmd: &mut Command) -> Result<String, String> {
    let name = cmd.get_program().to_string_lossy().into_owned();
    let out = cmd
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("could not run {name}: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(if out.stderr.is_empty() {
            &out.stdout
        } else {
            &out.stderr
        });
        let err = err.trim();
        return Err(format!("{name} failed: {err}"));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

pub fn clients() -> Result<Vec<Client>, String> {
    need(hyprland(), "Hyprland")?;
    let out = run(Command::new("hyprctl").args(["clients", "-j"]))?;
    serde_json::from_str(&out)
        .map_err(|e| format!("hyprctl clients gave something unexpected: {e}"))
}

pub fn client(address: &str) -> Result<Client, String> {
    if address.starts_with("screen:") {
        return monitors()?
            .into_iter()
            .filter_map(Monitor::screen)
            .find(|c| c.address == address)
            .ok_or_else(|| "That display is disconnected. Pick another one.".into());
    }
    clients()?
        .into_iter()
        .find(|c| c.address == address)
        .ok_or_else(|| "That window is gone. Pick another one.".to_owned())
}

/// grim and wf-recorder take what is on screen in the window's place, so the window has to be on a workspace that
/// shows, or the picture would be of whatever is there instead.
fn showing(c: &Client) -> Result<(), String> {
    let mons = monitors()?;
    let shown = mons.iter().any(|m| {
        m.id == c.monitor
            && (m.active_workspace.id == c.workspace.id
                || m.special_workspace
                    .as_ref()
                    .is_some_and(|w| w.id == c.workspace.id))
    });
    if shown {
        Ok(())
    } else {
        Err(format!(
            "{} is on workspace {}, which isn't showing. Go to it first.",
            c.title, c.workspace.name
        ))
    }
}

pub fn windows() -> Result<Vec<Win>, String> {
    Ok(clients()?
        .into_iter()
        .chain(
            monitors()
                .unwrap_or_default()
                .into_iter()
                .filter_map(Monitor::screen),
        )
        .filter(|c| c.mapped && !c.hidden && !c.is_overlay() && c.size[0] > 0)
        .map(|c| Win {
            saturn: c.ours(),
            id: c.address,
            title: c.title,
            app: c.class,
            workspace: c.workspace.name,
            width: c.size[0],
            height: c.size[1],
        })
        .collect())
}

/// Runs hyprctl dispatchers in one go; Hyprland applies them in order.
pub fn dispatch(cmds: &[String]) -> Result<(), String> {
    let batch = cmds
        .iter()
        .map(|c| format!("dispatch {c}"))
        .collect::<Vec<_>>()
        .join(" ; ");
    run(Command::new("hyprctl").args(["--batch", &batch])).map(|_| ())
}

// Hyprland with Lua configuration accepts dispatcher expressions instead of legacy names.
fn lua_dispatchers() -> bool {
    static LUA: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *LUA.get_or_init(|| {
        run(Command::new("hyprctl").args(["eval", "assert(hl.dsp.window)"])).is_ok()
    })
}

fn lua_window(address: &str) -> Result<String, String> {
    let digits = address.strip_prefix("0x").unwrap_or("");
    if digits.is_empty() || !digits.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err("Invalid Hyprland window address".into());
    }
    Ok(format!("window=\"address:{address}\""))
}

fn lua_dispatch(expression: &str) -> Result<(), String> {
    run(Command::new("hyprctl").args(["dispatch", expression])).map(|_| ())
}

/// Lays the overlay exactly over the window and keeps it out of the way: floating, on the window's workspace, with
/// no border, shadow or rounding. Props an older Hyprland doesn't know are ignored.
pub fn place(overlay: &str, target: &Client) -> Result<(), String> {
    if lua_dispatchers() {
        let w = lua_window(overlay)?;
        let command = |action: &str, options: &str| {
            lua_dispatch(&format!("hl.dsp.window.{action}({{{w},{options}}})"))
        };
        command("float", "action=\"set\"")?;
        for (key, value) in [
            ("no_anim", 1),
            ("no_blur", 1),
            ("border_size", 0),
            ("no_shadow", 1),
            ("rounding", 0),
            ("opaque", 0),
        ] {
            let _ = command("set_prop", &format!("prop=\"{key}\",value=\"{value}\""));
        }
        command(
            "move",
            &format!("workspace={},follow=false", target.workspace.id),
        )?;
        command(
            "resize",
            &format!("x={},y={},relative=false", target.size[0], target.size[1]),
        )?;
        return command(
            "move",
            &format!("x={},y={},relative=false", target.at[0], target.at[1]),
        );
    }
    let a = format!("address:{overlay}");
    let mut cmds = vec![
        format!("setfloating {a}"),
        format!("movetoworkspacesilent {},{a}", target.workspace.id),
        format!(
            "resizewindowpixel exact {} {},{a}",
            target.size[0], target.size[1]
        ),
        format!(
            "movewindowpixel exact {} {},{a}",
            target.at[0], target.at[1]
        ),
    ];
    dispatch(&cmds)?;
    cmds.clear();
    // Newer Hyprland spells these with underscores; whichever names the running version does not know are refused.
    for (k, v) in [
        ("border_size", "0"),
        ("no_shadow", "1"),
        ("rounding", "0"),
        ("no_blur", "1"),
        ("no_anim", "1"),
        ("opaque", "0"),
        ("bordersize", "0"),
        ("noshadow", "1"),
        ("noblur", "1"),
        ("noanim", "1"),
    ] {
        cmds.push(format!("setprop {a} {k} {v}"));
    }
    let _ = dispatch(&cmds);
    Ok(())
}

pub fn focus(address: &str) {
    // A monitor has no window address. Give keyboard control back to Saturn.
    if address.starts_with("screen:") {
        if let Some(app) = clients()
            .unwrap_or_default()
            .into_iter()
            .find(|c| c.ours() && !c.is_overlay() && c.mapped && !c.hidden)
        {
            focus(&app.address);
        }
        return;
    }
    if lua_dispatchers() {
        if let Ok(w) = lua_window(address) {
            let _ = lua_dispatch(&format!("hl.dsp.focus({{{w}}})"));
        }
    } else {
        let _ = dispatch(&[format!("focuswindow address:{address}")]);
    }
}

/// The overlay's Hyprland address, once the compositor has mapped it.
pub fn find_overlay(wait: Duration) -> Option<String> {
    let end = Instant::now() + wait;
    while Instant::now() < end {
        if let Some(c) = clients().ok()?.into_iter().find(Client::is_overlay) {
            return Some(c.address);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    None
}

static CAPTURES: Mutex<Option<tempfile::TempDir>> = Mutex::new(None);

pub fn dir() -> Result<PathBuf, String> {
    use std::os::unix::fs::PermissionsExt;
    let mut slot = CAPTURES.lock().unwrap();
    if let Some(dir) = slot.as_ref() {
        return Ok(dir.path().to_owned());
    }
    let dir = tempfile::Builder::new()
        .prefix("saturn-capture-")
        .permissions(std::fs::Permissions::from_mode(0o700))
        .tempdir()
        .map_err(|e| format!("Cannot create private capture directory: {e}"))?;
    let path = dir.path().to_owned();
    *slot = Some(dir);
    Ok(path)
}

pub fn stamp() -> String {
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    format!("{ms}")
}

pub fn captured(path: &std::path::Path, kind: &'static str) -> Result<Captured, String> {
    let size = std::fs::metadata(path)
        .map_err(|e| format!("the capture is missing: {e}"))?
        .len();
    Ok(Captured {
        file: path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
        size,
        kind,
    })
}

pub fn shoot(address: &str) -> Result<Captured, String> {
    need(on_path("grim"), "grim")?;
    let geometry = if address == "region" {
        run(&mut Command::new("slurp"))?.trim().to_owned()
    } else {
        let target = client(address)?;
        showing(&target)?;
        target.geometry()
    };
    let path = dir()?.join(format!("shot-{}.png", stamp()));
    run(Command::new("grim")
        .args(["-t", "png", "-g", &geometry])
        .arg(&path))?;
    captured(&path, "image")
}

struct Recording {
    child: Child,
    path: PathBuf,
}

static REC: Mutex<Option<Recording>> = Mutex::new(None);

/// Set when libx264 prints its summary, which it does once the recording's file is complete.
static FINISHED: AtomicBool = AtomicBool::new(false);

pub fn record(target: &Client, fps: u32, microphone: bool) -> Result<(), String> {
    need(on_path("wf-recorder"), "wf-recorder")?;
    let mut rec = REC.lock().unwrap();
    if rec.is_some() {
        return Err("A recording is already running.".into());
    }
    showing(target)?;
    let path = dir()?.join(format!("rec-{}.mp4", stamp()));
    let output = monitors()?
        .into_iter()
        .find(|m| m.id == target.monitor)
        .ok_or("The display is disconnected")?;
    let mut recorder = Command::new("wf-recorder");
    recorder.args(["-o", &output.name, "-c", "libx264", "-p", "crf=16"]);
    if microphone {
        recorder.args(["--audio-backend=pulse", "--audio=@DEFAULT_SOURCE@"]);
    }
    let mut child = recorder
        .args([
            "-y",
            "--no-damage",
            "-g",
            &target.geometry(),
            "-r",
            &fps.clamp(5, 60).to_string(),
            "-f",
        ])
        .arg(&path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("could not run wf-recorder: {e}"))?;
    std::thread::sleep(Duration::from_millis(400));
    if let Ok(Some(_)) = child.try_wait() {
        let mut err = String::new();
        if let Some(mut e) = child.stderr.take() {
            let _ = e.read_to_string(&mut err);
        }
        let last = err
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("it stopped at once");
        return Err(format!("wf-recorder failed: {last}"));
    }
    // Read all of it, or the pipe fills and stalls wf-recorder.
    FINISHED.store(false, Ordering::SeqCst);
    if let Some(e) = child.stderr.take() {
        std::thread::spawn(move || {
            for line in BufReader::new(e).split(b'\n').map_while(Result::ok) {
                if String::from_utf8_lossy(&line).contains("kb/s:") {
                    FINISHED.store(true, Ordering::SeqCst);
                }
            }
        });
    }
    *rec = Some(Recording { child, path });
    Ok(())
}

/// Stops wf-recorder the way Ctrl+C does, so it finishes the file. It can hang after the file is written while it
/// waits for one more frame, so it is killed once libx264 has printed its last summary.
pub fn recording() -> bool {
    REC.lock().unwrap().is_some()
}

pub fn stop() -> Result<Captured, String> {
    let Some(mut r) = REC.lock().unwrap().take() else {
        return Err("No recording is running.".into());
    };
    unsafe {
        libc::kill(r.child.id() as libc::pid_t, libc::SIGINT);
    }
    let end = Instant::now() + Duration::from_secs(6);
    let mut finished: Option<Instant> = None;
    loop {
        if let Ok(Some(_)) = r.child.try_wait() {
            break;
        }
        if finished.is_none() && FINISHED.load(Ordering::SeqCst) {
            finished = Some(Instant::now());
        }
        if Instant::now() > end
            || finished.is_some_and(|t| t.elapsed() > Duration::from_millis(300))
        {
            let _ = r.child.kill();
            let _ = r.child.wait();
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    // The summary can still be on its way through the pipe when wf-recorder exits by itself.
    let late = Instant::now() + Duration::from_millis(300);
    while !FINISHED.load(Ordering::SeqCst) && Instant::now() < late {
        std::thread::sleep(Duration::from_millis(20));
    }
    if !FINISHED.load(Ordering::SeqCst) {
        let _ = std::fs::remove_file(&r.path);
        return Err(
            "The recording is empty. Check that the selected target is visible and try again."
                .into(),
        );
    }
    captured(&r.path, "video")
}

fn local(file: &str) -> Result<PathBuf, String> {
    let ok = !file.is_empty()
        && !file.starts_with('.')
        && file
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if !ok {
        return Err(format!("not a capture: {file:?}"));
    }
    Ok(dir()?.join(file))
}

/// A piece of a capture as base64, so a recording can go to the daemon in parts.
pub fn read(file: &str, offset: u64, len: u64) -> Result<Value, String> {
    use base64::Engine;
    use std::io::{Seek, SeekFrom};
    let path = local(file)?;
    let mut f = std::fs::File::open(&path).map_err(|e| format!("the capture is gone: {e}"))?;
    let size = f.metadata().map_err(|e| e.to_string())?.len();
    f.seek(SeekFrom::Start(offset)).map_err(|e| e.to_string())?;
    let mut buf = Vec::new();
    f.take(len.min(8 << 20))
        .read_to_end(&mut buf)
        .map_err(|e| e.to_string())?;
    let eof = offset + buf.len() as u64 >= size;
    Ok(json!({ "data": base64::engine::general_purpose::STANDARD.encode(&buf), "eof": eof }))
}

pub fn discard(file: &str) -> Result<(), String> {
    match std::fs::remove_file(local(file)?) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("Could not delete the local capture: {e}")),
    }
}

/// Stops a recording that is still running and deletes what was never sent.
pub fn shutdown() {
    if REC.lock().unwrap().is_some() {
        let _ = stop();
    }
    drop(CAPTURES.lock().unwrap().take());
}

#[cfg(test)]
mod screen_tests {
    use super::*;

    #[test]
    fn private_capture_files_are_removed_on_shutdown() {
        use std::os::unix::fs::PermissionsExt;
        let root = dir().unwrap();
        assert_eq!(root.metadata().unwrap().permissions().mode() & 0o777, 0o700);
        let path = local("shot-1.png").unwrap();
        std::fs::write(&path, "pixels").unwrap();
        assert!(local("../other").is_err());
        shutdown();
        assert!(!root.exists());
    }

    #[test]
    fn screen_target_uses_logical_coordinates_and_rotation() {
        let monitor: Monitor = serde_json::from_value(json!({
            "id": 2, "name": "DP-2", "width": 3840, "height": 2160,
            "scale": 1.5, "transform": 1, "x": -1440, "y": -100,
            "activeWorkspace": {"id": 5, "name": "5"}
        }))
        .unwrap();
        let screen = monitor.screen().unwrap();
        assert_eq!(screen.geometry(), "-1440,-100 1440x2560");
        assert_eq!(screen.address, "screen:DP-2");
        assert_eq!(screen.workspace.id, 5);
    }
}
