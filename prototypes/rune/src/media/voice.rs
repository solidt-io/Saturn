//! Dictation captures one local, bounded clip. Read-aloud uses local voices
//! only. Neither operation runs because a transcript happened to arrive.
use super::*;
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use saturn_base::images::encode_b64;
use std::collections::VecDeque;

#[derive(Default)]
pub(super) struct Voice {
    pub prompt: Option<Owner>,
    pub remote: bool,
    pub dictation: Option<Dictation>,
    pub speaking: Option<Speaking>,
    pub movie: Option<Movie>,
    speed: usize,
}

pub(super) struct Dictation {
    pub owner: Owner,
    host: String,
    language: String,
    pub start: Instant,
    pub task: Option<Task<Vec<u8>>>,
    pub stopping: bool,
    token: u64,
}

pub(super) struct Movie {
    pub owner: Owner,
    pub name: String,
    task: Task<()>,
}

const RATES: [u16; 4] = [100, 125, 150, 75];

pub(super) struct Speaking {
    pub owner: Owner,
    pub current: usize,
    pub count: usize,
    parts: VecDeque<String>,
    task: Option<Task<()>>,
}

impl Voice {
    pub fn rate(&self) -> f32 {
        f32::from(RATES[self.speed]) / 100.
    }
}

impl Speaking {
    pub fn paused(&self) -> bool {
        self.task.is_none()
    }
}

pub(super) fn toggle(s: &mut State, tx: &mut Tx) {
    if let Some(record) = &mut s.media.voice.dictation {
        if let Some(task) = &record.task {
            task.stop();
            record.stopping = true;
        }
        return;
    }
    if s.media.voice.prompt.take().is_some() {
        return;
    }
    let Some(owner) = Owner::active(s).filter(|o| o.chat(s)) else {
        s.error = Some("Choose an open chat to dictate.".into());
        return;
    };
    if s.sample {
        s.notice =
            Some("Open a live chat for dictation. The sample never opens the microphone.".into());
        return;
    }
    if s.media.recording.is_some() {
        s.error = Some("Stop the screen recording before dictating.".into());
        return;
    }
    s.media.dismiss();
    s.media.voice.remote = false;
    s.media.voice.prompt = Some(owner);
    tx.request_poll();
}

pub(super) fn start(s: &mut State, tx: &mut Tx) {
    let Some(owner) = s
        .media
        .voice
        .prompt
        .take()
        .filter(|o| o.current(s) && o.chat(s))
    else {
        return;
    };
    if s.sample || s.media.recording.is_some() || s.media.voice.dictation.is_some() {
        return;
    }
    let host = if s.media.voice.remote {
        owner.host.clone()
    } else {
        String::new()
    };
    let language = s.preference("speech_language").to_owned();
    s.media.voice.speaking = None;
    s.media.voice.movie = None;
    s.media.generation += 1;
    s.media.voice.dictation = Some(Dictation {
        owner,
        host,
        language,
        start: Instant::now(),
        task: Some(Task::spawn(s.media.wake.clone(), platform::dictate)),
        stopping: false,
        token: s.media.generation,
    });
    tx.request_poll();
}

fn visible(s: &State, owner: &Owner) -> bool {
    owner.current(s)
        && owner.chat(s)
        && s.page.is_empty()
        && s.root.has_slot(saturn_rune::ui::Slot::Chat)
}

fn dictate(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    if s.media
        .voice
        .prompt
        .as_ref()
        .is_some_and(|o| !visible(s, o))
    {
        s.media.voice.prompt = None;
        return true;
    }
    let Some(state) = &s.media.voice.dictation else {
        return false;
    };
    if !visible(s, &state.owner) {
        s.media.voice.dictation = None;
        s.notice = Some("Dictation discarded after leaving the chat.".into());
        return true;
    }
    let Some(task) = &state.task else {
        return false;
    };
    let Some(result) = task.poll() else {
        tx.wake_at(now + 0.5);
        return clock_tick(&mut s.media.clock, now);
    };
    let samples = match result {
        Ok(b) => b,
        Err(e) => {
            s.media.voice.dictation = None;
            s.error = Some(format!("Dictation · {e:#}"));
            return true;
        }
    };
    let data = encode_b64(&samples);
    let params = json!({"data":data,"language":state.language});
    let token = state.token;
    let host = state.host.clone();
    s.media.voice.dictation.as_mut().unwrap().task = None;
    s.request(&host, "voice.transcribe", params, move |s, result, tx| {
        let Some(current) = &s.media.voice.dictation else {
            return;
        };
        if current.token != token {
            return;
        }
        let active = visible(s, &current.owner);
        s.media.voice.dictation = None;
        if active {
            match result {
                Ok(Value::String(text)) if !text.trim().is_empty() => {
                    crate::chat::insert_dictation(s, text.trim(), tx)
                }
                Ok(_) => s.error = Some("No speech was transcribed.".into()),
                Err(e) => s.error = Some(format!("Transcription · {e}")),
            }
        }
    });
    tx.request_poll();
    true
}

fn prose(markdown: &str) -> VecDeque<String> {
    let mut output = String::new();
    let mut skip = 0usize;
    for event in Parser::new_ext(
        markdown,
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH,
    ) {
        match event {
            Event::Start(Tag::CodeBlock(_) | Tag::Image { .. } | Tag::HtmlBlock) => skip += 1,
            Event::End(TagEnd::CodeBlock | TagEnd::Image | TagEnd::HtmlBlock) => {
                skip = skip.saturating_sub(1)
            }
            _ if skip != 0 => {}
            Event::Text(text) | Event::Code(text) => output.push_str(&text),
            Event::SoftBreak
            | Event::HardBreak
            | Event::Rule
            | Event::End(
                TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::TableCell | TagEnd::Item,
            ) => output.push(' '),
            _ => {}
        }
        if output.len() >= 256 * 1024 {
            break;
        }
    }
    let mut parts = VecDeque::new();
    let mut rest = output.trim();
    while !rest.is_empty() {
        let end = rest.char_indices().nth(220).map_or(rest.len(), |(i, _)| i);
        let mut cut = end;
        if end < rest.len() {
            if let Some((i, c)) = rest[..end].char_indices().rev().find(|&(i, c)| {
                matches!(c, '.' | '?' | '!' | '。' | '؟' | '！' | '？')
                    && rest[i + c.len_utf8()..].starts_with(char::is_whitespace)
            }) {
                cut = i + c.len_utf8();
            } else if let Some(i) = rest[..end].rfind(char::is_whitespace) {
                cut = i;
            }
        }
        parts.push_back(rest[..cut].trim().to_owned());
        rest = rest[cut..].trim_start();
    }
    parts
}

fn next(s: &mut State) {
    let language = s.preference("speech_language").to_owned();
    let rate = RATES[s.media.voice.speed];
    let Some(voice) = &mut s.media.voice.speaking else {
        return;
    };
    let Some(part) = voice.parts.front().cloned() else {
        s.media.voice.speaking = None;
        return;
    };
    voice.task = Some(Task::spawn(s.media.wake.clone(), move |worker| {
        platform::read_aloud(worker, &part, rate, &language)
    }));
}

pub(crate) fn read(s: &mut State, text: &str, tx: &mut Tx) {
    let Some(owner) = Owner::active(s) else {
        return;
    };
    if s.sample {
        s.notice = Some("Open a live chat to use local speech playback.".into());
        return;
    }
    if s.media.voice.dictation.is_some() {
        s.error = Some("Finish dictation before playing speech.".into());
        return;
    }
    let parts = prose(text);
    if parts.is_empty() {
        s.notice = Some("There is no prose in this reply.".into());
        return;
    }
    s.media.voice.movie = None;
    s.media.voice.speaking = Some(Speaking {
        owner,
        count: parts.len(),
        parts,
        task: None,
        current: 1,
    });
    next(s);
    tx.request_poll();
}

pub(super) fn pause(s: &mut State) {
    if let Some(voice) = &mut s.media.voice.speaking
        && voice.task.take().is_none()
    {
        next(s);
    }
}

pub(super) fn speed(s: &mut State) {
    s.media.voice.speed = (s.media.voice.speed + 1) % RATES.len();
    if let Some(voice) = &mut s.media.voice.speaking
        && voice.task.take().is_some()
    {
        next(s);
    }
}

pub(super) fn play(s: &mut State, owner: Owner, item: &Snapshot) {
    if !owner.valid(s) || !can_play(s, &owner, item) {
        return;
    }
    let path = std::path::PathBuf::from(&item.path);
    let name = item.name.clone();
    let id = owner.id.clone();
    s.media.voice.speaking = None;
    s.media.voice.movie = Some(Movie {
        owner,
        name: item.name.clone(),
        task: Task::spawn(s.media.wake.clone(), move |worker| {
            let dir = saturn_tools::snapshots::dir(&saturn_base::paths::paths().state, &id)?;
            anyhow::ensure!(
                dir.join(&name) == path && path.symlink_metadata()?.is_file(),
                "The recording is unavailable on this computer."
            );
            let mut cmd = std::process::Command::new("ffplay");
            cmd.args([
                "-hide_banner",
                "-autoexit",
                "-protocol_whitelist",
                "file",
                "-format_whitelist",
                "mov,matroska,webm",
                "-i",
            ])
            .arg(path);
            worker.run(&mut cmd, 3600, worker::Stop::Kill, None)
        }),
    });
    s.media.sheet = None;
}

pub(super) fn can_play(s: &State, owner: &Owner, item: &Snapshot) -> bool {
    !s.sample
        && owner.host.is_empty()
        && s.commands.trusted
        && item.kind == SnapshotKind::Video
        && saturn_tools::snapshots::kind(&item.name) == Some(SnapshotKind::Video)
        && s.media.player
}

pub(super) fn poll(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    let mut dirty = dictate(s, now, tx);
    if let Some(movie) = &s.media.voice.movie {
        if !movie.owner.valid(s) {
            s.media.voice.movie = None;
            dirty = true;
        } else if let Some(result) = movie.task.poll() {
            if let Err(e) = result {
                s.error = Some(format!("Playback · {e:#}"));
            }
            s.media.voice.movie = None;
            dirty = true;
        }
    }
    if let Some(voice) = &s.media.voice.speaking {
        if !visible(s, &voice.owner) {
            s.media.voice.speaking = None;
            return true;
        }
        if let Some(reply) = voice.task.as_ref().and_then(Task::poll) {
            if let Err(e) = reply {
                s.error = Some(format!("Read aloud · {e:#}"));
                s.media.voice.speaking = None;
            } else {
                let voice = s.media.voice.speaking.as_mut().unwrap();
                voice.parts.pop_front();
                voice.current += 1;
                next(s);
            }
            dirty = true;
        }
    }
    dirty
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn read_aloud_skips_code_blocks_and_image_metadata() {
        let chunks = prose(
            "Læs [dette](https://intranet).\n\n~~~rust\nlet secret = 1;\n~~~\n![secret caption](https://another) Noget mere.",
        );
        let text = chunks.into_iter().collect::<Vec<_>>().join(" ");
        assert!(text.contains("Læs dette.") && text.contains("Noget mere."));
        assert!(!text.contains("https") && !text.contains("secret"));
    }
    #[test]
    fn reads_complete_unicode_characters_in_bounded_phrases() {
        let body = format!("En sætning. {}", "🪐".repeat(501));
        let spans = prose(&body);
        assert_eq!(spans[0], "En sætning.");
        assert!(spans.iter().all(|span| span.chars().count() <= 220));
        assert_eq!(
            spans.into_iter().collect::<String>().chars().count(),
            body.chars().count() - 1
        );
    }
}
