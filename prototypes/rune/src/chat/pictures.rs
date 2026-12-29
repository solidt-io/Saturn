//! The session machine owns stored image ids. Decode thumbnails on Rune's
//! workers and request large previews only when the user opens a picture.
use super::*;
pub(super) mod annotate;
pub(super) mod codec;
mod files;
mod job;
pub(crate) use files::capabilities;
pub(super) use files::file;
pub(super) use job::Job;
use rune_ui::{Image, ImageCache, ImageLimits, SurfaceFit, Waker};

fn limits(side: f32) -> ImageLimits {
    let limits = ImageLimits::new()
        .with_max_alloc(128 << 20)
        .with_max_source_alloc(128 << 20)
        .with_max_encoded_bytes(codec::MAX_SOURCE as u64);
    if side > 1000. {
        limits.with_stream_animations_over(8 << 20)
    } else {
        limits.with_first_frame_only(true)
    }
}

impl Chat {
    pub fn setup(&mut self, wake: Waker) {
        self.markdown.setup(wake.clone());
        self.pictures.wake = Some(wake.clone());
        self.pictures.cache = Some(ImageCache::new(wake).with_default_limits(limits(192.)));
    }
}

#[derive(Default)]
pub(super) struct Pictures {
    cache: Option<ImageCache>,
    pub(super) wake: Option<Waker>,
    pub(super) annotation: Option<annotate::Annotation>,
    files: files::Previews,
    pub zoom: Option<Image>,
    pub compose_zoom: Option<(attachments::Draft, Image)>,
    thumbs: VecDeque<(String, Option<Image>)>,
    pending: HashSet<String>,
}

impl Pictures {
    pub fn clear(&mut self) {
        self.zoom = None;
        self.compose_zoom = None;
        self.annotation = None;
        self.thumbs.clear();
        self.files.clear();
        self.pending.clear();
    }
}

fn frame(t: &Appearance) -> El {
    row()
        .size(96., 72.)
        .center()
        .radius(6.)
        .fill(c(t.background))
        .border(1., c(t.border))
        .role("button")
        .label("Open image")
        .focusable(true)
}

impl Pictures {
    fn get(&self, id: &str) -> Option<&Option<Image>> {
        self.thumbs
            .iter()
            .find(|(k, _)| k == id)
            .map(|(_, image)| image)
    }

    fn decode(&self, value: Value, side: f32) -> Option<Image> {
        use image::ImageFormat::{Gif, Jpeg, Png, WebP};
        let upload: saturn_base::protocol::ImageUpload = serde_json::from_value(value).ok()?;
        if upload.data.len() > 14 << 20 {
            return None;
        }
        let bytes = saturn_base::images::decode_b64(&upload.data);
        if bytes.len() > 10 << 20
            || !matches!(image::guess_format(&bytes), Ok(Png | Jpeg | Gif | WebP))
        {
            return None;
        }
        Some(
            self.cache
                .as_ref()?
                .load_scaled_with_limits(bytes, side, 1., limits(side)),
        )
    }

    fn load(s: &mut State, id: &str, full: bool, tx: &mut Tx) {
        let Some(thread) = current(s) else {
            return;
        };
        let machine = thread.machine.clone();
        let gallery = &mut s.chat.pictures;
        if !full && (gallery.get(id).is_some() || !gallery.pending.insert(id.into())) {
            return;
        }
        let generation = s.chat.generation;
        let id = id.to_owned();
        let zoom = gallery.zoom.as_ref().map(Image::id);
        s.request(
            &machine,
            "images.get",
            json!({"id":id}),
            move |s, result, _| {
                if generation != s.chat.generation {
                    return;
                }
                let gallery = &mut s.chat.pictures;
                if full && gallery.zoom.as_ref().map(Image::id) != zoom {
                    return;
                }
                let picture = result
                    .ok()
                    .and_then(|v| gallery.decode(v, if full { 3072. } else { 192. }));
                if full {
                    if picture.is_some() {
                        gallery.zoom = picture;
                    }
                } else {
                    gallery.pending.remove(&id);
                    // Keep a bounded set of recent thumbnails, never original files.
                    if gallery.thumbs.len() >= 128 {
                        gallery.thumbs.pop_front();
                    }
                    gallery.thumbs.push_back((id, picture));
                }
            },
        );
        tx.request_poll();
    }

    fn show(&mut self, img: Image, tx: &mut Tx) {
        self.zoom = Some(img);
        tx.focus("chat-lightbox", false);
    }

    fn pending(&self, item: &attachments::Attachment, side: f32, sample: bool) -> Option<Image> {
        let cache = self.cache.as_ref()?;
        match item {
            attachments::Attachment::Png { bytes, .. } => {
                Some(cache.load_scaled_with_limits(bytes.clone(), side, 1., limits(side)))
            }
            attachments::Attachment::File(_) if sample => None,
            _ if item.is_image() => {
                Some(cache.file_scaled_with_limits(item.path()?, side, 1., limits(side)))
            }
            _ => None,
        }
    }
}

pub(super) fn pending(
    s: &State,
    item: &attachments::Attachment,
    i: usize,
    target: attachments::Draft,
) -> Option<El> {
    let img = s.chat.pictures.pending(item, 192., s.sample)?;
    Some(
        frame(&s.theme)
            .key(format!("{}-preview-{i}", target.key()))
            .label(format!("Preview {}", item.name()))
            .pixels_fit(img.pixels(), SurfaceFit::Fit)
            .on_press(move |s: &mut State, tx: &mut Tx| {
                if let Some(full) = target
                    .items(s)
                    .and_then(|items| items.get(i))
                    .and_then(|a| s.chat.pictures.pending(a, 3072., s.sample))
                {
                    if matches!(target, attachments::Draft::Compose(_)) {
                        s.chat.pictures.compose_zoom = Some((target, full));
                        tx.focus("chat-lightbox", false);
                    } else {
                        s.chat.pictures.show(full, tx);
                    }
                }
            }),
    )
}

pub(super) fn strip(s: &State, key: &str, images: &[String]) -> El {
    let mut strip = row().flex_wrap().gap(6.);
    for (i, id) in images.iter().enumerate() {
        let mut tile = frame(&s.theme).key(format!("chat-image-{key}-{i}"));
        let target = id.clone();
        match s.chat.pictures.get(id) {
            Some(Some(img)) if img.error().is_none() => {
                let thumb = img.clone();
                tile = tile.pixels_fit(img.pixels(), SurfaceFit::Fit).on_press(
                    move |s: &mut State, tx: &mut Tx| {
                        s.chat.pictures.show(thumb.clone(), tx);
                        Pictures::load(s, &target, true, tx);
                    },
                );
            }
            Some(_) => tile = tile.child(label("image gone", 11., 400., s.theme.dim)),
            None => {
                tile = tile.on_visible(move |s: &mut State, visible, tx| {
                    if visible {
                        Pictures::load(s, &target, false, tx);
                    }
                })
            }
        }
        strip = strip.child(tile);
    }
    strip
}

pub(super) fn lightbox(img: &Image) -> El {
    row()
        .key("chat-lightbox")
        .absolute(0., 0.)
        .w_full()
        .h_full()
        .role("dialog")
        .label("Image")
        .focusable(true)
        .fill(c(0).alpha(0.82))
        .padding(18.)
        .child(
            el().w_full()
                .h_full()
                .pixels_fit(img.pixels(), SurfaceFit::Fit),
        )
        .on_press(|s: &mut State| {
            s.chat.pictures.zoom = None;
            s.chat.pictures.compose_zoom = None;
        })
        .on_key(|s: &mut State, key, _| {
            if key.key == rune_ui::Key::Escape {
                s.chat.pictures.zoom = None;
                s.chat.pictures.compose_zoom = None;
                true
            } else {
                false
            }
        })
}
