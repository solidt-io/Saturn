//! Scan an image on-device. Neither the pixels nor the decoded token
//! enter the chat, the platform clipboard or a remote scanning API.
use super::*;
use image::{ImageReader, Limits};
use rune_ui::{FileHandle, PhotoPickerOptions};
use std::io::{Cursor, Read};

fn decode(bytes: &[u8]) -> Option<Pairing> {
    let mut image = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(5000);
    limits.max_image_height = Some(5000);
    limits.max_alloc = Some(64 * 1024 * 1024);
    image.limits(limits);
    let mut image = image.decode().ok()?;
    if image.width().max(image.height()) > 1750 {
        image = image.thumbnail(1750, 1750);
    }
    let gray = image.into_luma8();
    self::gray(gray.width(), gray.height(), &gray)
}

pub fn gray(width: u32, height: u32, gray: &[u8]) -> Option<Pairing> {
    let mut decoder = quircs::Quirc::default();
    let mut codes = decoder
        .identify(width as usize, height as usize, gray)
        .filter_map(|code| {
            let code = code.ok()?.decode().ok()?;
            Pairing::parse_link(std::str::from_utf8(&code.payload).ok()?).ok()
        });
    let candidate = codes.next()?;
    codes.next().is_none().then_some(candidate)
}

fn scan(file: FileHandle) -> Option<Pairing> {
    const MAX: u64 = 8 * 1024 * 1024;
    let mut bytes = Vec::new();
    file.reader()
        .ok()?
        .take(MAX + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX {
        return None;
    }
    decode(&bytes)
}

impl State {
    pub fn pick_code(&self, tx: &mut Tx) {
        tx.pick_photos(PhotoPickerOptions::new(), |s: &mut State, result, _| {
            let files = match result {
                Ok(Some(files)) => files,
                Ok(None) => return,
                Err(_) => {
                    s.message = Some(
                        "Photo access is unavailable. Paste a private pairing link instead.".into(),
                    );
                    return;
                }
            };
            let (Some(file), Some(jobs)) = (files.into_iter().next(), &s.jobs) else {
                return;
            };
            jobs.run(
                async move { tokio::task::spawn_blocking(move || scan(file)).await },
                |s, result| {
                    if s.page != Page::Connect || s.offer.is_some() {
                        return;
                    }
                    if let Ok(Some(pair)) = result {
                        s.pair_text.clear_and_hide();
                        s.offer = Some(pair);
                        s.message = None;
                    } else {
                        s.message =
                            Some("Choose a clear image with one Saturn pairing code.".into());
                    }
                },
            );
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{GrayImage, ImageFormat, Luma};
    use qrcode::{Color, QrCode};

    #[test]
    fn reads_the_cli_qr_without_a_network_connection() {
        let link = "saturn://pair?url=ws%3A%2F%2Foffice%3A7317&token=a%2Bb%2Fc";
        let code = QrCode::new(link).unwrap();
        let width = (code.width() + 8) as u32 * 7;
        let pixels = GrayImage::from_fn(width, width, |x, y| {
            let x = (x / 7) as usize;
            let y = (y / 7) as usize;
            let inside = (4..code.width() + 4).contains(&x) && (4..code.width() + 4).contains(&y);
            Luma([if inside && code[(x - 4, y - 4)] == Color::Dark {
                0
            } else {
                255
            }])
        });
        let mut bytes = Cursor::new(Vec::new());
        pixels.write_to(&mut bytes, ImageFormat::Png).unwrap();
        let pair = decode(bytes.get_ref()).unwrap();
        assert_eq!(pair.endpoint(), "ws://office:7317/");
        assert_eq!(pair.secret_token(), "a+b/c");
        assert!(decode(b"not an image").is_none());
    }
}
