//! Rust X11 capture for desktops whose FFmpeg omits x11grab. The encoder
//! sees raw pixels from the selected drawable only, never a display address.
use super::*;
use std::os::unix::fs::FileExt;
use x11rb::{
    connection::Connection,
    protocol::{
        shm::{ConnectionExt as _, SegWrapper},
        xproto::{AtomEnum, ConnectionExt, ImageFormat as XFormat, ImageOrder, MapState},
    },
    rust_connection::RustConnection,
};

#[derive(Clone, Debug)]
pub(super) struct Target {
    display: String,
    drawable: u32,
    pid: Option<u32>,
    pub encoder: bool,
    sync_limit: bool,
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

pub(super) fn sources(display: String, worker: &Worker) -> Result<Vec<Source>> {
    let (conn, index) = RustConnection::connect(Some(&display))?;
    let root = conn.setup().roots[index].root;
    // Probe once for the picker, before Start. A help subprocess during
    // startup would delay the first frame and could consume an early Stop.
    let encoder = available("ffmpeg");
    let sync_limit = encoder
        && worker
            .list(Command::new("ffmpeg").args(["-hide_banner", "-h", "long"]))
            .is_ok_and(|options| supports_sync_limit(&options));
    let desktop = Target {
        display,
        drawable: root,
        pid: None,
        encoder,
        sync_limit,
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

/// One MIT-SHM segment per recording. Wait for the server to finish writing
/// before copying into the encoder's owned buffer, without an unsafe mapping.
struct SharedFrame<'a> {
    segment: SegWrapper<&'a RustConnection>,
    file: File,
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

    fn shared_frame(&self) -> Result<SharedFrame<'_>> {
        let conn = &self.connection;
        let version = conn.shm_query_version()?.reply()?;
        ensure!(
            (version.major_version, version.minor_version) >= (1, 2),
            "X11 shared memory requires MIT-SHM 1.2"
        );
        let id = conn.generate_id()?;
        let len = self.region.w * self.region.h * 4;
        let reply = conn.shm_create_segment(id, len, false)?.reply()?;
        Ok(SharedFrame {
            segment: SegWrapper::for_seg(conn, id),
            file: File::from(reply.shm_fd),
        })
    }

    fn frame(&self, shared: Option<&SharedFrame<'_>>, mut output: Vec<u8>) -> Result<Vec<u8>> {
        let r = self.region;
        let len = r.w as usize * r.h as usize * 4;
        if let Some(shared) = shared {
            let reply = self
                .connection
                .shm_get_image(
                    self.id,
                    r.x as i16,
                    r.y as i16,
                    r.w as u16,
                    r.h as u16,
                    u32::MAX,
                    XFormat::Z_PIXMAP.into(),
                    shared.segment.seg(),
                    0,
                )?
                .reply()
                .context("The window can no longer be captured.")?;
            ensure!(reply.size as usize == len, "Unexpected X11 frame length");
            if output.len() != len {
                output = vec![0; len];
            }
            shared.file.read_exact_at(&mut output, 0)?;
            return Ok(output);
        }
        // GetImage transfers an owned reply buffer from x11rb.
        drop(output);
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
        ensure!(output.len() == len, "Unexpected X11 frame length");
        Ok(output)
    }
}

// Above the pixel rate of 4K at 30 fps, x264's veryfast preset can stall
// the raw video pipe. Keep its smaller files for ordinary screens and crops.
fn preset(region: Region, fps: u32) -> &'static str {
    if u64::from(region.w) * u64::from(region.h) * u64::from(fps) > 3840 * 2160 * 30 {
        "superfast"
    } else {
        "veryfast"
    }
}

fn supports_sync_limit(options: &str) -> bool {
    options
        .lines()
        .any(|line| line.split_whitespace().next() == Some("-shortest_buf_duration"))
}

fn microphone_output(cmd: &mut Command, sync_limit: bool) {
    // Pulse may report irregular delivery times even for continuous audio.
    // Timestamp the decoded samples consecutively before encoding AAC.
    cmd.args(["-af", "asetpts=N/SR/TB", "-shortest"]);
    // Recent FFmpeg defaults to ten seconds of uncompressed frames while
    // waiting for sound. At 4K60 this can queue over 7 GiB before encoding.
    // Older builds without this queue also lack its command-line option.
    if sync_limit {
        cmd.args(["-shortest_buf_duration", "0.2"]);
    }
}

impl Target {
    pub fn picture(&self) -> Result<RgbaImage> {
        let surface = Surface::open(self, None)?;
        let mut bytes = surface.frame(None, Vec::new())?;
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
        // Remote and older X servers may only support ordinary GetImage.
        let shared = surface.shared_frame().ok();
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
            microphone_output(&mut cmd, self.sync_limit);
        }
        // The video stream uses wall-clock timestamps. Avoid filling a
        // lookahead queue before the first keyframe, which can stall the
        // first second of the recording even at a high average frame rate.
        cmd.args(["-x264-params", "rc-lookahead=0:bframes=0"]);
        encoder(
            &mut cmd,
            seconds,
            microphone,
            None,
            path,
            preset(surface.region, fps),
        );
        let file = File::create(path)?;
        worker.stream(cmd, seconds, fps, &file, VIDEO_LIMIT, |buffer| {
            let mut frame = RgbaImage::from_raw(
                surface.region.w,
                surface.region.h,
                surface.frame(shared.as_ref(), buffer)?,
            )
            .context("Invalid screen pixels")?;
            ink.composite(&mut frame);
            Ok(frame.into_raw())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn microphone_output_bounds_the_sync_queue_on_supported_encoders() {
        let options = "-shortest  end with first stream\n-shortest_buf_duration  max buffering";
        for (help, supported) in [(options, true), ("-shortest  stop early", false)] {
            let mut command = Command::new("ffmpeg");
            microphone_output(&mut command, supports_sync_limit(help));
            let args = command.get_args().collect::<Vec<_>>();
            assert_eq!(args[0], "-af");
            assert_eq!(args[1], "asetpts=N/SR/TB");
            assert_eq!(args[2], "-shortest");
            if supported {
                assert_eq!(args[3], "-shortest_buf_duration");
                assert_eq!(args[4], "0.2");
            } else {
                assert_eq!(args.len(), 3);
            }
        }
    }

    #[test]
    fn encoder_speed_depends_on_captured_pixels_per_second() {
        let full = Region {
            x: 0,
            y: 0,
            w: 3840,
            h: 2160,
            screen: [3840, 2160],
        };
        assert_eq!(preset(full, 30), "veryfast");
        assert_eq!(preset(full, 60), "superfast");
        let crop = Region {
            w: 2560,
            h: 1440,
            ..full
        };
        assert_eq!(preset(crop, 60), "veryfast");
    }
}
