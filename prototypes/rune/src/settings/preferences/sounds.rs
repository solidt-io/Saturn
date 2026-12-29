//! Optional local notification cues. No transcripts, remote machines, audio
//! files or shell commands are involved in playback.
use super::*;
use saturn_base::protocol::{SessionKind, SessionStatus};
use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Cue {
    Input,
    Done,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Asking,
    Working,
    Quiet,
    Other,
}

fn phase(s: &State, row: &Session) -> Phase {
    if row.status == SessionStatus::Exited {
        return Phase::Other;
    }
    let (waiting, busy) = crate::sidebar::attention(s, row);
    if waiting {
        Phase::Asking
    } else if busy {
        Phase::Working
    } else if crate::chat::limited(s, &row.id) {
        Phase::Other
    } else {
        Phase::Quiet
    }
}

fn transition(before: Phase, after: Phase, agent: bool) -> Option<Cue> {
    match (before, after) {
        (Phase::Asking, Phase::Asking) => None,
        (_, Phase::Asking) => Some(Cue::Input),
        (Phase::Working, Phase::Quiet) if agent => Some(Cue::Done),
        _ => None,
    }
}

#[derive(Default)]
pub(super) struct Sounds {
    previous: HashMap<String, (i64, Phase)>,
    last: [Option<f64>; 2],
    result: Option<Receiver<Result<(), String>>>,
}

fn choose(s: &mut State, focused: bool, now: f64) -> Option<Cue> {
    let enable = [s.flag("sound_input"), s.flag("sound_done")];
    let mut previous = std::mem::take(&mut s.settings.preferences.sounds.previous);
    if !enable.into_iter().any(|b| b) {
        return None;
    }
    let visible = if focused {
        crate::sidebar::on_screen(s)
    } else {
        Vec::new()
    };
    let mut wanted = None;
    let mut update = HashMap::with_capacity(s.sessions.len());
    for r in &s.sessions {
        if r.archived
            || !s
                .machines
                .iter()
                .any(|m| m.key == s.machine(&r.id) && m.online)
        {
            continue;
        }
        let current = phase(s, r);
        let last = previous.remove(&r.id);
        update.insert(r.id.clone(), (r.created_at, current));
        if let Some((created, before)) = last
            && created == r.created_at
            && !visible.contains(&r.id)
            && let Some(cue) = transition(before, current, r.kind == SessionKind::Agent)
            && enable[cue as usize]
            && (cue == Cue::Input || wanted.is_none())
        {
            wanted = Some(cue);
        }
    }
    let sounds = &mut s.settings.preferences.sounds;
    sounds.previous = update;
    let cue = wanted?;
    let last = &mut sounds.last[cue as usize];
    if last.is_some_and(|time| now - time < 1.5) {
        return None;
    }
    *last = Some(now);
    Some(cue)
}

pub(super) fn tick(s: &mut State, focused: bool, tx: &mut Tx) -> bool {
    let mut dirty = false;
    if let Some(reply) = &s.settings.preferences.sounds.result {
        match reply.try_recv() {
            Err(TryRecvError::Empty) => {}
            result => {
                if let Ok(Err(message)) = result {
                    s.notice = Some(message);
                    dirty = true;
                }
                s.settings.preferences.sounds.result = None;
            }
        }
    }
    if let Some(cue) = choose(s, focused, tx.clock()) {
        play(s, cue, false);
    }
    dirty
}

pub(super) fn play(s: &mut State, cue: Cue, preview: bool) {
    if s.settings.preferences.sounds.result.is_some() {
        return;
    }
    let Some(wake) = s.settings.layout_wake.clone() else {
        return;
    };
    let (result, receive) = mpsc::channel();
    let worker = std::thread::Builder::new()
        .name("saturn-sound".into())
        .spawn(move || {
            let ok = playback(cue);
            let _ = result.send(if ok || !preview {
                Ok(())
            } else {
                Err("No sound output. Check your audio device and install paplay or ffplay.".into())
            });
            wake();
        });
    if worker.is_ok() {
        s.settings.preferences.sounds.result = Some(receive);
    } else if preview {
        s.notice = Some("The audio worker could not start.".into());
    }
}

fn playback(cue: Cue) -> bool {
    // paplay reads the WAV stream from stdin when no filename is passed.
    // A literal "-" is treated as the name of a local file.
    let mut child = match Command::new("paplay")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(child) => child,
        Err(_) => {
            let Ok(child) = Command::new("ffplay")
                .args(["-nodisp", "-autoexit", "-loglevel", "error", "-i", "pipe:0"])
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
            else {
                return false;
            };
            child
        }
    };
    let bytes = wave(cue);
    let Some(mut input) = child.stdin.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return false;
    };
    let writer = std::thread::spawn(move || input.write_all(&bytes));
    let end = Instant::now() + Duration::from_secs(3);
    let ok = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(25)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
        }
    };
    writer.join().is_ok_and(|r| r.is_ok()) && ok
}

// Synthesize brief UI sounds locally. A double knock asks for attention,
// a softer chime signals a finished turn.
fn wave(cue: Cue) -> Vec<u8> {
    let rate = 16000_u32;
    let count = rate / 2;
    let mut out = Vec::with_capacity(44 + count as usize * 2);
    out.extend(b"RIFF");
    out.extend((36 + count * 2).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16_u32.to_le_bytes());
    out.extend([1, 0, 1, 0]);
    out.extend(rate.to_le_bytes());
    out.extend((rate * 2).to_le_bytes());
    out.extend([2, 0, 16, 0]);
    out.extend(b"data");
    out.extend((count * 2).to_le_bytes());
    for i in 0..count {
        let t = i as f32 / rate as f32;
        let phase = |hz: f32, t: f32| (std::f32::consts::TAU * hz * t).sin();
        let envelope = |time: f32, decay: f32| (time * 80.).min(1.) * (-time * decay).exp();
        let value = match cue {
            Cue::Input => {
                let knock = if t < 0.17 { t } else { t - 0.17 };
                phase(988., knock).asin() * envelope(knock, 32.)
            }
            Cue::Done => (phase(630., t) + phase(940., t) * 0.45) * envelope(t, 14.),
        };
        out.extend(((value * 5200.) as i16).to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_new_question_or_a_quiet_agent_transition_produces_a_cue() {
        use Phase::*;
        assert_eq!(transition(Working, Asking, true), Some(Cue::Input));
        assert_eq!(transition(Asking, Asking, true), None);
        assert_eq!(transition(Working, Quiet, true), Some(Cue::Done));
        assert_eq!(transition(Working, Quiet, false), None);
        assert_eq!(transition(Working, Other, true), None);
        assert_eq!(transition(Quiet, Quiet, true), None);
        let bytes = wave(Cue::Input);
        assert_eq!(&bytes[..4], b"RIFF");
        assert_eq!(bytes.len(), 16044);
        assert_ne!(bytes, wave(Cue::Done));
    }
}
