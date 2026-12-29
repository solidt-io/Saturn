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
        let mut size = [self.width, self.height].map(|v| (v as f64 / self.scale).round() as i32);
        if self.transform % 2 != 0 {
            size.swap(0, 1);
        }
        Some([self.x, self.y, size[0], size[1]])
    }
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
        let [mut x, mut y, mut width, mut height] = if let Some((address, pid)) = &self.client {
            let window = windows(worker)?
                .into_iter()
                .find(|w| w.address == *address && w.pid == *pid && monitor.visible(w))
                .context("The selected window is no longer visible on this display.")?;
            [window.at[0], window.at[1], window.size[0], window.size[1]]
        } else {
            monitor.rect().context("Display has no visible pixels")?
        };
        ensure!(width > 0 && height > 0, "Empty capture area.");
        if let Some(region) = region {
            let pixels = |n: u32, span: u32, axis: i32| {
                (n as f64 * axis as f64 / span as f64).round() as i32
            };
            x = x.saturating_add(pixels(region.x, region.screen[0], width));
            y = y.saturating_add(pixels(region.y, region.screen[1], height));
            width = pixels(region.w, region.screen[0], width);
            height = pixels(region.h, region.screen[1], height);
        }
        ensure!(width >= 2 && height >= 2, "Enlarge the selected area");
        Ok((
            format!("{x},{y} {width}x{height}"),
            [x - monitor.x, y - monitor.y, width, height],
        ))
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
        let mut cmd = Command::new("wf-recorder");
        cmd.args([
            "-o",
            &self.screen,
            "-c",
            "libx264",
            "-p",
            "crf=16",
            "-y",
            "--no-damage",
        ]);
        if options.microphone {
            cmd.args(["--audio-backend=pulse", "--audio=@DEFAULT_SOURCE@"]);
        }
        cmd.args(["-g", &geometry, "-r", &options.fps.to_string(), "-f"])
            .arg(path);
        Ok(cmd)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_visible_workspace_on_the_same_rotated_monitor_qualifies() {
        let screen = Monitor {
            id: 1,
            name: "DP-1".into(),
            x: -800,
            y: 0,
            width: 2400,
            height: 1600,
            scale: 2.,
            transform: 1,
            active_workspace: Workspace { id: 2 },
            special_workspace: None,
        };
        let mut window = Window {
            address: "0x11".into(),
            pid: 1,
            title: "One".into(),
            at: [0, 0],
            size: [100, 100],
            monitor: 1,
            workspace: Workspace { id: 1 },
            mapped: true,
            hidden: false,
        };
        assert_eq!(screen.rect(), Some([-800, 0, 800, 1200]));
        assert!(!screen.visible(&window));
        window.workspace.id = 2;
        assert!(screen.visible(&window));
        window.hidden = true;
        assert!(!screen.visible(&window));
    }
}
