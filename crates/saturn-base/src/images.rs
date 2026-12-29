//! Images sent in chats, one file per content hash. Chat items only carry the id, so a long conversation with
//! screenshots stays small on the wire; the client fetches each image once.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use base64::Engine;
use regex::Regex;
use sha2::{Digest, Sha256};

use crate::protocol::ImageUpload;

/// Claude's API refuses larger images, and Codex and ACP agents pass them on to similar APIs.
pub const MAX_IMAGE_BYTES: usize = 5 * 1024 * 1024;
/// Only shown, never sent to a model, so it may be larger; it still has to fit in one message to the client.
const MAX_SHOWN_BYTES: u64 = 10 * 1024 * 1024;
static ID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[0-9a-f]{32}\.(png|jpg|gif|webp)$").unwrap());
static DATA_URL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)^data:([^;,]+);base64,(.*)$").unwrap());

fn ext_for(media: &str) -> Option<&'static str> {
    match media {
        "image/png" => Some("png"),
        "image/jpeg" => Some("jpg"),
        "image/gif" => Some("gif"),
        "image/webp" => Some("webp"),
        _ => None,
    }
}

fn type_for(ext: &str) -> Option<&'static str> {
    match ext {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        _ => None,
    }
}

fn b64() -> base64::engine::GeneralPurpose {
    base64::engine::GeneralPurpose::new(
        &base64::alphabet::STANDARD,
        base64::engine::GeneralPurposeConfig::new()
            .with_decode_padding_mode(base64::engine::DecodePaddingMode::Indifferent)
            .with_decode_allow_trailing_bits(true),
    )
}

pub fn decode_b64(s: &str) -> Vec<u8> {
    let clean: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    b64().decode(clean.as_bytes()).unwrap_or_default()
}

pub fn encode_b64(b: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(b)
}

#[derive(Clone, Debug)]
pub struct StoredImage {
    pub id: String,
    pub media_type: String,
    pub path: PathBuf,
}

#[derive(Clone, Debug)]
pub struct ImageStore {
    pub dir: PathBuf,
}

impl ImageStore {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    pub fn put(&self, media_type: &str, bytes: &[u8]) -> anyhow::Result<StoredImage> {
        let Some(ext) = ext_for(media_type) else {
            anyhow::bail!(
                "{} is not an image Saturn can send; use PNG, JPEG, GIF or WebP",
                if media_type.is_empty() {
                    "that file"
                } else {
                    media_type
                }
            );
        };
        if bytes.len() > MAX_IMAGE_BYTES {
            anyhow::bail!(
                "the image is {:.1} MB; the limit is 5 MB",
                bytes.len() as f64 / 1048576.0
            );
        }
        let hash = hex(&Sha256::digest(bytes));
        let id = format!("{}.{ext}", &hash[..32]);
        let path = self.dir.join(&id);
        if !path.exists() {
            std::fs::create_dir_all(&self.dir)?;
            std::fs::write(&path, bytes)?;
        }
        Ok(StoredImage {
            id,
            media_type: media_type.into(),
            path,
        })
    }

    pub fn upload(&self, u: &ImageUpload) -> anyhow::Result<StoredImage> {
        self.put(&u.media_type, &decode_b64(&u.data))
    }

    pub fn get(&self, id: &str) -> Option<StoredImage> {
        if !ID.is_match(id) {
            return None;
        }
        let path = self.dir.join(id);
        let ext = id.rsplit('.').next()?;
        path.exists().then(|| StoredImage {
            id: id.into(),
            media_type: type_for(ext).unwrap().into(),
            path,
        })
    }

    pub fn read(&self, id: &str) -> anyhow::Result<ImageUpload> {
        let img = self
            .get(id)
            .ok_or_else(|| anyhow::anyhow!("that image is gone"))?;
        Ok(ImageUpload {
            media_type: img.media_type,
            data: encode_b64(&std::fs::read(&img.path)?),
        })
    }

    /// An image an agent refers to by path, as Codex does; copied in so the chat keeps it if the file goes away.
    pub fn file(&self, path: &str) -> Option<String> {
        let p = Path::new(path);
        let name = p.file_name()?.to_string_lossy().into_owned();
        if p.parent() == Some(self.dir.as_path()) && self.get(&name).is_some() {
            return Some(name);
        }
        let ext = p.extension()?.to_string_lossy().to_lowercase();
        let t = type_for(&ext)?;
        let bytes = std::fs::read(p).ok()?;
        self.put(t, &bytes).ok().map(|i| i.id)
    }

    /// An image an agent sent inline: base64 data, or a data: URL.
    pub fn inline(&self, media_type: &str, data: &str) -> Option<String> {
        match DATA_URL.captures(data) {
            Some(m) => self.put(&m[1], &decode_b64(&m[2])).ok().map(|i| i.id),
            None => self.put(media_type, &decode_b64(data)).ok().map(|i| i.id),
        }
    }
}

/// A picture an agent points at in its text, for the client to show.
pub fn read_picture(path: &Path) -> anyhow::Result<ImageUpload> {
    let mut options = std::fs::File::options();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    read_picture_file(options.open(path)?, path)
}

pub fn read_picture_file(file: std::fs::File, path: &Path) -> anyhow::Result<ImageUpload> {
    use std::io::Read;
    let media_type = path
        .extension()
        .and_then(|e| type_for(&e.to_string_lossy().to_lowercase()))
        .ok_or_else(|| anyhow::anyhow!("{} is not a picture", path.display()))?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() > MAX_SHOWN_BYTES {
        anyhow::bail!("{} is not a picture that can be shown", path.display());
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(MAX_SHOWN_BYTES + 1).read_to_end(&mut bytes)?;
    anyhow::ensure!(bytes.len() as u64 <= MAX_SHOWN_BYTES, "Picture exceeds the preview limit");
    Ok(ImageUpload {
        media_type: media_type.into(),
        data: encode_b64(&bytes),
    })
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stores_by_hash() {
        let d = tempfile::tempdir().unwrap();
        let s = ImageStore::new(d.path());
        let a = s.put("image/png", b"abc").unwrap();
        assert!(ID.is_match(&a.id));
        assert_eq!(s.put("image/png", b"abc").unwrap().id, a.id);
        assert_eq!(s.read(&a.id).unwrap().data, encode_b64(b"abc"));
        assert!(
            s.put("text/plain", b"x")
                .unwrap_err()
                .to_string()
                .contains("is not an image")
        );
        assert!(s.get("../etc/passwd").is_none());
        assert!(
            s.inline(
                "image/png",
                &format!("data:image/gif;base64,{}", encode_b64(b"g"))
            )
            .unwrap()
            .ends_with(".gif")
        );
        let big = vec![0u8; MAX_IMAGE_BYTES + 1];
        assert_eq!(
            s.put("image/png", &big).unwrap_err().to_string(),
            "the image is 5.0 MB; the limit is 5 MB"
        );
    }

    #[test]
    fn reads_only_pictures_for_showing() {
        let d = tempfile::tempdir().unwrap();
        let shot = d.path().join("shot.PNG");
        std::fs::write(&shot, b"png").unwrap();
        assert_eq!(read_picture(&shot).unwrap().media_type, "image/png");
        let key = d.path().join("id_rsa");
        std::fs::write(&key, b"secret").unwrap();
        assert!(read_picture(&key).is_err());
        assert!(read_picture(&d.path().join("gone.png")).is_err());
        std::fs::create_dir(d.path().join("dir.png")).unwrap();
        assert!(read_picture(&d.path().join("dir.png")).is_err());
    }

    #[test]
    fn takes_images_from_files_an_agent_points_at() {
        let d = tempfile::tempdir().unwrap();
        let s = ImageStore::new(d.path().join("images"));
        let id = s.put("image/png", b"png").unwrap().id;
        assert_eq!(s.file(s.dir.join(&id).to_str().unwrap()), Some(id.clone()));
        let outside = d.path().join("shot.PNG");
        std::fs::write(&outside, b"png").unwrap();
        assert_eq!(s.file(outside.to_str().unwrap()), Some(id));
        assert_eq!(s.file("/nope/missing.png"), None);
    }
}
