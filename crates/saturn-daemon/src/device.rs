//! Android emulators beside a session. saturnd starts and stops them, streams their screen to the UI and passes
//! touches and keys back over the emulator's gRPC endpoint. Emulators started elsewhere, by an agent or Android Studio,
//! show up too: each one advertises itself in a file under the runtime dir, with its ports and gRPC token.

use std::collections::HashMap;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, UNIX_EPOCH};

use anyhow::{Context, anyhow, bail};
use base64::Engine;
use prost::Message;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::watch;

use crate::core::{Core, R};

const SERVICE: &str = "android.emulation.control.EmulatorController";
/// A screen stream that streams frames nobody has asked for in this long stops.
const IDLE: Duration = Duration::from_secs(15);
/// How long a frame request waits for the screen to change before it answers with nothing.
const WAIT: Duration = Duration::from_secs(20);
const BOOT: Duration = Duration::from_secs(120);

mod pb {
    #[derive(Clone, PartialEq, prost::Message)]
    pub struct Empty {}

    #[derive(Clone, PartialEq, prost::Message)]
    pub struct Rotation {
        #[prost(int32, tag = "1")]
        pub rotation: i32,
    }

    #[derive(Clone, PartialEq, prost::Message)]
    pub struct ImageFormat {
        /// 0 PNG, 1 RGBA8888, 2 RGB888.
        #[prost(int32, tag = "1")]
        pub format: i32,
        #[prost(message, optional, tag = "2")]
        pub rotation: Option<Rotation>,
        #[prost(uint32, tag = "3")]
        pub width: u32,
        #[prost(uint32, tag = "4")]
        pub height: u32,
        #[prost(uint32, tag = "5")]
        pub display: u32,
    }

    #[derive(Clone, PartialEq, prost::Message)]
    pub struct Image {
        #[prost(message, optional, tag = "1")]
        pub format: Option<ImageFormat>,
        #[prost(bytes = "vec", tag = "4")]
        pub image: Vec<u8>,
        #[prost(uint32, tag = "5")]
        pub seq: u32,
    }

    #[derive(Clone, PartialEq, prost::Message)]
    pub struct Touch {
        #[prost(int32, tag = "1")]
        pub x: i32,
        #[prost(int32, tag = "2")]
        pub y: i32,
        #[prost(int32, tag = "3")]
        pub identifier: i32,
        /// 0 lifts the finger.
        #[prost(int32, tag = "4")]
        pub pressure: i32,
        #[prost(int32, tag = "5")]
        pub touch_major: i32,
    }

    #[derive(Clone, PartialEq, prost::Message)]
    pub struct TouchEvent {
        #[prost(message, repeated, tag = "1")]
        pub touches: Vec<Touch>,
        #[prost(int32, tag = "2")]
        pub display: i32,
    }

    #[derive(Clone, PartialEq, prost::Message)]
    pub struct ClipData {
        #[prost(string, tag = "1")]
        pub text: String,
    }

    #[derive(Clone, PartialEq, prost::Message)]
    pub struct ParameterValue {
        #[prost(float, repeated, tag = "1")]
        pub data: Vec<f32>,
    }

    #[derive(Clone, PartialEq, prost::Message)]
    pub struct PhysicalModelValue {
        /// 1 is rotation, in degrees around x, y and z.
        #[prost(int32, tag = "1")]
        pub target: i32,
        #[prost(message, optional, tag = "3")]
        pub value: Option<ParameterValue>,
        /// 1 steps there at once instead of turning smoothly.
        #[prost(int32, tag = "4")]
        pub interpolation: i32,
    }

    #[derive(Clone, PartialEq, prost::Message)]
    pub struct Status {
        #[prost(string, tag = "1")]
        pub version: String,
        #[prost(uint64, tag = "2")]
        pub uptime: u64,
        #[prost(bool, tag = "3")]
        pub booted: bool,
    }
}

#[derive(Clone, Debug)]
struct Grpc {
    port: u16,
    token: Option<String>,
}

/// An AVD, the emulator definition Android Studio or avdmanager made.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Avd {
    pub name: String,
    pub title: String,
    /// The platform it runs, e.g. android-34.
    pub api: Option<String>,
    pub device: Option<String>,
    pub width: u32,
    pub height: u32,
    #[serde(skip)]
    sysdir: Option<String>,
    /// The SDK the emulator came from the last time this AVD ran.
    #[serde(skip)]
    last: Option<PathBuf>,
}

/// An emulator that is running, whoever started it.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Emu {
    pub serial: String,
    pub avd: String,
    pub title: String,
    /// Its screen size in its natural orientation.
    pub width: u32,
    pub height: u32,
    /// False when it was started without gRPC, so Saturn can't show its screen.
    pub viewable: bool,
    pub booted: bool,
    #[serde(skip)]
    pid: i32,
    #[serde(skip)]
    grpc: Option<Grpc>,
    #[serde(skip)]
    sdk: Option<PathBuf>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Apk {
    pub path: String,
    pub name: String,
    pub size: u64,
    pub at: i64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectApp {
    pub name: String,
    pub package: String,
    pub dir: String,
}

struct Raw {
    seq: u64,
    w: u32,
    h: u32,
    rotation: i32,
    rgb: Vec<u8>,
}

struct Stream {
    width: u32,
    rx: watch::Receiver<Option<Arc<Raw>>>,
    polled: Arc<Mutex<Instant>>,
    error: Arc<Mutex<Option<String>>>,
    task: tokio::task::JoinHandle<()>,
}

pub struct Devices {
    http: reqwest::Client,
    streams: Mutex<HashMap<String, Stream>>,
}

impl Default for Devices {
    fn default() -> Self {
        Self {
            http: reqwest::Client::builder()
                .http2_prior_knowledge()
                .no_proxy()
                .build()
                .expect("an HTTP/2 client"),
            streams: Mutex::default(),
        }
    }
}

#[derive(Deserialize)]
struct Serial {
    serial: String,
}

#[derive(Deserialize)]
struct Start {
    avd: String,
}

#[derive(Deserialize)]
struct FrameReq {
    serial: String,
    width: u32,
    #[serde(default)]
    after: u64,
}

#[derive(Deserialize)]
struct TouchReq {
    serial: String,
    x: f64,
    y: f64,
    down: bool,
    #[serde(default)]
    pointer: i32,
}

#[derive(Deserialize)]
struct KeyReq {
    serial: String,
    #[serde(default)]
    key: String,
    #[serde(default)]
    text: String,
}

#[derive(Deserialize)]
struct WheelReq {
    serial: String,
    x: f64,
    y: f64,
    dy: f64,
}

#[derive(Deserialize)]
struct AppsReq {
    serial: String,
    session: Option<String>,
}

#[derive(Deserialize)]
struct LaunchReq {
    serial: String,
    package: String,
}

#[derive(Deserialize)]
struct InstallReq {
    serial: String,
    path: String,
    package: Option<String>,
}

fn args<T: serde::de::DeserializeOwned>(v: Value) -> R<T> {
    Ok(serde_json::from_value(v)?)
}

impl Devices {
    pub async fn handle(&self, c: &Core, method: &str, params: Value) -> R<Value> {
        match method {
            "device.list" => self.list(c).await,
            "device.start" => {
                let a: Start = args(params)?;
                let e = start(c, &a.avd).await?;
                c.emit("device.changed", &json!({}));
                Ok(serde_json::to_value(e)?)
            }
            "device.stop" => {
                let a: Serial = args(params)?;
                let e = find(&a.serial)?;
                if let Some(s) = self.streams.lock().unwrap().remove(&a.serial) {
                    s.task.abort();
                }
                stop(&e).await?;
                c.emit("device.changed", &json!({}));
                Ok(Value::Null)
            }
            "device.frame" => {
                let a: FrameReq = args(params)?;
                self.frame(&a).await
            }
            "device.shot" => {
                let a: Serial = args(params)?;
                let g = endpoint(&find(&a.serial)?)?;
                let img: pb::Image =
                    unary(&self.http, &g, "getScreenshot", &pb::ImageFormat::default()).await?;
                let f = img.format.unwrap_or_default();
                Ok(json!({
                    "data": base64::engine::general_purpose::STANDARD.encode(&img.image),
                    "width": f.width,
                    "height": f.height,
                }))
            }
            "device.touch" => {
                let a: TouchReq = args(params)?;
                let e = find(&a.serial)?;
                let (x, y) = self.natural(&e, a.x, a.y);
                let touch = pb::Touch {
                    x,
                    y,
                    identifier: a.pointer,
                    pressure: if a.down { 1024 } else { 0 },
                    touch_major: if a.down { 6 } else { 0 },
                };
                let ev = pb::TouchEvent {
                    touches: vec![touch],
                    display: 0,
                };
                unary::<pb::Empty>(&self.http, &endpoint(&e)?, "sendTouch", &ev).await?;
                Ok(Value::Null)
            }
            // Keys go through adb: the emulator only takes gRPC keys on AVDs with a hardware keyboard, and most have none.
            "device.key" => {
                let a: KeyReq = args(params)?;
                let e = find(&a.serial)?;
                if !a.key.is_empty() {
                    let code = keycode(&a.key)
                        .ok_or_else(|| anyhow!("{} is not a key Saturn can send", a.key))?;
                    adb(
                        c,
                        &e,
                        &["shell", "input", "keyevent", &code.to_string()],
                        15,
                    )
                    .await?;
                } else if a.text.chars().all(|ch| ch == ' ' || ch.is_ascii_graphic()) {
                    let typed = shell_quote(&a.text.replace(' ', "%s"));
                    adb(c, &e, &["shell", "input", "text", &typed], 30).await?;
                } else {
                    let clip = pb::ClipData { text: a.text };
                    unary::<pb::Empty>(&self.http, &endpoint(&e)?, "setClipboard", &clip).await?;
                    adb(c, &e, &["shell", "input", "keyevent", "279"], 15).await?;
                }
                Ok(Value::Null)
            }
            // A short, slow swipe: the emulator's own wheel needs a virtual mouse most AVDs lack, and a slow
            // finger stops where it lifts instead of flinging.
            "device.wheel" => {
                let a: WheelReq = args(params)?;
                let e = find(&a.serial)?;
                let g = endpoint(&e)?;
                let reach = (a.dy * 0.1).clamp(-0.6, 0.6);
                let from = a.y.clamp(0.0, 1.0);
                let to = (from + reach).clamp(0.02, 0.98);
                let from = (to - reach).clamp(0.02, 0.98);
                const STEPS: u32 = 6;
                for i in 0..=STEPS + 1 {
                    let down = i <= STEPS;
                    let v = from + (to - from) * f64::from(i.min(STEPS)) / f64::from(STEPS);
                    let (x, y) = self.natural(&e, a.x, v);
                    let ev = pb::TouchEvent {
                        touches: vec![pb::Touch {
                            x,
                            y,
                            identifier: 0,
                            pressure: if down { 1024 } else { 0 },
                            touch_major: if down { 6 } else { 0 },
                        }],
                        display: 0,
                    };
                    unary::<pb::Empty>(&self.http, &g, "sendTouch", &ev).await?;
                    tokio::time::sleep(Duration::from_millis(if i == STEPS { 120 } else { 16 }))
                        .await;
                }
                Ok(Value::Null)
            }
            "device.rotate" => {
                let a: Serial = args(params)?;
                let e = find(&a.serial)?;
                let upright = matches!(self.rotation(&e.serial), 0 | 2);
                let turn = pb::PhysicalModelValue {
                    target: 1,
                    value: Some(pb::ParameterValue {
                        data: vec![0.0, 0.0, if upright { 90.0 } else { 0.0 }],
                    }),
                    interpolation: 1,
                };
                unary::<pb::Empty>(&self.http, &endpoint(&e)?, "setPhysicalModel", &turn).await?;
                Ok(Value::Null)
            }
            "device.apps" => {
                let a: AppsReq = args(params)?;
                let e = find(&a.serial)?;
                let out = adb(c, &e, &["shell", "pm", "list", "packages", "-3"], 20).await?;
                let mut installed: Vec<String> = out
                    .lines()
                    .filter_map(|l| l.trim().strip_prefix("package:"))
                    .map(str::to_owned)
                    .collect();
                installed.sort();
                let cwd = match &a.session {
                    Some(s) => Some(c.session(s)?.cwd),
                    None => None,
                };
                let (project, apks) = cwd.map(|d| project_apps(Path::new(&d))).unwrap_or_default();
                Ok(json!({ "installed": installed, "project": project, "apks": apks }))
            }
            "device.launch" => {
                let a: LaunchReq = args(params)?;
                launch(c, &find(&a.serial)?, &a.package).await?;
                Ok(Value::Null)
            }
            "device.install" => {
                let a: InstallReq = args(params)?;
                let e = find(&a.serial)?;
                if !a.path.ends_with(".apk") || !Path::new(&a.path).is_file() {
                    bail!("{} is not an APK", a.path);
                }
                adb(c, &e, &["install", "-r", "-t", &a.path], 300).await?;
                if let Some(p) = a.package.filter(|p| !p.is_empty()) {
                    launch(c, &e, &p).await?;
                }
                Ok(Value::Null)
            }
            other => bail!("unknown method: {other}"),
        }
    }

    async fn list(&self, c: &Core) -> R<Value> {
        let avds = avds();
        let mut running = running();
        for e in &mut running {
            if let Some(g) = &e.grpc {
                e.booted = tokio::time::timeout(
                    Duration::from_secs(2),
                    unary::<pb::Status>(&self.http, g, "getStatus", &pb::Empty {}),
                )
                .await
                .ok()
                .and_then(Result::ok)
                .is_some_and(|s| s.booted);
            }
        }
        let sdk = candidates(c, None).into_iter().find(|s| has_emulator(s));
        let problem = if avds.is_empty() && running.is_empty() {
            Some(format!(
                "There are no emulators (AVDs) in {}. Make one in Android Studio or with avdmanager.",
                avd_home().display()
            ))
        } else if sdk.is_none() && running.is_empty() {
            Some(
                "Saturn can't find an Android SDK with the emulator. Set it in Settings › Device."
                    .into(),
            )
        } else {
            None
        };
        Ok(json!({
            "avds": avds,
            "running": running,
            "sdk": sdk.map(|s| s.to_string_lossy().into_owned()),
            "problem": problem,
        }))
    }

    /// How the emulator is turned, as its last picture says: 0 upright, 1 and 3 on their sides, 2 upside down.
    fn rotation(&self, serial: &str) -> i32 {
        self.streams
            .lock()
            .unwrap()
            .get(serial)
            .and_then(|s| s.rx.borrow().as_ref().map(|f| f.rotation))
            .unwrap_or(0)
    }

    /// Where a point on the picture is on the screen in its natural orientation. The UI sends 0..1 of the picture.
    fn natural(&self, e: &Emu, u: f64, v: f64) -> (i32, i32) {
        let rotation = self.rotation(&e.serial);
        let (u, v) = (u.clamp(0.0, 1.0), v.clamp(0.0, 1.0));
        let (x, y) = match rotation {
            1 => (1.0 - v, u),
            2 => (1.0 - u, 1.0 - v),
            3 => (v, 1.0 - u),
            _ => (u, v),
        };
        let px =
            |f: f64, n: u32| ((f * n as f64).round() as i32).clamp(0, n.saturating_sub(1) as i32);
        (px(x, e.width), px(y, e.height))
    }

    /// The next picture of the screen after `after`, or null when the screen didn't change for a while. A request
    /// at a time keeps a slow connection from piling up frames.
    async fn frame(&self, a: &FrameReq) -> R<Value> {
        let width = a.width.clamp(120, 2000);
        let (mut rx, error) = {
            let mut map = self.streams.lock().unwrap();
            let fresh = map
                .get(&a.serial)
                .is_some_and(|s| !s.task.is_finished() && s.width == width);
            if !fresh {
                if let Some(old) = map.remove(&a.serial) {
                    old.task.abort();
                }
                let g = endpoint(&find(&a.serial)?)?;
                map.insert(a.serial.clone(), self.stream(g, width));
            }
            let s = &map[&a.serial];
            *s.polled.lock().unwrap() = Instant::now();
            (s.rx.clone(), s.error.clone())
        };
        let after = a.after;
        let got = tokio::time::timeout(WAIT, async {
            rx.wait_for(|f| f.as_ref().is_some_and(|f| f.seq > after))
                .await
                .map(|r| r.as_ref().cloned().expect("a frame"))
        })
        .await;
        let raw = match got {
            Err(_) => return Ok(Value::Null),
            Ok(Err(_)) => {
                let why = error.lock().unwrap().clone();
                self.streams.lock().unwrap().remove(&a.serial);
                bail!(
                    "Lost the emulator's screen: {}",
                    why.unwrap_or_else(|| "it stopped".into())
                );
            }
            Ok(Ok(r)) => r,
        };
        let jpeg = tokio::task::spawn_blocking(move || {
            let mut out = Vec::new();
            jpeg_encoder::Encoder::new(&mut out, 80)
                .encode(
                    &raw.rgb,
                    raw.w as u16,
                    raw.h as u16,
                    jpeg_encoder::ColorType::Rgb,
                )
                .map(|_| (out, raw))
        })
        .await?
        .map_err(|e| anyhow!("could not encode the screen: {e}"))?;
        let (data, raw) = jpeg;
        Ok(json!({
            "seq": raw.seq,
            "width": raw.w,
            "height": raw.h,
            "rotation": raw.rotation,
            "data": base64::engine::general_purpose::STANDARD.encode(data),
        }))
    }

    fn stream(&self, g: Grpc, width: u32) -> Stream {
        let (tx, rx) = watch::channel(None);
        let polled = Arc::new(Mutex::new(Instant::now()));
        let error = Arc::new(Mutex::new(None));
        let (http, p, err) = (self.http.clone(), polled.clone(), error.clone());
        let task = tokio::spawn(async move {
            if let Err(e) = pump(&http, &g, width, &tx, &p).await {
                *err.lock().unwrap() = Some(format!("{e:#}"));
            }
        });
        Stream {
            width,
            rx,
            polled,
            error,
            task,
        }
    }
}

async fn pump(
    http: &reqwest::Client,
    g: &Grpc,
    width: u32,
    tx: &watch::Sender<Option<Arc<Raw>>>,
    polled: &Mutex<Instant>,
) -> R<()> {
    let fmt = pb::ImageFormat {
        format: 2,
        width,
        height: width * 4,
        ..Default::default()
    };
    // The stream only sends a frame when the screen changes, so the first picture comes from a plain screenshot.
    let mut seq = 0u64;
    let send = |img: pb::Image, seq: u64| {
        let f = img.format.unwrap_or_default();
        let (w, h) = (f.width, f.height);
        if w == 0 || h == 0 || img.image.len() < (w * h * 3) as usize {
            return;
        }
        tx.send_replace(Some(Arc::new(Raw {
            seq,
            w,
            h,
            rotation: f.rotation.map(|r| r.rotation).unwrap_or(0),
            rgb: img.image,
        })));
    };
    let mut reply = call(http, g, "streamScreenshot", &fmt, None).await?;
    if let Ok(first) = unary::<pb::Image>(http, g, "getScreenshot", &fmt).await {
        seq += 1;
        send(first, seq);
    }
    while let Some(img) = reply.next::<pb::Image>().await? {
        if polled.lock().unwrap().elapsed() > IDLE {
            return Ok(());
        }
        seq += 1;
        send(img, seq);
    }
    bail!("the emulator stopped sending its screen")
}

struct Reply {
    resp: reqwest::Response,
    buf: Vec<u8>,
}

impl Reply {
    async fn next<O: Message + Default>(&mut self) -> R<Option<O>> {
        loop {
            if self.buf.len() >= 5 {
                let len = u32::from_be_bytes([self.buf[1], self.buf[2], self.buf[3], self.buf[4]])
                    as usize;
                if self.buf.len() >= 5 + len {
                    let msg = O::decode(&self.buf[5..5 + len])?;
                    self.buf.drain(..5 + len);
                    return Ok(Some(msg));
                }
            }
            match self.resp.chunk().await? {
                Some(b) => self.buf.extend_from_slice(&b),
                None => return Ok(None),
            }
        }
    }
}

/// One gRPC call over plain HTTP/2: a length-prefixed message out, the reply's messages read as they come.
async fn call(
    http: &reqwest::Client,
    g: &Grpc,
    method: &str,
    msg: &impl Message,
    timeout: Option<Duration>,
) -> R<Reply> {
    let body = msg.encode_to_vec();
    let mut framed = Vec::with_capacity(body.len() + 5);
    framed.push(0);
    framed.extend_from_slice(&(body.len() as u32).to_be_bytes());
    framed.extend_from_slice(&body);
    let mut req = http
        .post(format!("http://127.0.0.1:{}/{SERVICE}/{method}", g.port))
        .header("content-type", "application/grpc")
        .header("te", "trailers")
        .body(framed);
    if let Some(t) = &g.token {
        req = req.bearer_auth(t);
    }
    if let Some(t) = timeout {
        req = req.timeout(t);
    }
    let resp = req
        .send()
        .await
        .with_context(|| format!("the emulator's gRPC port {} did not answer", g.port))?;
    if !resp.status().is_success() {
        bail!("the emulator answered {} to {method}", resp.status());
    }
    let header = |k: &str| {
        resp.headers()
            .get(k)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned)
    };
    if let Some(s) = header("grpc-status").filter(|s| s != "0") {
        let why = header("grpc-message").unwrap_or_default();
        bail!("the emulator refused {method} (status {s}) {why}");
    }
    Ok(Reply {
        resp,
        buf: Vec::new(),
    })
}

async fn unary<O: Message + Default>(
    http: &reqwest::Client,
    g: &Grpc,
    method: &str,
    msg: &impl Message,
) -> R<O> {
    call(http, g, method, msg, Some(Duration::from_secs(10)))
        .await?
        .next()
        .await?
        .ok_or_else(|| anyhow!("the emulator gave no answer to {method}"))
}

/// Android's key code for a DOM key name.
fn keycode(key: &str) -> Option<u32> {
    Some(match key {
        "GoHome" => 3,
        "GoBack" => 4,
        "ArrowUp" => 19,
        "ArrowDown" => 20,
        "ArrowLeft" => 21,
        "ArrowRight" => 22,
        "AudioVolumeUp" => 24,
        "AudioVolumeDown" => 25,
        "Power" => 26,
        "Tab" => 61,
        " " => 62,
        "Enter" => 66,
        "Backspace" => 67,
        "PageUp" => 92,
        "PageDown" => 93,
        "Escape" => 111,
        "Delete" => 112,
        "Home" => 122,
        "End" => 123,
        "AppSwitch" => 187,
        _ => return None,
    })
}

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn endpoint(e: &Emu) -> R<Grpc> {
    e.grpc.clone().ok_or_else(|| {
        anyhow!(
            "{} was started without gRPC, so Saturn can't show it. Stop it and start it from Saturn.",
            e.serial
        )
    })
}

fn parse_ini(text: &str) -> HashMap<String, String> {
    text.lines()
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned()))
        .collect()
}

fn read_ini(p: &Path) -> HashMap<String, String> {
    std::fs::read_to_string(p)
        .map(|t| parse_ini(&t))
        .unwrap_or_default()
}

fn avd_home() -> PathBuf {
    let env = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    env("ANDROID_AVD_HOME")
        .or_else(|| env("ANDROID_USER_HOME").map(|d| d.join("avd")))
        .or_else(|| env("ANDROID_EMULATOR_HOME").map(|d| d.join("avd")))
        .unwrap_or_else(|| saturn_base::paths::home().join(".android/avd"))
}

fn num(m: &HashMap<String, String>, k: &str) -> u32 {
    m.get(k).and_then(|v| v.parse().ok()).unwrap_or(0)
}

fn avd_at(name: &str, dir: &Path, target: Option<String>) -> Avd {
    let cfg = read_ini(&dir.join("config.ini"));
    let last = std::fs::read_to_string(dir.join("emu-launch-params.txt"))
        .ok()
        .and_then(|t| t.lines().nth(1).map(PathBuf::from))
        .and_then(|emu| emu.parent()?.parent().map(Path::to_path_buf));
    Avd {
        name: name.to_owned(),
        title: cfg
            .get("avd.ini.displayname")
            .cloned()
            .unwrap_or_else(|| name.replace('_', " ")),
        api: target
            .or_else(|| cfg.get("target").cloned())
            .map(|t| t.trim_start_matches("android-").to_owned()),
        device: cfg.get("hw.device.name").cloned(),
        width: num(&cfg, "hw.lcd.width"),
        height: num(&cfg, "hw.lcd.height"),
        sysdir: cfg.get("image.sysdir.1").cloned(),
        last,
    }
}

pub fn avds() -> Vec<Avd> {
    let home = avd_home();
    let Ok(rd) = std::fs::read_dir(&home) else {
        return vec![];
    };
    let mut out: Vec<Avd> = rd
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if p.extension()? != "ini" {
                return None;
            }
            let name = p.file_stem()?.to_string_lossy().into_owned();
            let ini = read_ini(&p);
            let dir = ini
                .get("path")
                .map(PathBuf::from)
                .filter(|d| d.is_dir())
                .unwrap_or_else(|| home.join(format!("{name}.avd")));
            dir.is_dir()
                .then(|| avd_at(&name, &dir, ini.get("target").cloned()))
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

fn running_dirs() -> Vec<PathBuf> {
    let mut v = vec![];
    if let Some(d) = std::env::var_os("XDG_RUNTIME_DIR").filter(|d| !d.is_empty()) {
        v.push(PathBuf::from(d).join("avd/running"));
    }
    // SAFETY: getuid has no preconditions.
    v.push(PathBuf::from(format!("/run/user/{}/avd/running", unsafe {
        libc::getuid()
    })));
    v.push(avd_home().join("running"));
    v.dedup();
    v
}

fn alive(pid: i32) -> bool {
    // SAFETY: signal 0 only checks that the process exists.
    pid > 0
        && (unsafe { libc::kill(pid, 0) } == 0
            || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM))
}

/// The emulators that say they are running, from the files they advertise themselves in.
pub fn running() -> Vec<Emu> {
    let mut out = vec![];
    for dir in running_dirs() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for f in rd.flatten() {
            let name = f.file_name().to_string_lossy().into_owned();
            let Some(pid) = name
                .strip_prefix("pid_")
                .and_then(|n| n.strip_suffix(".ini"))
                .and_then(|n| n.parse::<i32>().ok())
            else {
                continue;
            };
            if !alive(pid) || out.iter().any(|e: &Emu| e.pid == pid) {
                continue;
            }
            let ini = read_ini(&f.path());
            let Some(port) = ini.get("port.serial") else {
                continue;
            };
            let avd_name = ini.get("avd.name").cloned().unwrap_or_default();
            let avd = ini
                .get("avd.dir")
                .map(|d| avd_at(&avd_name, Path::new(d), None));
            out.push(Emu {
                serial: format!("emulator-{port}"),
                title: avd
                    .as_ref()
                    .map(|a| a.title.clone())
                    .unwrap_or_else(|| avd_name.clone()),
                width: avd.as_ref().map(|a| a.width).unwrap_or(0),
                height: avd.as_ref().map(|a| a.height).unwrap_or(0),
                avd: avd_name,
                viewable: ini.contains_key("grpc.port"),
                booted: false,
                pid,
                grpc: ini
                    .get("grpc.port")
                    .and_then(|p| p.parse().ok())
                    .map(|port| Grpc {
                        port,
                        token: ini.get("grpc.token").cloned().filter(|t| !t.is_empty()),
                    }),
                sdk: ini
                    .get("launcher.dir")
                    .and_then(|d| Path::new(d).parent().map(Path::to_path_buf)),
            });
        }
    }
    out.sort_by(|a, b| a.serial.cmp(&b.serial));
    out
}

fn find(serial: &str) -> R<Emu> {
    running()
        .into_iter()
        .find(|e| e.serial == serial)
        .ok_or_else(|| anyhow!("{serial} is not running"))
}

fn has_emulator(sdk: &Path) -> bool {
    sdk.join("emulator/emulator").is_file()
}

/// Where to look for an SDK: Settings › Device, the environment, the usual folder, and the SDKs that ran this AVD or
/// any running emulator.
fn candidates(c: &Core, avd: Option<&Avd>) -> Vec<PathBuf> {
    let mut v = vec![];
    let set = saturn_base::config::read_raw(&c.paths.config)
        .ok()
        .and_then(|raw| {
            raw.get("app")?
                .get("device_sdk")?
                .as_str()
                .map(str::to_owned)
        })
        .filter(|s| !s.trim().is_empty());
    if let Some(s) = set {
        v.push(PathBuf::from(saturn_base::paths::expand_home(s.trim())));
    }
    for k in ["ANDROID_HOME", "ANDROID_SDK_ROOT"] {
        if let Some(d) = std::env::var_os(k).filter(|d| !d.is_empty()) {
            v.push(PathBuf::from(d));
        }
    }
    v.push(saturn_base::paths::home().join("Android/Sdk"));
    if let Some(l) = avd.and_then(|a| a.last.clone()) {
        v.push(l);
    }
    v.extend(running().into_iter().filter_map(|e| e.sdk));
    let mut seen = vec![];
    v.retain(|p| {
        let new = !seen.contains(p);
        seen.push(p.clone());
        new
    });
    v
}

fn sdk_for(c: &Core, avd: &Avd) -> R<PathBuf> {
    candidates(c, Some(avd))
        .into_iter()
        .find(|s| has_emulator(s) && avd.sysdir.as_ref().is_none_or(|d| s.join(d).is_dir()))
        .ok_or_else(|| {
            anyhow!(
                "No Android SDK Saturn knows has the emulator{}. Set the SDK in Settings › Device.",
                avd.sysdir
                    .as_ref()
                    .map(|d| format!(" and {}'s system image ({d})", avd.name))
                    .unwrap_or_default()
            )
        })
}

fn free_port() -> R<u16> {
    let taken: Vec<String> = running().into_iter().map(|e| e.serial).collect();
    (5554..=5584)
        .step_by(2)
        .find(|p| {
            !taken.contains(&format!("emulator-{p}"))
                && [*p, *p + 1, *p + 3000]
                    .iter()
                    .all(|q| std::net::TcpListener::bind(("127.0.0.1", *q)).is_ok())
        })
        .ok_or_else(|| anyhow!("every emulator port from 5554 to 5585 is taken"))
}

fn tail(p: &Path) -> String {
    let t = std::fs::read_to_string(p).unwrap_or_default();
    let lines: Vec<&str> = t
        .lines()
        .filter(|l| l.contains("ERROR") || l.contains("FATAL") || l.contains("PANIC"))
        .collect();
    let pick = if lines.is_empty() {
        t.lines()
            .rev()
            .take(3)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect()
    } else {
        lines
    };
    pick.join("\n")
}

/// Starts an AVD with no window of its own and gRPC behind a token, and waits until it has advertised itself. One
/// that is already running is just returned.
async fn start(c: &Core, name: &str) -> R<Emu> {
    if let Some(e) = running().into_iter().find(|e| e.avd == name) {
        return Ok(e);
    }
    let avd = avds()
        .into_iter()
        .find(|a| a.name == name)
        .ok_or_else(|| anyhow!("there is no AVD called {name}"))?;
    let sdk = sdk_for(c, &avd)?;
    let port = free_port()?;
    // The emulator only serves gRPC, and only says it is running, when it is given a port for it.
    let grpc = port + 3000;
    let dir = c.paths.state.join("devices");
    std::fs::create_dir_all(&dir)?;
    let log_path = dir.join(format!("{name}.log"));
    let log = std::fs::File::create(&log_path)?;
    let mut child = Command::new(sdk.join("emulator/emulator"))
        .args([
            "-avd",
            name,
            "-port",
            &port.to_string(),
            "-grpc",
            &grpc.to_string(),
        ])
        .args([
            "-no-window",
            "-no-audio",
            "-no-boot-anim",
            "-grpc-use-token",
        ])
        .env("ANDROID_HOME", &sdk)
        .env("ANDROID_SDK_ROOT", &sdk)
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log)
        .process_group(0)
        .spawn()
        .with_context(|| format!("could not run {}", sdk.join("emulator/emulator").display()))?;
    // The launcher hands over to qemu and leaves; a failure shows as a bad exit before the emulator advertises.
    let failed = Arc::new(Mutex::new(None));
    let f = failed.clone();
    std::thread::spawn(move || {
        if let Ok(s) = child.wait()
            && !s.success()
        {
            *f.lock().unwrap() = Some(s);
        }
    });
    let serial = format!("emulator-{port}");
    let deadline = Instant::now() + BOOT;
    loop {
        if let Some(e) = running().into_iter().find(|e| e.serial == serial) {
            return Ok(e);
        }
        if let Some(s) = *failed.lock().unwrap() {
            bail!("The emulator stopped ({s}). {}", tail(&log_path));
        }
        if Instant::now() > deadline {
            bail!(
                "The emulator did not start in time; see {}",
                log_path.display()
            );
        }
        tokio::time::sleep(Duration::from_millis(400)).await;
    }
}

async fn stop(e: &Emu) -> R<()> {
    // SAFETY: plain signals to the emulator's own process.
    unsafe { libc::kill(e.pid, libc::SIGTERM) };
    let deadline = Instant::now() + Duration::from_secs(20);
    while alive(e.pid) {
        if Instant::now() > deadline {
            // SAFETY: as above.
            unsafe { libc::kill(e.pid, libc::SIGKILL) };
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    Ok(())
}

fn adb_bin(c: &Core, e: &Emu) -> PathBuf {
    e.sdk
        .iter()
        .cloned()
        .chain(candidates(c, None))
        .map(|s| s.join("platform-tools/adb"))
        .find(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from("adb"))
}

async fn adb(c: &Core, e: &Emu, args: &[&str], secs: u64) -> R<String> {
    let bin = adb_bin(c, e);
    let run = tokio::process::Command::new(&bin)
        .arg("-s")
        .arg(&e.serial)
        .args(args)
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output();
    let out = tokio::time::timeout(Duration::from_secs(secs), run)
        .await
        .map_err(|_| anyhow!("adb {} took too long", args.join(" ")))?
        .with_context(|| format!("could not run {}", bin.display()))?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        bail!(
            "adb {}: {}",
            args.join(" "),
            err.trim().lines().last().unwrap_or(text.trim())
        );
    }
    Ok(text)
}

async fn launch(c: &Core, e: &Emu, package: &str) -> R<()> {
    if !package
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || ch == '.' || ch == '_')
    {
        bail!("{package} is not a package name");
    }
    let out = adb(
        c,
        e,
        &[
            "shell",
            "monkey",
            "-p",
            package,
            "-c",
            "android.intent.category.LAUNCHER",
            "1",
        ],
        30,
    )
    .await?;
    if out.contains("No activities found") || out.contains("monkey aborted") {
        bail!(
            "{package} is not installed on {}, or has nothing to open",
            e.serial
        );
    }
    Ok(())
}

fn app_in(dir: &Path) -> Option<ProjectApp> {
    let name = || {
        dir.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    if let Ok(t) = std::fs::read_to_string(dir.join("app.json"))
        && let Ok(v) = serde_json::from_str::<Value>(&t)
        && let Some(pkg) = v.pointer("/expo/android/package").and_then(Value::as_str)
    {
        return Some(ProjectApp {
            name: v
                .pointer("/expo/name")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .unwrap_or_else(name),
            package: pkg.to_owned(),
            dir: dir.to_string_lossy().into_owned(),
        });
    }
    let re = regex::Regex::new(r#"applicationId\s*=?\s*["']([\w.]+)["']"#).ok()?;
    [
        "android/app/build.gradle",
        "android/app/build.gradle.kts",
        "app/build.gradle",
        "app/build.gradle.kts",
    ]
    .iter()
    .filter_map(|f| std::fs::read_to_string(dir.join(f)).ok())
    .find_map(|t| re.captures(&t).map(|m| m[1].to_owned()))
    .map(|package| ProjectApp {
        name: name(),
        package,
        dir: dir.to_string_lossy().into_owned(),
    })
}

fn apks_in(dir: &Path, out: &mut Vec<Apk>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for f in rd.flatten() {
        let p = f.path();
        if p.extension().is_some_and(|x| x == "apk")
            && let Ok(m) = f.metadata()
        {
            out.push(Apk {
                name: p
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
                path: p.to_string_lossy().into_owned(),
                size: m.len(),
                at: m
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_millis() as i64)
                    .unwrap_or(0),
            });
        }
    }
}

/// The Android apps in a checkout, at its root or one level into packages/ or apps/, and the APKs it has built.
fn project_apps(root: &Path) -> (Vec<ProjectApp>, Vec<Apk>) {
    let mut dirs = vec![root.to_path_buf()];
    for sub in ["packages", "apps"] {
        if let Ok(rd) = std::fs::read_dir(root.join(sub)) {
            let mut more: Vec<PathBuf> = rd
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_dir())
                .collect();
            more.sort();
            dirs.extend(more);
        }
    }
    let mut apps = vec![];
    let mut apks = vec![];
    apks_in(root, &mut apks);
    for d in &dirs {
        if let Some(a) = app_in(d) {
            apps.push(a);
        }
        for kind in ["debug", "release"] {
            apks_in(
                &d.join("android/app/build/outputs/apk").join(kind),
                &mut apks,
            );
            apks_in(&d.join("app/build/outputs/apk").join(kind), &mut apks);
        }
    }
    apks.sort_by_key(|a| std::cmp::Reverse(a.at));
    (apps, apks)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_advertised_ini() {
        let m =
            parse_ini("grpc.port=8554\nport.serial=5580\navd.name=pixel\ncmdline=\"a\" \"b\"\n");
        assert_eq!(m["grpc.port"], "8554");
        assert_eq!(m["port.serial"], "5580");
        assert_eq!(m["avd.name"], "pixel");
    }

    #[test]
    fn finds_expo_and_gradle_apps() {
        let t = tempfile::tempdir().unwrap();
        let expo = t.path().join("packages/mobile");
        std::fs::create_dir_all(&expo).unwrap();
        std::fs::write(
            expo.join("app.json"),
            r#"{"expo":{"name":"Saturn","android":{"package":"dev.saturn.app"}}}"#,
        )
        .unwrap();
        let native = t.path().join("apps/native/android/app");
        std::fs::create_dir_all(&native).unwrap();
        std::fs::write(
            native.join("build.gradle.kts"),
            "android {\n  defaultConfig {\n    applicationId = \"com.x.y\"\n  }\n}",
        )
        .unwrap();
        let out = t
            .path()
            .join("apps/native/android/app/build/outputs/apk/debug");
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("app-debug.apk"), b"pk").unwrap();
        let (apps, apks) = project_apps(t.path());
        let pkgs: Vec<&str> = apps.iter().map(|a| a.package.as_str()).collect();
        assert_eq!(pkgs, ["dev.saturn.app", "com.x.y"]);
        assert_eq!(apps[0].name, "Saturn");
        assert_eq!(apks.len(), 1);
        assert_eq!(apks[0].name, "app-debug.apk");
    }

    #[test]
    fn maps_picture_points_to_the_natural_screen() {
        let d = Devices::default();
        let e = Emu {
            serial: "emulator-1".into(),
            avd: "a".into(),
            title: "a".into(),
            width: 1000,
            height: 2000,
            viewable: true,
            booted: true,
            pid: 0,
            grpc: None,
            sdk: None,
        };
        assert_eq!(d.natural(&e, 0.5, 0.25), (500, 500));
        assert_eq!(d.natural(&e, 1.0, 1.0), (999, 1999));
    }
}
