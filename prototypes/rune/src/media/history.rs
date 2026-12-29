//! Session media stays on the owning daemon. The project selector only
//! enumerates known threads and only lists the selected thread on demand.
use super::*;
use anyhow::{Context, Result, ensure};
use saturn_base::images::encode_b64;
use std::io::{Read, Seek, SeekFrom};
use std::sync::Arc;

const CHUNK: u64 = 3 << 20;
const RETRY_FOR: u64 = 15 * 60;

// Keep only sampling metadata, never a second video. Restrict its lifetime
// to this window and its exact daemon/project/thread/file.
pub(super) struct Clip {
    owner: Owner,
    name: String,
    language: String,
    marks: Vec<u32>,
    pub unconfirmed: Option<String>,
    pub audio_issue: Option<platform::AudioIssue>,
}

pub(super) fn clip<'a>(s: &'a State, owner: &Owner, name: &str) -> Option<&'a Clip> {
    s.media
        .clips
        .iter()
        .find(|c| &c.owner == owner && c.name == name)
}

fn remember(s: &mut State, clip: Clip) {
    let clips = &mut s.media.clips;
    clips.retain(|c| c.owner != clip.owner || c.name != clip.name);
    clips.push_front(clip);
    clips.truncate(64);
}

pub(super) struct History {
    pub owner: Owner,
    pub loading: bool,
    pub rows: Vec<Snapshot>,
    pub error: Option<String>,
    token: u64,
}

pub(super) fn load(s: &mut State, owner: Owner, tx: &mut Tx) {
    if !owner.in_project(s) || s.sample {
        return;
    }
    s.media.generation += 1;
    let token = s.media.generation;
    let rows = s
        .media
        .history
        .take()
        .filter(|h| h.owner == owner)
        .map(|h| h.rows)
        .unwrap_or_default();
    s.media.history = Some(History {
        owner: owner.clone(),
        loading: true,
        rows,
        error: None,
        token,
    });
    s.request(
        &owner.host.clone(),
        "snapshots.list",
        json!({"session":owner.id}),
        move |s, r, _| {
            if !owner.in_project(s) {
                return;
            }
            let Some(history) = s
                .media
                .history
                .as_mut()
                .filter(|h| h.token == token && h.owner == owner)
            else {
                return;
            };
            history.loading = false;
            match r
                .and_then(|v| serde_json::from_value::<Vec<Snapshot>>(v).map_err(|e| e.to_string()))
            {
                Ok(mut rows) => {
                    rows.retain(|row| saturn_tools::snapshots::kind(&row.name) == Some(row.kind));
                    rows.sort_by_key(|row| std::cmp::Reverse(row.at));
                    s.media
                        .clips
                        .retain(|c| c.owner != owner || rows.iter().any(|r| r.name == c.name));
                    history.rows = rows;
                }
                Err(error) => history.error = Some(error),
            }
        },
    );
    tx.request_poll();
}

pub(super) fn refresh(s: &mut State, owner: &Owner, tx: &mut Tx) {
    if s.media.history.as_ref().is_some_and(|h| h.owner == *owner) && s.media.panel.is_some() {
        load(s, owner.clone(), tx);
    }
}

pub(super) fn read(s: &mut State, owner: Owner, item: &Snapshot, tx: &mut Tx) {
    if !owner.in_project(s)
        || s.sample
        || s.media.work.is_some()
        || item.kind != SnapshotKind::Image
    {
        return;
    }
    let Some(destination) = Owner::active(s) else {
        return;
    };
    let name = item.name.clone();
    s.media.generation += 1;
    let token = s.media.generation;
    s.media.reading = Some(token);
    s.request(
        &owner.host.clone(),
        "snapshots.read",
        json!({"session":owner.id,"name":name}),
        move |s, r, tx| {
            if s.media.reading != Some(token) {
                return;
            }
            s.media.reading = None;
            if !owner.in_project(s) || !destination.current(s) {
                return;
            }
            match r {
                Ok(v) => {
                    let format = match v["mediaType"].as_str() {
                        Some("image/jpeg") => image::ImageFormat::Jpeg,
                        Some("image/webp") => image::ImageFormat::WebP,
                        _ => image::ImageFormat::Png,
                    };
                    let task = Task::spawn(s.media.wake.clone(), move |_| {
                        crate::markup::decode(&v, format).map_err(anyhow::Error::msg)
                    });
                    s.media.work = Some(Work {
                        owner: destination,
                        task,
                        source: None,
                        mode: Capture::Review,
                    });
                }
                Err(e) => s.error = Some(e),
            }
            tx.request_poll();
        },
    );
    tx.request_poll();
}

pub(super) fn remove(s: &mut State, owner: Owner, name: String, tx: &mut Tx) {
    if !owner.in_project(s) || s.sample {
        return;
    }
    s.media.sheet = Some(Sheet::History);
    s.request(
        &owner.host.clone(),
        "snapshots.remove",
        json!({"session":owner.id,"name":name}),
        move |s, r, tx| {
            if let Err(error) = r {
                s.error = Some(error);
            }
            refresh(s, &owner, tx);
        },
    );
    tx.request_poll();
}

pub(super) fn send(
    s: &mut State,
    owner: Owner,
    name: String,
    microphone: bool,
    cleanup: bool,
    tx: &mut Tx,
) {
    if s.sample || s.media.sending.is_some() || !owner.chat(s) {
        s.error = Some("The recording is saved. Open its chat to send it.".into());
        return;
    }
    let saved = clip(s, &owner, &name);
    let marks = saved.map_or(&[][..], |c| c.marks.as_slice());
    let language = saved.map_or_else(|| s.preference("speech_language"), |c| c.language.as_str());
    let params = json!({"session":owner.id,"name":name,"microphone":microphone,"cleanup":cleanup,
        "marks":marks,"language":language});
    s.media.sending = Some(owner.clone());
    if matches!(&s.media.sheet, Some(Sheet::Send(o, n, _)) if o == &owner && n == &name) {
        s.media.sheet = None;
    }
    s.request(
        &owner.host.clone(),
        "snapshots.send",
        params,
        move |s, r, tx| {
            s.media.sending = None;
            let failure = r.as_ref().err().map(|e| {
                format!(
                    "Delivery unconfirmed. Check {} before resending from Snapshot history. {e}",
                    owner.title(s),
                )
            });
            if let Some(c) = s
                .media
                .clips
                .iter_mut()
                .find(|c| c.owner == owner && c.name == name)
            {
                if c.unconfirmed.is_some() && c.unconfirmed == s.error {
                    s.error = None;
                }
                c.unconfirmed = failure.clone();
            } else if r.is_err() && owner.valid(s) {
                remember(
                    s,
                    Clip {
                        owner: owner.clone(),
                        name: name.clone(),
                        language: s.preference("speech_language").to_owned(),
                        marks: vec![],
                        unconfirmed: failure.clone(),
                        audio_issue: None,
                    },
                );
            }
            match r {
                Ok(v) if cleanup && v != true => {
                    s.notice =
                        Some("Sent frames to chat. The recording could not be removed.".into())
                }
                Ok(_) => {
                    if cleanup {
                        s.media.clips.retain(|c| c.owner != owner || c.name != name);
                    }
                    s.notice = Some(format!("Recording sent to {}.", owner.title(s)));
                }
                Err(_) => s.error = failure,
            }
            refresh(s, &owner, tx);
        },
    );
    tx.request_poll();
}

pub(super) struct Delivery {
    pub send: bool,
    pub microphone: bool,
    pub language: String,
    pub marks: Vec<u32>,
}

enum Body {
    Image(Vec<u8>),
    Video(platform::Video),
}

impl Body {
    fn size(&self) -> u64 {
        match self {
            Self::Image(bytes) => bytes.len() as u64,
            Self::Video(video) => video.size,
        }
    }

    fn chunk(&self, offset: u64, end: u64) -> Result<String> {
        ensure!(
            offset < end && end <= self.size() && end - offset <= CHUNK,
            "Invalid snapshot chunk"
        );
        match self {
            Self::Image(bytes) => Ok(encode_b64(&bytes[offset as usize..end as usize])),
            Self::Video(video) => {
                let mut file = std::fs::File::open(&video.path)?;
                file.seek(SeekFrom::Start(offset))?;
                let mut buf = vec![0u8; (end - offset) as usize];
                file.read_exact(&mut buf)?;
                Ok(encode_b64(&buf))
            }
        }
    }
}

pub(super) struct Transfer {
    pub owner: Owner,
    pub name: String,
    pub error: Option<String>,
    pub offset: u64,
    pub size: u64,
    pub created: Instant,
    body: Arc<Body>,
    preparing: Option<Task<String>>,
    delivery: Option<Delivery>,
    attach: Option<String>,
}

impl Transfer {
    fn start(
        s: &mut State,
        owner: Owner,
        body: Body,
        delivery: Option<Delivery>,
        attach: Option<String>,
        tx: &mut Tx,
    ) {
        if s.sample || !owner.valid(s) || s.media.transfer.is_some() {
            return;
        }
        let suffix = match &body {
            Body::Image(_) => "png",
            Body::Video(_) => "mp4",
        };
        let name = format!("capture-{}.{suffix}", uuid::Uuid::new_v4().simple());
        let size = body.size();
        s.media.transfer = Some(Self {
            owner,
            name,
            error: None,
            offset: 0,
            size,
            body: Arc::new(body),
            preparing: None,
            delivery,
            attach,
            created: Instant::now(),
        });
        Self::prepare(s, tx);
    }

    pub fn picture(
        s: &mut State,
        owner: Owner,
        bytes: Vec<u8>,
        attach: Option<String>,
        tx: &mut Tx,
    ) {
        Self::start(s, owner, Body::Image(bytes), None, attach, tx)
    }
    pub fn movie(
        s: &mut State,
        owner: Owner,
        video: platform::Video,
        delivery: Delivery,
        tx: &mut Tx,
    ) {
        Self::start(s, owner, Body::Video(video), Some(delivery), None, tx)
    }

    fn prepare(s: &mut State, tx: &mut Tx) {
        let Some(item) = &mut s.media.transfer else {
            return;
        };
        // Disk reads and base64 encoding can take several frame intervals.
        // Keep one chunk in flight and wait for its exact acknowledgement.
        let body = item.body.clone();
        let offset = item.offset;
        let end = (offset + CHUNK).min(item.size);
        item.preparing = Some(Task::spawn(s.media.wake.clone(), move |_| {
            body.chunk(offset, end)
                .context("Cannot read the local capture")
        }));
        tx.request_poll();
    }

    fn write(s: &mut State, encoded: String, tx: &mut Tx) {
        let Some(item) = &s.media.transfer else {
            return;
        };
        let owner = item.owner.clone();
        let name = item.name.clone();
        let offset = item.offset;
        let end = (offset + CHUNK).min(item.size);
        let eof = end == item.size;
        let mut request = json!({"session":owner.id,"name":name,"offset":offset,"eof":eof});
        request["data"] = Value::String(encoded);
        s.request(
            &owner.host.clone(),
            "snapshots.write",
            request,
            move |s, reply, tx| {
                if !owner.valid(s) {
                    return;
                }
                let Some(item) = s
                    .media
                    .transfer
                    .as_mut()
                    .filter(|t| t.owner == owner && t.name == name && t.offset == offset)
                else {
                    return;
                };
                if let Err(error) = reply.and_then(|ack| ack_chunk(ack, &name, end, eof)) {
                    item.error = Some(error);
                    tx.wake_at(tx.clock() + 1.);
                    return;
                }
                item.offset = end;
                if !eof {
                    Self::prepare(s, tx);
                    return;
                }
                let item = s.media.transfer.take().unwrap();
                refresh(s, &owner, tx);
                if let Some(delivery) = item.delivery {
                    let audio_issue = match item.body.as_ref() {
                        Body::Video(video) => video.audio_issue,
                        Body::Image(_) => None,
                    };
                    remember(
                        s,
                        Clip {
                            owner: owner.clone(),
                            name: name.clone(),
                            marks: delivery.marks,
                            language: delivery.language,
                            unconfirmed: None,
                            audio_issue,
                        },
                    );
                    if let Some(issue) = audio_issue {
                        let message = issue.message();
                        if issue == platform::AudioIssue::Missing && delivery.send {
                            s.error = Some(format!(
                                "{message} Video saved to Snapshots for {}. Use Send frames to share without narration.",
                                owner.title(s),
                            ));
                            return;
                        }
                        s.error = Some(format!("Recording · {} · {message}", owner.title(s)));
                    }
                    if delivery.send {
                        send(s, owner, name, delivery.microphone, true, tx);
                        return;
                    }
                } else if let (Some(Body::Image(bytes)), Some(note)) =
                    (Arc::into_inner(item.body), item.attach)
                    && owner.current(s)
                    && owner.chat(s)
                {
                    if let Err(e) = attach(s, name, bytes, &note, tx) {
                        s.error = Some(format!("Image saved to Snapshots. {e}"));
                    }
                    return;
                }
                s.notice = Some(format!("Saved to Snapshots · {}", owner.title(s)));
            },
        );
        tx.request_poll();
    }

    pub fn retry(s: &mut State, tx: &mut Tx) {
        let Some(item) = s.media.transfer.as_mut().filter(|t| t.error.is_some()) else {
            return;
        };
        item.offset = 0;
        item.error = None;
        Self::prepare(s, tx)
    }

    pub fn remaining(&self) -> u64 {
        RETRY_FOR.saturating_sub(self.created.elapsed().as_secs())
    }

    pub fn tick(s: &mut State, now: f64, tx: &mut Tx) -> bool {
        let Some(item) = &s.media.transfer else {
            return false;
        };
        if !item.owner.valid(s) {
            s.media.transfer = None;
            s.notice = Some("Discarded a pending capture after its thread closed.".into());
            return true;
        }
        if let Some(result) = item.preparing.as_ref().and_then(Task::poll) {
            let item = s.media.transfer.as_mut().unwrap();
            item.preparing = None;
            match result {
                Ok(encoded) => Self::write(s, encoded, tx),
                Err(error) => {
                    item.error = Some(format!("{error:#}"));
                    tx.wake_at(now + 1.);
                }
            }
            return true;
        }
        if item.error.is_some() {
            if item.remaining() == 0 {
                s.media.transfer = None;
                s.notice = Some("A failed snapshot upload expired after 15 minutes.".into());
                return true;
            }
            tx.wake_at(now + 1.);
            return clock_tick(&mut s.media.clock, now);
        }
        false
    }
}

fn ack_chunk(ack: Value, name: &str, end: u64, eof: bool) -> Result<(), String> {
    let expected = if eof {
        name.to_owned()
    } else {
        format!(".{name}.partial")
    };
    if ack["name"] == expected && ack["size"].as_u64() == Some(end) {
        Ok(())
    } else {
        Err("The session machine did not confirm the uploaded data.".into())
    }
}

pub(super) fn attach(
    s: &mut State,
    name: String,
    bytes: Vec<u8>,
    note: &str,
    tx: &mut Tx,
) -> Result<(), String> {
    crate::chat::try_attach_png(s, name, bytes)?;
    if !note.is_empty() {
        crate::chat::insert(s, note, tx);
    }
    s.media.sheet = None;
    crate::chat::focus(tx);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_matching_complete_acknowledgement_can_trigger_chat_delivery() {
        let partial = json!({"name":".demo.mp4.partial","size":CHUNK});
        let complete = json!({"name":"demo.mp4","size":CHUNK+3});
        assert!(ack_chunk(partial.clone(), "demo.mp4", CHUNK, false).is_ok());
        assert!(ack_chunk(partial, "demo.mp4", CHUNK, true).is_err());
        assert!(ack_chunk(complete.clone(), "other.mp4", CHUNK + 3, true).is_err());
        assert!(ack_chunk(complete.clone(), "demo.mp4", CHUNK + 4, true).is_err());
        assert!(ack_chunk(complete, "demo.mp4", CHUNK + 3, true).is_ok());
    }
    #[test]
    fn large_images_are_split_into_exact_replayable_chunks() {
        let mut bytes = vec![7u8; CHUNK as usize];
        bytes.extend([1, 2, 3]);
        let body = Body::Image(bytes);
        assert!(body.chunk(CHUNK, CHUNK).is_err());
        assert!(body.chunk(0, body.size()).is_err());
        assert_eq!(body.chunk(CHUNK, body.size()).unwrap(), "AQID");
        assert_eq!(body.chunk(0, CHUNK).unwrap().len(), 4 << 20);
    }
}
