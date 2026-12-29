//! Optional capture and speech providers. All targets come from the local
//! desktop's device list. RPC and Rune commands cannot supply program names,
//! arguments, file paths, or an arbitrary monitor identifier.
use super::worker::{Stop, Worker};
use anyhow::{Context, Result, bail, ensure};
use image::{ImageFormat, RgbaImage};
use std::{
    env,
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    process::Command,
};

#[cfg(target_os = "linux")]
mod wayland;
#[cfg(target_os = "linux")]
mod x11;
const IMAGE_LIMIT: u64 = 36 << 20;
pub(super) const VIDEO_LIMIT: u64 = 256 << 20;

#[derive(Clone, Debug)]
pub(super) struct Source {
    pub title: String,
    input: Input,
}

#[derive(Clone, Debug)]
enum Input {
    #[cfg(target_os = "linux")]
    X11(x11::Target),
    #[cfg(target_os = "linux")]
    Wayland(wayland::Target),
    #[cfg(target_os = "linux")]
    Portal,
    #[cfg(target_os = "macos")]
    MacScreen(String),
    #[cfg(target_os = "macos")]
    MacSelect,
    #[cfg(target_os = "windows")]
    Gdi(Option<u64>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Region {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    pub screen: [u32; 2],
}

impl Region {
    pub fn from_drag(a: [f32; 2], b: [f32; 2], screen: [u32; 2]) -> Option<Self> {
        let edge = |i: usize, end: bool| {
            let frac = if end { a[i].max(b[i]) } else { a[i].min(b[i]) };
            (frac.clamp(0., 1.) * screen[i] as f32).round() as u32
        };
        let (x, y) = (edge(0, false), edge(1, false));
        let (w, h) = (
            edge(0, true).saturating_sub(x),
            edge(1, true).saturating_sub(y),
        );
        (w >= 2 && h >= 2).then_some(Self { x, y, w, h, screen })
    }

    pub fn crop(self, img: &RgbaImage) -> Result<RgbaImage> {
        ensure!(
            self.screen == [img.width(), img.height()]
                && self.x + self.w <= img.width()
                && self.y + self.h <= img.height(),
            "Selection no longer fits the image"
        );
        Ok(image::imageops::crop_imm(img, self.x, self.y, self.w, self.h).to_image())
    }
}

pub(super) struct RecordingOptions {
    pub region: Option<Region>,
    pub fps: u32,
    pub microphone: bool,
    pub seconds: u64,
    #[cfg(target_os = "linux")]
    pub ink: super::ink::Bridge,
}

pub(super) struct Video {
    _folder: tempfile::TempDir,
    pub path: PathBuf,
    pub size: u64,
}

pub(super) fn available(name: &str) -> bool {
    let Some(path) = env::var_os("PATH") else {
        return false;
    };
    env::split_paths(&path)
        .filter(|dir| dir.is_absolute())
        .any(|dir| {
            let p = dir.join(name);
            if cfg!(windows) {
                p.with_extension("exe").is_file()
            } else {
                p.is_file()
            }
        })
}

pub(super) fn sources(worker: &Worker) -> Result<Vec<Source>> {
    let mut list = Vec::new();
    #[cfg(target_os = "linux")]
    {
        let session = env::var("XDG_SESSION_TYPE").unwrap_or_default();
        let wayland =
            session == "wayland" || session != "x11" && env::var_os("WAYLAND_DISPLAY").is_some();
        if wayland {
            list.extend(wayland::sources(worker));
        } else if let Ok(display) = env::var("DISPLAY")
            && !display.is_empty()
        {
            list.extend(x11::sources(display)?);
        }
        if env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some() {
            list.push(Source {
                title: "Desktop portal · choose a window or area".into(),
                input: Input::Portal,
            });
        }
    }
    #[cfg(target_os = "macos")]
    {
        list.push(Source {
            title: "Select a window or area".into(),
            input: Input::MacSelect,
        });
        if available("ffmpeg") {
            let devices = worker.devices(Command::new("ffmpeg").args([
                "-hide_banner",
                "-f",
                "avfoundation",
                "-list_devices",
                "true",
                "-i",
                "",
            ]))?;
            for line in devices
                .lines()
                .filter_map(|s| s.rsplit_once("] ").map(|(_, v)| v))
            {
                if line.starts_with("Capture screen ") {
                    list.push(Source {
                        title: line.into(),
                        input: Input::MacScreen(line.into()),
                    });
                }
            }
        }
    }
    #[cfg(target_os = "windows")]
    if available("ffmpeg") {
        list.push(Source {
            title: "Entire desktop".into(),
            input: Input::Gdi(None),
        });
        if let Ok(windows)=worker.list(Command::new("powershell.exe").args(["-NoProfile", "-NonInteractive","-Command",
            "[Console]::OutputEncoding=[Text.Encoding]::UTF8; ConvertTo-Json -Compress -InputObject @(Get-Process | Where-Object { $_.MainWindowHandle -ne 0 } | Select-Object @{n='id';e={$_.MainWindowHandle.ToInt64()}}, MainWindowTitle)"
        ])) && let Ok(rows)=serde_json::from_str::<Vec<serde_json::Value>>(&windows) {
            for row in rows {
                if let (Some(id),Some(name))=(row["id"].as_u64(),row["MainWindowTitle"].as_str()) && id>0 && !name.is_empty() {
                    list.push(Source{ title:name.to_string(), input:Input::Gdi(Some(id)) });
                }
            }
        }
    }
    ensure!(
        !list.is_empty(),
        "No desktop capture provider available. Check your display, FFmpeg or the Wayland screenshot portal. You can still import a picture and review saved snapshots."
    );
    Ok(list)
}

pub(super) fn image(path: &Path) -> Result<RgbaImage> {
    ensure!(path.is_file(), "Choose a regular image file.");
    let file = File::open(path)?;
    let meta = file.metadata()?;
    ensure!(
        meta.is_file() && meta.len() <= IMAGE_LIMIT,
        "Choose an image up to 36 MiB."
    );
    let mut buf = Vec::new();
    file.take(IMAGE_LIMIT + 1).read_to_end(&mut buf)?;
    ensure!(buf.len() as u64 <= IMAGE_LIMIT, "Image exceeds 36 MiB");
    let format = image::guess_format(&buf)?;
    ensure!(
        matches!(
            format,
            ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP
        ),
        "Choose a PNG, JPEG or WebP image."
    );
    crate::markup::decode_bytes(&buf, format).map_err(anyhow::Error::msg)
}

impl Source {
    pub fn can_record(&self) -> bool {
        match &self.input {
            #[cfg(target_os = "linux")]
            Input::Portal => false,
            #[cfg(target_os = "linux")]
            Input::Wayland(target) => target.can_record(),
            #[cfg(target_os = "macos")]
            Input::MacSelect => false,
            #[cfg(target_os = "linux")]
            Input::X11(target) => target.encoder,
            #[cfg(not(target_os = "linux"))]
            _ => true,
        }
    }

    pub fn picture(&self, worker: &Worker) -> Result<RgbaImage> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("frame.png");
        match &self.input {
            #[cfg(target_os = "linux")]
            Input::Portal => return super::portal::screenshot(worker),
            #[cfg(target_os = "linux")]
            Input::X11(target) => return target.picture(),
            #[cfg(target_os = "linux")]
            Input::Wayland(target) => target.picture(worker, &path)?,
            #[cfg(target_os = "macos")]
            Input::MacSelect => {
                worker.run(
                    Command::new("screencapture")
                        .args(["-i", "-x", "-t", "png"])
                        .arg(&path),
                    120,
                    Stop::Kill,
                    None,
                )?;
            }
            #[cfg(not(target_os = "linux"))]
            _ => {
                let mut cmd = self.ffmpeg(5)?;
                cmd.args(["-frames:v", "1", "-threads", "1", "-an", "-update", "1"])
                    .arg(&path);
                worker.run(&mut cmd, 12, Stop::Kill, None)?;
            }
        }
        image(&path)
    }

    #[cfg(not(target_os = "linux"))]
    fn ffmpeg(&self, fps: u32) -> Result<Command> {
        let mut cmd = Command::new("ffmpeg");
        cmd.args(["-hide_banner", "-loglevel", "error", "-y"]);
        let fps = fps.to_string();
        match &self.input {
            #[cfg(target_os = "macos")]
            Input::MacScreen(name) => {
                cmd.args([
                    "-f",
                    "avfoundation",
                    "-framerate",
                    &fps,
                    "-capture_cursor",
                    "1",
                    "-i",
                    &format!("{name}:none"),
                ]);
            }
            #[cfg(target_os = "windows")]
            Input::Gdi(window) => {
                let input = window
                    .map(|v| format!("hwnd={v}"))
                    .unwrap_or_else(|| "desktop".into());
                cmd.args(["-f", "gdigrab", "-framerate", &fps, "-i", &input]);
            }
            #[cfg(not(target_os = "windows"))]
            _ => bail!("This source does not use FFmpeg"),
        }
        Ok(cmd)
    }

    pub fn record(&self, worker: &Worker, options: RecordingOptions) -> Result<Video> {
        let RecordingOptions { fps, seconds, .. } = options;
        #[cfg(not(target_os = "linux"))]
        let RecordingOptions {
            region, microphone, ..
        } = options;
        ensure!(
            self.can_record(),
            "This capture source only supports screenshots."
        );
        ensure!(
            (1..=900).contains(&seconds) && (5..=60).contains(&fps),
            "Invalid recording duration or frame rate"
        );
        let folder = tempfile::tempdir()?;
        let path = folder.path().join("capture.mp4");
        match &self.input {
            #[cfg(target_os = "linux")]
            Input::X11(target) => target.record(worker, &options, &path)?,
            #[cfg(target_os = "linux")]
            Input::Wayland(target) => {
                let mut cmd = target.recorder(worker, &options, &path)?;
                let file = File::create(&path)?;
                worker.run(
                    &mut cmd,
                    seconds,
                    Stop::Interrupt,
                    Some((&file, VIDEO_LIMIT)),
                )?;
            }
            #[cfg(target_os = "linux")]
            Input::Portal => bail!("This portal offers still images only."),
            #[cfg(not(target_os = "linux"))]
            _ => {
                let mut cmd = self.ffmpeg(fps)?;
                if microphone {
                    audio_input(worker, &mut cmd)?;
                }
                encoder(&mut cmd, seconds, microphone, region, &path);
                let file = File::create(&path)?;
                worker.run(&mut cmd, seconds, Stop::Quit, Some((&file, VIDEO_LIMIT)))?;
            }
        }
        let size = path.metadata()?.len();
        ensure!(
            (128..=VIDEO_LIMIT).contains(&size),
            "Empty or oversized recording. Check permissions and input devices."
        );
        Ok(Video {
            _folder: folder,
            path,
            size,
        })
    }
}

fn encoder(cmd: &mut Command, seconds: u64, microphone: bool, region: Option<Region>, path: &Path) {
    let mut filters = String::new();
    if let Some(r) = region {
        filters = format!("crop={}:{}:{}:{}:exact=1,", r.w, r.h, r.x, r.y);
    }
    filters.push_str("pad=ceil(iw/2)*2:ceil(ih/2)*2");
    cmd.args([
        "-vf", &filters, "-codec:v", "libx264", "-pix_fmt", "yuv420p", "-preset", "veryfast",
        "-threads", "2", "-crf", "20",
    ]);
    if microphone {
        cmd.args(["-c:a", "aac", "-ac", "1", "-b:a", "96k"]);
    }
    cmd.args([
        "-t",
        &seconds.to_string(),
        "-fs",
        &(VIDEO_LIMIT - (4 << 20)).to_string(),
    ])
    .arg(path);
}

fn audio_input(_worker: &Worker, cmd: &mut Command) -> Result<()> {
    #[cfg(target_os = "linux")]
    cmd.args(["-f", "pulse", "-i", "default"]);
    #[cfg(target_os = "macos")]
    cmd.args(["-f", "avfoundation", "-i", ":default"]);
    #[cfg(target_os = "windows")]
    {
        let list = _worker.devices(Command::new("ffmpeg").args([
            "-hide_banner",
            "-list_devices",
            "true",
            "-f",
            "dshow",
            "-i",
            "dummy",
        ]))?;
        let mic = list
            .lines()
            .find(|line| line.contains("(audio)"))
            .and_then(|line| line.split('"').nth(1))
            .context("No DirectShow microphone found.")?;
        cmd.args(["-f", "dshow", "-i", &format!("audio={mic}")]);
    }
    Ok(())
}

pub(super) fn dictate(worker: &Worker) -> Result<Vec<u8>> {
    #[cfg(target_os = "linux")]
    if available("parec") {
        return worker.microphone(Command::new("parec").args([
            "--raw",
            "--format=s16le",
            "--channels=1",
            "--rate=16000",
            "--latency-msec=80",
            "--client-name=Saturn",
        ]));
    }
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-hide_banner", "-loglevel", "error", "-nostdin"]);
    audio_input(worker, &mut cmd)?;
    worker.microphone(cmd.args([
        "-ac", "1", "-ar", "16000", "-t", "60", "-f", "s16le", "pipe:1",
    ]))
}

pub(super) fn read_aloud(worker: &Worker, text: &str, rate: u16, language: &str) -> Result<()> {
    let wpm = (u32::from(rate) * 175 / 100).to_string();
    #[cfg(target_os = "linux")]
    let mut cmd = {
        let bin = if available("espeak-ng") {
            "espeak-ng"
        } else {
            "espeak"
        };
        let mut command = Command::new(bin);
        command.args(["-s", &wpm, "--stdin"]);
        if matches!(language, "da" | "en") {
            command.args(["-v", language]);
        }
        command
    };
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut command = Command::new("say");
        command.args(["-r", &wpm]);
        command
    };
    #[cfg(target_os = "windows")]
    let mut cmd = {
        let mut command = Command::new("powershell.exe");
        let speed = (i32::from(rate) - 100) / 12;
        command.env("SATURN_TTS_SPEED", speed.to_string());
        command.args(["-NoProfile","-NonInteractive","-Command",
            "Add-Type -AssemblyName System.Speech; [Console]::InputEncoding=[Text.Encoding]::UTF8; $speech=New-Object System.Speech.Synthesis.SpeechSynthesizer; $speech.Rate=[int]$env:SATURN_TTS_SPEED; $speech.Speak([Console]::In.ReadToEnd()); $speech.Dispose()"]);
        command
    };
    worker.speech(&mut cmd, text)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn backwards_drags_are_clipped_to_the_captured_pixels() {
        let crop = Region::from_drag([2., 0.9], [0.2, -1.], [100, 50]).unwrap();
        assert_eq!((crop.x, crop.y, crop.w, crop.h), (20, 0, 80, 45));
        assert!(crop.crop(&RgbaImage::new(1, 1)).is_err());
        assert_eq!(
            crop.crop(&RgbaImage::new(100, 50)).unwrap().dimensions(),
            (80, 45)
        );
        assert!(Region::from_drag([0., 0.], [0.001, 0.2], [600, 500]).is_none());
    }
}
