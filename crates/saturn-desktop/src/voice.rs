//! The native host alone opens the microphone. Keep at most a minute in RAM.
use base64::{Engine, engine::general_purpose::STANDARD};
use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::sync::{
    Mutex,
    atomic::{AtomicU64, Ordering},
};
use std::thread::{self, JoinHandle};

const MAX: u64 = 60 * 16_000 * 2;
static NEXT: AtomicU64 = AtomicU64::new(1);
static ACTIVE: Mutex<Option<Recording>> = Mutex::new(None);
struct Recording {
    id: u64,
    child: Child,
    _stop_timer: std::sync::mpsc::Sender<()>,
    reader: JoinHandle<std::io::Result<Vec<u8>>>,
}
impl Recording {
    fn halt(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub fn start() -> Result<u64, String> {
    start_command(Command::new("parec").args([
        "--raw",
        "--format=s16le",
        "--channels=1",
        "--rate=16000",
        "--latency-msec=80",
        "--client-name=Saturn",
    ]))
}

fn start_command(command: &mut Command) -> Result<u64, String> {
    let mut slot = ACTIVE.lock().unwrap();
    if slot.is_some() {
        return Err("Dictation already running".into());
    }
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Cannot start parec: {e}"))?;
    let output = child.stdout.take().unwrap();
    let reader = thread::spawn(move || {
        let mut bytes = Vec::new();
        output.take(MAX).read_to_end(&mut bytes)?;
        Ok(bytes)
    });
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let (stop, timer) = std::sync::mpsc::channel();
    *slot = Some(Recording {
        id,
        child,
        reader,
        _stop_timer: stop,
    });
    // A renderer reload must never leave the microphone listening indefinitely.
    thread::spawn(move || {
        use std::sync::mpsc::RecvTimeoutError;
        if timer.recv_timeout(std::time::Duration::from_secs(61)) != Err(RecvTimeoutError::Timeout)
        {
            return;
        }
        if let Some(recording) = ACTIVE.lock().unwrap().as_mut().filter(|r| r.id == id) {
            recording.halt();
        }
        // Give a delayed stop event time to collect the audio, then drop it.
        if timer.recv_timeout(std::time::Duration::from_secs(5)) == Err(RecvTimeoutError::Timeout) {
            let _ = finish(id, true);
        }
    });
    Ok(id)
}

pub fn finish(id: u64, discard: bool) -> Result<String, String> {
    let mut slot = ACTIVE.lock().unwrap();
    if slot.as_ref().is_none_or(|r| r.id != id) {
        return Err("Dictation stopped".into());
    }
    let mut recording = slot.take().unwrap();
    recording.halt();
    drop(slot);
    if discard {
        return Ok(String::new());
    }
    let data = recording
        .reader
        .join()
        .map_err(|_| "Microphone read failed")?
        .map_err(|e| e.to_string())?;
    if data.len() < 3200 {
        return Err("No audio. Check the default microphone and PulseAudio connection.".into());
    }
    Ok(STANDARD.encode(&data[..data.len() & !1]))
}

pub fn shutdown() {
    if let Some(mut recording) = ACTIVE.lock().unwrap().take() {
        recording.halt();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_audio_only_goes_to_its_own_recorder() {
        let start_fake =
            || start_command(Command::new("head").args(["-c", "2000000", "/dev/zero"]));
        let id = start_fake().unwrap();
        assert!(start_fake().is_err());
        assert!(finish(id + 1, false).is_err());
        for _ in 0..200 {
            if ACTIVE
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .reader
                .is_finished()
            {
                break;
            }
            thread::sleep(std::time::Duration::from_millis(10));
        }
        let audio = STANDARD.decode(finish(id, false).unwrap()).unwrap();
        assert_eq!(audio.len(), MAX as usize);
        let id = start_fake().unwrap();
        assert!(finish(id, true).unwrap().is_empty());
        assert!(finish(id, false).is_err());
    }
}
