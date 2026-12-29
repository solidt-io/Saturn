//! Rust X11 capture for desktops whose FFmpeg omits x11grab. The encoder
//! sees raw pixels from the selected drawable only, never a display address.
use super::*;
use x11rb::{
    connection::Connection,
    protocol::xproto::{AtomEnum, ConnectionExt, ImageFormat as XFormat, ImageOrder, MapState},
    rust_connection::RustConnection,
};

#[derive(Clone, Debug)]
pub(super) struct Target {
    display: String,
    drawable: u32,
    pid: Option<u32>,
    pub encoder: bool,
}

fn name(conn: &RustConnection, window: u32, utf8: u32) -> Option<String> {
    for atom in [utf8, AtomEnum::WM_NAME.into()] {
        let text = conn
            .get_property(false, window, atom, AtomEnum::ANY, 0, 256)
            .ok()?
            .reply()
            .ok()?
            .value;
        let label = String::from_utf8_lossy(&text)
            .chars()
            .filter(|c| !c.is_control())
            .take(100)
            .collect::<String>();
        if !label.trim().is_empty() {
            return Some(label);
        }
    }
    None
}

fn pid(conn: &RustConnection, window: u32, pid_atom: u32) -> Option<u32> {
    conn.get_property(false, window, pid_atom, AtomEnum::CARDINAL, 0, 1)
        .ok()?
        .reply()
        .ok()?
        .value32()?
        .next()
}

pub(super) fn sources(display: String) -> Result<Vec<Source>> {
    let (conn, index) = RustConnection::connect(Some(&display))?;
    let root = conn.setup().roots[index].root;
    let desktop = Target {
        display,
        drawable: root,
        pid: None,
        encoder: available("ffmpeg"),
    };
    let mut list = vec![Source {
        title: "Entire X11 display".into(),
        input: Input::X11(desktop.clone()),
    }];
    let stacking = conn
        .intern_atom(false, b"_NET_CLIENT_LIST_STACKING")?
        .reply()?
        .atom;
    let utf8 = conn.intern_atom(false, b"_NET_WM_NAME")?.reply()?.atom;
    let pid_atom = conn.intern_atom(false, b"_NET_WM_PID")?.reply()?.atom;
    let clients = conn
        .get_property(false, root, stacking, AtomEnum::WINDOW, 0, 512)?
        .reply()?;
    let mut windows = clients
        .value32()
        .map(|rows| rows.collect::<Vec<_>>())
        .unwrap_or_default();
    if windows.is_empty() {
        windows = conn.query_tree(root)?.reply()?.children;
    }
    for drawable in windows.into_iter().rev().take(256) {
        let Ok(props) = conn.get_window_attributes(drawable)?.reply() else {
            continue;
        };
        if props.map_state != MapState::VIEWABLE || props.override_redirect {
            continue;
        }
        let Some(title) = name(&conn, drawable, utf8) else {
            continue;
        };
        let target = Target {
            drawable,
            pid: pid(&conn, drawable, pid_atom),
            ..desktop.clone()
        };
        list.push(Source {
            title: format!("Window · {title}"),
            input: Input::X11(target),
        });
    }
    Ok(list)
}

struct Surface {
    connection: RustConnection,
    id: u32,
    region: Region,
}

impl Surface {
    fn open(target: &Target, region: Option<Region>) -> Result<Self> {
        let (connection, index) = RustConnection::connect(Some(&target.display))?;
        let root = &connection.setup().roots[index];
        let id = target.drawable;
        if let Some(expected) = target.pid {
            let atom = connection.intern_atom(false, b"_NET_WM_PID")?.reply()?.atom;
            ensure!(
                pid(&connection, id, atom) == Some(expected),
                "The selected window changed. Refresh capture sources."
            );
        }
        let props = connection.get_window_attributes(id)?.reply()?;
        ensure!(
            props.map_state == MapState::VIEWABLE,
            "The selected window is hidden."
        );
        let size = connection.get_geometry(id)?.reply()?;
        let visual = root
            .allowed_depths
            .iter()
            .flat_map(|depth| &depth.visuals)
            .find(|v| v.visual_id == props.visual)
            .context("Unsupported X11 visual")?;
        ensure!(
            connection.setup().image_byte_order == ImageOrder::LSB_FIRST
                && connection
                    .setup()
                    .pixmap_formats
                    .iter()
                    .any(|f| f.depth == size.depth && f.bits_per_pixel == 32)
                && (visual.red_mask, visual.green_mask, visual.blue_mask)
                    == (0xff0000, 0xff00, 0xff),
            "This X11 pixel format is unsupported. Try the desktop portal."
        );
        let [w, h] = [u32::from(size.width), u32::from(size.height)];
        let region = region.unwrap_or(Region {
            x: 0,
            y: 0,
            w,
            h,
            screen: [w, h],
        });
        ensure!(
            region.screen == [w, h] && region.x + region.w <= w && region.y + region.h <= h,
            "The selected window changed size. Select an area again."
        );
        ensure!(
            w <= 8192 && h <= 8192 && u64::from(region.w) * u64::from(region.h) <= 24 << 20,
            "Choose a smaller window."
        );
        Ok(Self {
            connection,
            id,
            region,
        })
    }

    fn frame(&self) -> Result<Vec<u8>> {
        let r = self.region;
        let output = self
            .connection
            .get_image(
                XFormat::Z_PIXMAP,
                self.id,
                r.x as i16,
                r.y as i16,
                r.w as u16,
                r.h as u16,
                u32::MAX,
            )?
            .reply()
            .context("The window can no longer be captured.")?
            .data;
        ensure!(
            output.len() == r.w as usize * r.h as usize * 4,
            "Unexpected X11 frame length"
        );
        Ok(output)
    }
}

impl Target {
    pub fn picture(&self) -> Result<RgbaImage> {
        let surface = Surface::open(self, None)?;
        let mut bytes = surface.frame()?;
        for pixel in bytes.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
            pixel[3] = 255;
        }
        RgbaImage::from_raw(surface.region.w, surface.region.h, bytes)
            .context("Invalid screen pixels")
    }

    pub fn record(&self, worker: &Worker, options: &RecordingOptions, path: &Path) -> Result<()> {
        let RecordingOptions {
            region,
            fps,
            microphone,
            seconds,
            ..
        } = *options;
        let ink = options.ink.clone();
        let surface = Surface::open(self, region)?;
        let mut cmd = Command::new("ffmpeg");
        cmd.args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "rawvideo",
            "-pixel_format",
            "bgra",
            "-video_size",
            &format!("{}x{}", surface.region.w, surface.region.h),
            "-use_wallclock_as_timestamps",
            "1",
            "-framerate",
            &fps.to_string(),
            "-i",
            "pipe:0",
        ]);
        if microphone {
            audio_input(worker, &mut cmd)?;
            cmd.arg("-shortest");
        }
        encoder(&mut cmd, seconds, microphone, None, path);
        let file = File::create(path)?;
        worker.stream(cmd, seconds, fps, &file, VIDEO_LIMIT, move || {
            let mut frame =
                RgbaImage::from_raw(surface.region.w, surface.region.h, surface.frame()?)
                    .context("Invalid screen pixels")?;
            ink.composite(&mut frame);
            Ok(frame.into_raw())
        })
    }
}
