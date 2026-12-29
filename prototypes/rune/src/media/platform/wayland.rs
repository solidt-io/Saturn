//! Resolve the visible geometry again immediately before capture. A window
//! on an inactive workspace must never capture what is in its old location.
use super::*;
use serde::Deserialize;

#[derive(Clone, Debug)]
pub(super) struct Target {
    screen: String,
    client: Option<(String, i64)>,
    recorder: bool,
}

#[derive(Deserialize)]
struct Workspace {
    id: i64,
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

#[derive(Deserialize)]
struct Window {
    address: String,
    pid: i64,
    title: String,
    at: [i32; 2],
    size: [i32; 2],
    monitor: i64,
    workspace: Workspace,
    mapped: bool,
    hidden: bool,
}

impl Monitor {
    fn visible(&self, window: &Window) -> bool {
        window.monitor == self.id
            && window.mapped
            && !window.hidden
            && window.workspace.id != 0
            && (window.workspace.id == self.active_workspace.id
                || self
                    .special_workspace
                    .as_ref()
                    .is_some_and(|s| s.id == window.workspace.id))
    }
    fn rect(&self) -> Option<[i32; 4]> {
        if self.width <= 0 || self.height <= 0 || self.scale <= 0. || !self.scale.is_finite() {
            return None;
        }
        let mut size = [self.width, self.height].map(|v| (f64::from(v) / self.scale).round());
        if size
            .iter()
            .any(|&v| !(2.0..=f64::from(i32::MAX)).contains(&v))
        {
            return None;
        }
        if self.transform % 2 != 0 {
            size.swap(0, 1);
        }
        let [width, height] = size.map(|v| v as i32);
        self.x.checked_add(width)?;
        self.y.checked_add(height)?;
        Some([self.x, self.y, width, height])
    }

    fn geometry(
        &self,
        window: Option<&Window>,
        region: Option<Region>,
    ) -> Result<(String, [i32; 4])> {
        let display @ [mx, my, mw, mh] = self.rect().context("Display has no visible pixels")?;
        let [mut x, mut y, mut width, mut height] =
            window.map_or(display, |w| [w.at[0], w.at[1], w.size[0], w.size[1]]);
        // wf-recorder silently records the entire output for out-of-bounds
        // geometry. Require the preview and the recording to fit the same output.
        ensure!(
            width > 0
                && height > 0
                && x >= mx
                && y >= my
                && x.checked_add(width).is_some_and(|end| end <= mx + mw)
                && y.checked_add(height).is_some_and(|end| end <= my + mh),
            "Move the selected window fully onto this display and try again."
        );
        if let Some(r) = region {
            let (left, w) = selected_axis(r.x, r.w, r.screen[0], width)?;
            let (top, h) = selected_axis(r.y, r.h, r.screen[1], height)?;
            x += left;
            y += top;
            width = w;
            height = h;
        }
        ensure!(width >= 2 && height >= 2, "Enlarge the selected area");
        Ok((
            format!("{x},{y} {width}x{height}"),
            [x - mx, y - my, width, height],
        ))
    }
}

// Map both screenshot edges inwards. Rounding the offset and length
// independently can cross the output boundary even for a valid selection.
fn selected_axis(start: u32, length: u32, pixels: u32, logical: i32) -> Result<(i32, i32)> {
    let end = start
        .checked_add(length)
        .filter(|&end| pixels > 0 && end <= pixels)
        .context("Selection no longer fits the image")?;
    let scaled = |v| u64::from(v) * logical as u64;
    let left = scaled(start).div_ceil(u64::from(pixels)) as i32;
    let right = (scaled(end) / u64::from(pixels)) as i32;
    Ok((left, right - left))
}

fn monitors(worker: &Worker) -> Result<Vec<Monitor>> {
    Ok(serde_json::from_str(
        &worker.list(Command::new("hyprctl").args(["monitors", "-j"]))?,
    )?)
}
fn windows(worker: &Worker) -> Result<Vec<Window>> {
    Ok(serde_json::from_str(
        &worker.list(Command::new("hyprctl").args(["clients", "-j"]))?,
    )?)
}

pub(super) fn sources(worker: &Worker) -> Vec<Source> {
    let recorder = available("wf-recorder");
    let picture = available("grim");
    let mut list = vec![];
    if !recorder && !picture {
        return list;
    }
    if !available("hyprctl") || env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_none() {
        if picture {
            list.push(Source {
                title: "All Wayland displays · grim".into(),
                input: Input::Wayland(Target {
                    screen: String::new(),
                    client: None,
                    recorder: false,
                }),
            });
        }
        return list;
    }
    let windows = windows(worker).unwrap_or_default();
    for monitor in monitors(worker).unwrap_or_default() {
        let target = Target {
            screen: monitor.name.clone(),
            client: None,
            recorder,
        };
        list.push(Source {
            title: format!("Entire display · {}", monitor.name),
            input: Input::Wayland(target.clone()),
        });
        for window in windows.iter().filter(|w| monitor.visible(w)).take(256) {
            let client = Some((window.address.clone(), window.pid));
            let title = window.title.chars().take(96).collect::<String>();
            list.push(Source {
                title: format!("Visible area · {title}"),
                input: Input::Wayland(Target {
                    client,
                    ..target.clone()
                }),
            });
        }
    }
    list
}

impl Target {
    pub fn can_record(&self) -> bool {
        self.recorder
    }

    fn geometry(&self, worker: &Worker, region: Option<Region>) -> Result<(String, [i32; 4])> {
        let monitor = monitors(worker)?
            .into_iter()
            .find(|m| m.name == self.screen)
            .context("The selected display disconnected.")?;
        let window = if let Some((address, pid)) = &self.client {
            Some(
                windows(worker)?
                    .into_iter()
                    .find(|w| w.address == *address && w.pid == *pid && monitor.visible(w))
                    .context("The selected window is no longer visible on this display.")?,
            )
        } else {
            None
        };
        monitor.geometry(window.as_ref(), region)
    }

    pub fn picture(&self, worker: &Worker, path: &Path) -> Result<()> {
        let mut cmd = Command::new("grim");
        cmd.args(["-t", "png"]);
        if !self.screen.is_empty() {
            cmd.args(["-g", &self.geometry(worker, None)?.0]);
        }
        worker.run(cmd.arg(path), 12, Stop::Kill, None)
    }

    pub fn recorder(
        &self,
        worker: &Worker,
        options: &RecordingOptions,
        path: &Path,
    ) -> Result<Command> {
        let (geometry, rect) = self.geometry(worker, options.region)?;
        options.ink.wayland(self.screen.clone(), rect);
        Ok(recorder_command(
            &self.screen,
            &geometry,
            options.fps,
            options.microphone,
            path,
        ))
    }
}

fn recorder_command(
    screen: &str,
    geometry: &str,
    fps: u32,
    microphone: bool,
    path: &Path,
) -> Command {
    let mut cmd = Command::new("wf-recorder");
    // At 60 fps a busy display can fill wf-recorder's frame queue. Prefer
    // faster encoding there and keep the smaller files at normal frame rates.
    let preset = if fps > 30 {
        "preset=ultrafast"
    } else {
        "preset=superfast"
    };
    cmd.args([
        "-o",
        screen,
        "-g",
        geometry,
        "--no-damage",
        "-r",
        &fps.to_string(),
        "-c",
        "libx264",
        "-x",
        "yuv420p",
        "-p",
        preset,
        "-p",
        "tune=zerolatency",
        "-p",
        "crf=20",
        // Bound high-motion bursts. At 32 Mbit/s plus a one-second buffer,
        // even a minute of continuous motion fits below the 256 MiB limit.
        "-p",
        "maxrate=32000k",
        "-p",
        "bufsize=32000k",
    ]);
    if microphone {
        cmd.args(["--audio-backend=pulse", "--audio=@DEFAULT_SOURCE@"]);
        // wf-recorder waits for its blocking PulseAudio read on SIGINT.
        // Give the stream a latency target, respecting any existing override.
        if env::var_os("PULSE_LATENCY_MSEC").is_none() {
            cmd.env("PULSE_LATENCY_MSEC", "50");
        }
    }
    cmd.args(["-y", "-f"]).arg(path);
    cmd
}

#[cfg(test)]
mod tests;
