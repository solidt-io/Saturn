//! Memory-only, per-chat previews. Stored attachments can be thumbnailed
//! automatically. A file path supplied in Markdown always needs a tap.
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use image::ImageReader;
use pulldown_cmark::{Event, Parser, Tag};
use rune_ui::{El, Pixels, SurfaceFit};
use saturn_client::{ChatItem, ClientError};
use serde_json::json;
use std::{collections::VecDeque, io::Cursor};

#[derive(Clone, PartialEq, Eq)]
pub enum Source {
    Stored(String),
    File(String),
}

#[derive(Clone, PartialEq, Eq)]
pub struct Picture {
    pub item: String,
    pub source: Source,
}
impl Picture {
    pub fn name(&self) -> &str {
        match &self.source {
            Source::Stored(_) => "Image attachment",
            Source::File(path) => path,
        }
    }
}

pub fn sources(item: &ChatItem) -> Vec<Picture> {
    let mut list = item
        .images
        .iter()
        .take(8)
        .filter(|id| !id.is_empty() && id.len() <= 256)
        .map(|id| Picture {
            item: item.id.clone(),
            source: Source::Stored(id.clone()),
        })
        .collect::<Vec<_>>();
    if item.kind == "assistant" && item.content().contains("![") {
        for event in Parser::new(item.content()) {
            if let Event::Start(Tag::Image { dest_url, .. }) = event {
                let path = dest_url.as_ref();
                if path.len() > 2048 || path.is_empty() || list.len() >= 8 {
                    continue;
                }
                let Ok(path) = percent_encoding::percent_decode_str(path).decode_utf8() else {
                    continue;
                };
                if path.starts_with("//")
                    || path.contains([':', '\\'])
                    || path.chars().any(char::is_control)
                {
                    continue;
                }
                list.push(Picture {
                    item: item.id.clone(),
                    source: Source::File(path.into_owned()),
                });
                if list.len() >= 8 {
                    break;
                }
            }
        }
    }
    list
}

#[derive(Default)]
pub struct Pictures {
    cache: VecDeque<(Picture, Option<Pixels>)>,
    pending: Option<(Picture, uuid::Uuid)>,
    pub open: Option<Picture>,
    pub low_memory: bool,
}

impl Pictures {
    pub fn image(&self, picture: &Picture) -> Option<&Pixels> {
        self.cache
            .iter()
            .find(|(key, _)| key == picture)?
            .1
            .as_ref()
    }
    pub fn loading(&self, picture: &Picture) -> bool {
        self.pending.as_ref().is_some_and(|(key, _)| key == picture)
    }
    pub fn show(&self, picture: &Picture, h: f32) -> Option<El> {
        Some(
            rune_ui::el()
                .w_full()
                .h(h)
                .pixels_fit(self.image(picture)?, SurfaceFit::Fit)
                .label(picture.name().to_owned()),
        )
    }
}

fn decode(data: ImageUpload) -> Option<image::RgbaImage> {
    if data.data.len() > 12 * 1024 * 1024 {
        return None;
    }
    let bytes = STANDARD.decode(data.data).ok()?;
    let mut input = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(64 << 20);
    input.limits(limits);
    let mut img = input.decode().ok()?;
    if img.width().max(img.height()) > 1024 {
        img = img.thumbnail(1024, 1024);
    }
    Some(img.into_rgba8())
}

impl State {
    pub fn open_picture(&mut self, picture: Picture) {
        if self.pictures.image(&picture).is_some() {
            self.pictures.open = Some(picture);
        } else if self.pictures.pending.is_none() {
            self.load_picture(picture, true);
        }
    }

    pub fn poll_pictures(&mut self) -> bool {
        if self.page != Page::Chat
            || self.hidden
            || self.offline
            || self.pictures.low_memory
            || self.pictures.pending.is_some()
        {
            return false;
        }
        let Some(target) = self.active() else {
            return false;
        };
        let Some(chat) = self
            .current()
            .filter(|m| m.connection == Connection::Ready)
            .and_then(|m| m.chats.get(&target.session))
        else {
            return false;
        };
        let next = chat
            .items
            .iter()
            .rev()
            .take(self.history_count)
            .filter(|item| !item.images.is_empty())
            .flat_map(sources)
            .filter(|key| matches!(key.source, Source::Stored(_)))
            .take(4)
            .find(|key| !self.pictures.cache.iter().any(|(loaded, _)| key == loaded));
        if let Some(key) = next {
            self.load_picture(key, false);
            return true;
        }
        false
    }

    fn load_picture(&mut self, picture: Picture, open: bool) {
        let Some(target) = self.active().cloned() else {
            return;
        };
        if self.hidden || self.page != Page::Chat {
            return;
        }
        let Some(chat) = self.current().and_then(|m| m.chats.get(&target.session)) else {
            return;
        };
        if !chat
            .items
            .iter()
            .any(|item| item.id == picture.item && sources(item).contains(&picture))
        {
            return;
        }
        let (Some(client), Some(jobs)) = (self.owner(&target.machine), &self.jobs) else {
            return;
        };
        let route = target.machine.clone();
        let (method, args) = match &picture.source {
            Source::Stored(id) => ("images.get", json!({"id":id})),
            Source::File(path) if open => ("images.file", json!({"id":target.session,"path":path})),
            _ => return,
        };
        let ticket = uuid::Uuid::new_v4();
        self.pictures.pending = Some((picture.clone(), ticket));
        jobs.run(
            async move {
                let result = client.request(&route, method, args).await?;
                let decoded = tokio::task::spawn_blocking(move || {
                    decode(serde_json::from_value(result).ok()?)
                })
                .await
                .ok()
                .flatten();
                decoded.ok_or(ClientError::Invalid("image format or size"))
            },
            move |s, result| {
                if s.pictures
                    .pending
                    .as_ref()
                    .is_none_or(|(_, stamp)| *stamp != ticket)
                {
                    return;
                }
                s.pictures.pending = None;
                if s.active() != Some(&target) || s.hidden || s.page != Page::Chat {
                    return;
                }
                let pixels = match result {
                    Ok(img) => {
                        let pixels = Pixels::new();
                        pixels.set(img.width(), img.height(), img.into_raw());
                        if open {
                            s.pictures.open = Some(picture.clone());
                        }
                        Some(pixels)
                    }
                    Err(error) => {
                        if open {
                            s.report(error);
                        }
                        None
                    }
                };
                s.pictures.cache.retain(|(key, _)| *key != picture);
                s.pictures.cache.push_back((picture, pixels));
                while s.pictures.cache.len() > if s.pictures.low_memory { 1 } else { 8 } {
                    let index = s
                        .pictures
                        .cache
                        .iter()
                        .position(|(key, _)| Some(key) != s.pictures.open.as_ref())
                        .unwrap_or_default();
                    s.pictures.cache.remove(index);
                }
            },
        );
    }
}
