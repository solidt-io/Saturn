//! Session media stays on the owning daemon. The project selector only
//! enumerates known threads and only lists the selected thread on demand.
use super::*;
use anyhow::{Context, Result, ensure};
use saturn_base::images::encode_b64;
use std::io::{Read, Seek, SeekFrom};

const CHUNK: u64 = 3 << 20;
const RETRY_FOR: u64 = 15 * 60;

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
    delivery: Delivery,
    cleanup: bool,
    tx: &mut Tx,
) {
    if s.sample || s.media.sending.is_some() || !owner.chat(s) {
        s.error = Some("The recording is saved. Open its chat to send it.".into());
        return;
    }
    let params = json!({"session":owner.id,"name":name,"microphone":delivery.microphone,"cleanup":cleanup,
        "marks":delivery.marks,"language":delivery.language});
    s.media.sending = Some(owner.clone());
    s.media.sheet = None;
    s.request(
        &owner.host.clone(),
        "snapshots.send",
        params,
        move |s, r, tx| {
            s.media.sending = None;
            match r {
                Ok(v) if cleanup && v != true => {
                    s.notice =
                        Some("Sent frames to chat. The recording could not be removed.".into())
                }
                Ok(_) => s.notice = Some("Recording sent to chat.".into()),
                Err(e) => {
                    s.error = Some(format!(
                        "Recording saved. Check the original chat before retrying. {e}"
                    ))
                }
            }
            refresh(s, &owner, tx);
        },
    );
    tx.request_poll();
}

pub(super) struct Delivery {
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
    body: Body,
    send: Option<Delivery>,
    attach: Option<String>,
}

impl Transfer {
    fn start(
        s: &mut State,
        owner: Owner,
        body: Body,
        send: Option<Delivery>,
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
            body,
            send,
            attach,
            created: Instant::now(),
        });
        Self::write(s, tx);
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
        send: Option<Delivery>,
        tx: &mut Tx,
    ) {
        Self::start(s, owner, Body::Video(video), send, None, tx)
    }

    fn write(s: &mut State, tx: &mut Tx) {
        let Some(item) = &s.media.transfer else {
            return;
        };
        if !item.owner.valid(s) {
            s.media.transfer = None;
            return;
        }
        let owner = item.owner.clone();
        let name = item.name.clone();
        let offset = item.offset;
        let end = (offset + CHUNK).min(item.size);
        let eof = end == item.size;
        let encoded = match item
            .body
            .chunk(offset, end)
            .context("Cannot read the local capture")
        {
            Ok(data) => data,
            Err(error) => {
                s.media.transfer.as_mut().unwrap().error = Some(format!("{error:#}"));
                return;
            }
        };
        let request =
            json!({"session":owner.id,"name":name,"offset":offset,"eof":eof,"data":encoded});
        s.request(
            &owner.host.clone(),
            "snapshots.write",
            request,
            move |s, reply, tx| {
                let Some(item) = s
                    .media
                    .transfer
                    .as_mut()
                    .filter(|t| t.owner == owner && t.name == name && t.offset == offset)
                else {
                    return;
                };
                if let Err(error) = reply {
                    item.error = Some(error);
                    tx.wake_at(tx.clock() + 1.);
                    return;
                }
                item.offset = end;
                if !eof {
                    Self::write(s, tx);
                    return;
                }
                let item = s.media.transfer.take().unwrap();
                refresh(s, &owner, tx);
                if let Some(delivery) = item.send {
                    send(s, owner, name, delivery, true, tx);
                } else if let (Body::Image(bytes), Some(note)) = (item.body, item.attach)
                    && owner.current(s)
                    && owner.chat(s)
                {
                    if let Err(e) = attach(s, name, bytes, &note, tx) {
                        s.error = Some(format!("Image saved to Snapshots. {e}"));
                    }
                } else {
                    s.notice = Some(format!("Saved to Snapshots · {}", owner.title(s)));
                }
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
        Self::write(s, tx)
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
