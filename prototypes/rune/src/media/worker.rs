//! Window-owned jobs. Dropping the owner joins the worker after asking it to
//! reap the child, including when a renderer closes with a recorder running.
use anyhow::{Context, Result, bail, ensure};
use rune_ui::Waker;
use std::{
    fs::File,
    io::{Read, Seek, Write},
    process::{Child, Command, ExitStatus, Stdio},
    sync::mpsc::{self, Receiver, Sender, TryRecvError},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

enum Control {
    Stop,
    Cancel,
}

pub(super) struct Task<T> {
    signal: Sender<Control>,
    output: Receiver<Result<T>>,
    thread: Option<JoinHandle<()>>,
}

impl<T: Send + 'static> Task<T> {
    pub fn spawn(
        wake: Option<Waker>,
        job: impl FnOnce(&Worker) -> Result<T> + Send + 'static,
    ) -> Self {
        let (signal, commands) = mpsc::channel();
        let (sender, output) = mpsc::channel();
        let thread = thread::spawn(move || {
            let _ = sender.send(job(&Worker { commands }));
            if let Some(wake) = wake {
                wake();
            }
        });
        Self {
            signal,
            output,
            thread: Some(thread),
        }
    }

    pub fn stop(&self) {
        let _ = self.signal.send(Control::Stop);
    }

    pub fn poll(&self) -> Option<Result<T>> {
        match self.output.try_recv() {
            Ok(reply) => Some(reply),
            Err(TryRecvError::Disconnected) => Some(Err(anyhow::anyhow!("Media worker closed"))),
            Err(TryRecvError::Empty) => None,
        }
    }
}

impl<T> Drop for Task<T> {
    fn drop(&mut self) {
        let _ = self.signal.send(Control::Cancel);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// All processes get a deadline, regardless of UI state. Only the encoder
/// may receive control input, e.g. FFmpeg needs 'q' to finish its file.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Stop {
    Kill,
    Quit,
    #[cfg(unix)]
    Interrupt,
}

pub(super) struct Worker {
    commands: Receiver<Control>,
}

struct Running(Child);
impl Drop for Running {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_none() {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

impl Worker {
    pub fn cancelled(&self) -> bool {
        !matches!(self.commands.try_recv(), Err(TryRecvError::Empty))
    }

    fn wait(
        &self,
        command: &mut Command,
        seconds: u64,
        mode: Stop,
        limit: Option<(&File, u64)>,
    ) -> Result<Option<ExitStatus>> {
        let name = command.get_program().to_string_lossy().to_string();
        let mut child = Running(
            command
                .spawn()
                .with_context(|| format!("Cannot start {name}"))?,
        );
        let mut end = Instant::now() + Duration::from_secs(seconds);
        let mut stopping = false;
        loop {
            if let Some(status) = child.0.try_wait()? {
                return Ok(Some(status));
            }
            let near_limit = if let Some((file, max)) = limit {
                let bytes = file.metadata()?.len();
                ensure!(bytes <= max, "{name} produced too much data");
                // Like the streaming encoder, leave room for buffered frames
                // and the MP4 trailer. Continue enforcing the hard cap until
                // the recorder exits, including while it is finalizing.
                const RESERVE: u64 = 4 << 20;
                !stopping && mode != Stop::Kill && max > RESERVE && bytes >= max - RESERVE
            } else {
                false
            };
            let wait = if near_limit {
                Duration::ZERO
            } else {
                Duration::from_millis(32)
            };
            let stop = match self.commands.recv_timeout(wait) {
                Ok(Control::Stop) => !stopping || Instant::now() >= end,
                Ok(Control::Cancel) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                    bail!("Cancelled")
                }
                Err(mpsc::RecvTimeoutError::Timeout) => near_limit || Instant::now() >= end,
            };
            if !stop {
                continue;
            }
            ensure!(!stopping, "{name} did not finish in time");
            match mode {
                Stop::Kill => return Ok(None),
                Stop::Quit => {
                    if let Some(mut input) = child.0.stdin.take() {
                        let _ = input.write_all(b"q\n");
                    }
                }
                #[cfg(unix)]
                Stop::Interrupt => {
                    use rustix::process::{Pid, Signal, kill_process};
                    let pid = Pid::from_raw(child.0.id() as i32).context("Invalid recorder PID")?;
                    let _ = kill_process(pid, Signal::INT);
                }
            }
            stopping = true;
            end = Instant::now() + Duration::from_secs(5);
        }
    }

    /// Keep subprocess output bounded and off the UI thread. Redirect to an
    /// unnamed file so a child cannot block on a full pipe.
    fn output(&self, command: &mut Command, seconds: u64, diagnostic: bool) -> Result<String> {
        const MAX: u64 = 2 << 20;
        let mut data = tempfile::tempfile()?;
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if diagnostic {
            command.stderr(data.try_clone()?);
        } else {
            command.stdout(data.try_clone()?);
        }
        let status = self
            .wait(command, seconds, Stop::Kill, Some((&data, MAX)))?
            .context("The capture helper timed out")?;
        ensure!(
            status.success() || diagnostic,
            "The capture helper returned {status}. Check permission and target availability."
        );
        let mut bytes = vec![];
        data.rewind()?;
        data.take(MAX + 1).read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 <= MAX,
            "Capture helper returned too much data"
        );
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    pub fn list(&self, command: &mut Command) -> Result<String> {
        self.output(command, 5, false)
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    pub fn devices(&self, command: &mut Command) -> Result<String> {
        // FFmpeg deliberately returns an error when listing input devices.
        self.output(command, 12, true)
    }

    pub fn run(
        &self,
        cmd: &mut Command,
        seconds: u64,
        mode: Stop,
        max_file: Option<(&File, u64)>,
    ) -> Result<()> {
        cmd.stdin(if mode == Stop::Quit {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::null())
        .stderr(Stdio::null());
        let Some(status) = self.wait(cmd, seconds, mode, max_file)? else {
            bail!("The capture operation timed out")
        };
        ensure!(
            status.success(),
            "{} exited with {status}. Check permissions, input devices and codec support.",
            cmd.get_program().to_string_lossy()
        );
        Ok(())
    }

    /// Feed an encoder with bounded backpressure. Capture stays responsive
    /// to stop or discard even if the encoder stops reading.
    #[cfg(target_os = "linux")]
    pub fn stream(
        &self,
        mut cmd: Command,
        seconds: u64,
        fps: u32,
        file: &File,
        limit: u64,
        mut frame: impl FnMut(Vec<u8>) -> Result<Vec<u8>>,
    ) -> Result<()> {
        use std::os::{fd::OwnedFd, unix::net::UnixStream};
        // An anonymous local stream keeps FFmpeg's stdin interface, but
        // handles large raw frames with fewer wakeups than a small pipe.
        let (reader, mut input) = UnixStream::pair()?;
        let mut child = Running(
            cmd.stdin(Stdio::from(OwnedFd::from(reader)))
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .context("Cannot start the video encoder")?,
        );
        // Only the child should hold the read end. Otherwise an early
        // encoder exit can leave the writer blocked on a full socket.
        drop(cmd);
        // Each token owns one frame. At 4K a BGRA frame is 32 MiB. Reuse
        // the capture, pending and writer buffers instead of allocating up
        // to 2 GiB per second. Allow a short grace period for the writer
        // before skipping a tick, without waiting a whole frame to stop.
        const BUFFERS: usize = 3;
        let (sender, frames) = mpsc::sync_channel::<Vec<u8>>(BUFFERS);
        let (recycle, buffers) = mpsc::sync_channel(BUFFERS);
        for _ in 0..BUFFERS {
            recycle.send(Vec::new())?;
        }
        let writer = thread::spawn(move || {
            for pixels in frames {
                if input.write_all(&pixels).is_err() || recycle.send(pixels).is_err() {
                    break;
                }
            }
        });
        let start = Instant::now();
        let step = Duration::from_secs_f64(1. / f64::from(fps));
        let grace = (step / 3).min(Duration::from_millis(5));
        let mut next = start;
        loop {
            let time = Instant::now();
            if time.duration_since(start) >= Duration::from_secs(seconds)
                || file.metadata()?.len() >= limit - (4 << 20)
            {
                break;
            }
            if let Some(status) = child.0.try_wait()? {
                ensure!(
                    status.success(),
                    "The encoder stopped unexpectedly. Check FFmpeg and microphone support."
                );
                break;
            }
            if time >= next {
                next = (next + step).max(time);
                match buffers.recv_timeout(grace) {
                    Ok(buffer) => {
                        if sender.send(frame(buffer)?).is_err() {
                            break;
                        }
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
            match self
                .commands
                .recv_timeout(next.saturating_duration_since(Instant::now()))
            {
                Ok(Control::Stop) => break,
                Ok(Control::Cancel) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                    bail!("Cancelled")
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
        drop(sender);
        let until = Instant::now() + Duration::from_secs(8);
        loop {
            if let Some(status) = child.0.try_wait()? {
                ensure!(status.success(), "FFmpeg could not finish this recording.");
                break;
            }
            ensure!(Instant::now() < until, "Timed out finalizing the recording");
            if let Ok(Control::Cancel) = self.commands.recv_timeout(Duration::from_millis(32)) {
                bail!("Cancelled");
            }
        }
        let _ = writer.join();
        Ok(())
    }

    pub fn speech(&self, cmd: &mut Command, text: &str) -> Result<()> {
        // Never put chat content in argv or interpolate it into a script.
        let mut input = tempfile::tempfile()?;
        input.write_all(text.as_bytes())?;
        input.rewind()?;
        cmd.stdin(input).stdout(Stdio::null()).stderr(Stdio::null());
        let status = self
            .wait(cmd, 120, Stop::Kill, None)?
            .context("Speech synthesis timed out")?;
        ensure!(
            status.success(),
            "The local voice could not read this reply"
        );
        Ok(())
    }

    pub fn microphone(&self, cmd: &mut Command) -> Result<Vec<u8>> {
        const MAX: u64 = 60 * 16_000 * 2;
        // PCM stays in memory. A bounded reader drains stdout while the UI
        // is responsive, and the worker enforces its own hard stop.
        let mut child = Running(
            cmd.stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .context("Cannot start the microphone helper")?,
        );
        let stream = child.0.stdout.take().context("No microphone output")?;
        let reader = thread::spawn(move || {
            let mut data = Vec::new();
            stream.take(MAX).read_to_end(&mut data).map(|_| data)
        });
        let start = Instant::now();
        let mut failure = false;
        while start.elapsed() < Duration::from_secs(60) && !reader.is_finished() {
            if let Some(status) = child.0.try_wait()? {
                failure = !status.success();
                break;
            }
            if self
                .commands
                .recv_timeout(Duration::from_millis(32))
                .is_ok()
            {
                break;
            }
        }
        drop(child);
        let mut data = reader
            .join()
            .map_err(|_| anyhow::anyhow!("Microphone reader failed"))??;
        ensure!(
            !failure || data.len() as u64 == MAX,
            "Cannot record from the microphone. Check its permissions."
        );
        data.truncate(data.len() & !1);
        ensure!(
            data.len() >= 3200,
            "No audio recorded. Check the microphone and try again."
        );
        Ok(data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[cfg(unix)]
    fn recorder_gets_one_interrupt_with_space_to_finish_the_file() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let limit = super::super::platform::VIDEO_LIMIT;
        let threshold = limit - (4 << 20);
        file.as_file().set_len(threshold - 1).unwrap();
        let path = file.path().to_owned();
        let task = Task::spawn(None, move |worker| {
            let out = File::open(&path)?;
            let mut recorder = Command::new("sh");
            recorder
                .args([
                    "-c",
                    r#"
                trap 'printf x >> "$1"; exit 0' INT
                printf x >> "$1"
                while :; do sleep 0.05; done
            "#,
                    "recorder",
                ])
                .arg(path);
            worker.run(&mut recorder, 30, Stop::Interrupt, Some((&out, limit)))
        });
        task.output
            .recv_timeout(Duration::from_secs(3))
            .unwrap()
            .unwrap();
        assert_eq!(file.as_file().metadata().unwrap().len(), threshold + 1);
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn blocked_encoder_bounds_frames_and_still_allows_discard() {
        let (captured, rx) = mpsc::channel();
        let task = Task::spawn(None, move |worker| {
            let file = tempfile::tempfile()?;
            let mut stalled = Command::new("sleep");
            stalled.arg("30");
            worker.stream(stalled, 30, 60, &file, 256 << 20, |mut pixels| {
                pixels.resize(4 << 20, 1);
                captured.send(())?;
                Ok(pixels)
            })
        });
        for _ in 0..3 {
            rx.recv_timeout(Duration::from_secs(3)).unwrap();
        }
        // The helper never reads stdin. No fourth buffer should appear.
        assert_eq!(
            rx.recv_timeout(Duration::from_millis(100)),
            Err(mpsc::RecvTimeoutError::Timeout)
        );
        let now = Instant::now();
        drop(task);
        assert!(now.elapsed() < Duration::from_secs(3));
    }

    #[test]
    #[cfg(unix)]
    fn cancelling_a_worker_reaps_its_subprocess() {
        let (signal, ready) = mpsc::channel();
        let task = Task::spawn(None, move |worker| {
            signal.send(()).unwrap();
            worker.run(Command::new("sleep").arg("120"), 60, Stop::Kill, None)
        });
        ready.recv_timeout(Duration::from_secs(2)).unwrap();
        let now = Instant::now();
        drop(task);
        assert!(now.elapsed() < Duration::from_secs(3));
    }

    #[test]
    #[cfg(unix)]
    fn only_a_minute_of_raw_samples_can_be_sent() {
        let task = Task::spawn(None, |worker| {
            worker.microphone(Command::new("head").args(["-c", "2000000", "/dev/zero"]))
        });
        let result = task
            .output
            .recv_timeout(Duration::from_secs(3))
            .unwrap()
            .unwrap();
        assert_eq!(result.len(), 1_920_000);
    }
}
