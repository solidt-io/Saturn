//! Bound source bytes, decoded pixels and the final image independently.
//! File selection never reads the image on the event thread.
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, RgbaImage};
use saturn_base::images::{MAX_IMAGE_BYTES, encode_b64};
use saturn_base::protocol::ImageUpload;
use std::{
    borrow::Cow,
    fs::File,
    io::{Cursor, Read},
    path::Path,
};

pub(in crate::chat) const MAX_SOURCE: usize = 32 << 20;
const MAX_SIDE: u32 = 2000;
const MAX_PIXELS: u64 = 24 * 1024 * 1024;

pub(in crate::chat) fn picture(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|s| s.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref(),
        Some("png" | "jpg" | "jpeg" | "webp" | "gif")
    )
}

pub(in crate::chat) fn open(path: &Path) -> Result<(File, u64), String> {
    let mut options = File::options();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // A dropped FIFO or a file replaced by a FIFO must not block chat.
        options.custom_flags(rustix::fs::OFlags::NONBLOCK.bits() as i32);
    }
    let file = options.open(path).map_err(|e| e.to_string())?;
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("Choose a regular file.".into());
    }
    Ok((file, meta.len()))
}

pub(in crate::chat) fn read(path: &Path) -> Result<Vec<u8>, String> {
    let (file, size) = open(path)?;
    if size > MAX_SOURCE as u64 {
        return Err("The source image exceeds 32 MiB. Resize it before attaching.".into());
    }
    let mut bytes = Vec::with_capacity(size as usize);
    file.take(MAX_SOURCE as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 != size {
        return Err("The picture changed while Saturn was reading it. Try again.".into());
    }
    Ok(bytes)
}

fn still(bytes: &[u8]) -> Result<(DynamicImage, ImageFormat, bool), String> {
    if bytes.len() > MAX_SOURCE {
        return Err("The source image exceeds 32 MiB.".into());
    }
    let format = image::guess_format(bytes).map_err(|_| "Choose a PNG, JPEG or WebP picture.")?;
    match format {
        ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::WebP => {}
        ImageFormat::Gif => {
            return Err(
                "GIFs can be sent as-is. Annotating them would remove the animation.".into(),
            );
        }
        _ => return Err("Choose a PNG, JPEG or WebP picture.".into()),
    }
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    limits.max_alloc = Some(128 << 20);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(|e| e.to_string())?;
    let (w, h) = decoder.dimensions();
    if w == 0
        || h == 0
        || u64::from(w) * u64::from(h) > MAX_PIXELS
        || decoder.total_bytes() > 128 << 20
    {
        return Err(
            "Image dimensions exceed the preview limit. Resize it before attaching.".into(),
        );
    }
    let orientation = decoder
        .orientation()
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut image = DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())?;
    image.apply_orientation(orientation);
    let resize = w.max(h) > MAX_SIDE;
    if resize {
        image = image.thumbnail(MAX_SIDE, MAX_SIDE);
    }
    Ok((image, format, resize))
}

pub(in crate::chat) fn canvas(bytes: &[u8]) -> Result<RgbaImage, String> {
    still(bytes).map(|(img, _, _)| img.into_rgba8())
}

fn encode(image: &DynamicImage, format: ImageFormat) -> Result<Vec<u8>, String> {
    let mut output = Cursor::new(Vec::new());
    if format == ImageFormat::Jpeg {
        // Compositing first prevents fully transparent source pixels from
        // becoming visible when a large PNG has to use JPEG.
        let rgb = if image.color().has_alpha() {
            let rgba = image.to_rgba8();
            image::RgbImage::from_fn(image.width(), image.height(), |x, y| {
                let [r, g, b, a] = rgba.get_pixel(x, y).0;
                let blend = |v: u8| (255 - ((255 - v as u32) * a as u32 + 127) / 255) as u8;
                image::Rgb([blend(r), blend(g), blend(b)])
            })
        } else {
            image.to_rgb8()
        };
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut output, 85)
            .encode_image(&rgb)
            .map_err(|e| e.to_string())?;
    } else {
        image
            .to_rgba8()
            .write_to(&mut output, format)
            .map_err(|e| e.to_string())?;
    }
    Ok(output.into_inner())
}

pub(in crate::chat) fn upload(bytes: &[u8]) -> Result<ImageUpload, String> {
    let mut data = Cow::Borrowed(bytes);
    let mut format = ImageFormat::Gif;
    if matches!(image::guess_format(bytes), Ok(ImageFormat::Gif)) {
        // Preserve animation. Never decode a complete sequence of frames just to send it.
        if bytes.len() < 13 || bytes[6..8] == [0, 0] || bytes[8..10] == [0, 0] {
            return Err("The GIF has an invalid image header.".into());
        }
    } else {
        let (image, input_format, resized) = still(bytes)?;
        format = input_format;
        if resized || bytes.len() > MAX_IMAGE_BYTES {
            data = Cow::Owned(encode(&image, format)?);
            if data.len() > MAX_IMAGE_BYTES && format != ImageFormat::Jpeg {
                format = ImageFormat::Jpeg;
                data = Cow::Owned(encode(&image, format)?);
            }
        }
    }
    if data.len() > MAX_IMAGE_BYTES {
        return Err("This picture exceeds 5 MiB. Attach a smaller image.".into());
    }
    Ok(ImageUpload {
        media_type: format.to_mime_type().into(),
        data: encode_b64(&data),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};
    use saturn_base::images::decode_b64;

    #[test]
    fn large_stills_shrink_and_gif_bytes_are_never_flattened() {
        let image =
            DynamicImage::ImageRgba8(RgbaImage::from_pixel(2500, 500, Rgba([80, 20, 110, 255])));
        for (format, mime) in [
            (ImageFormat::Png, "image/png"),
            (ImageFormat::Jpeg, "image/jpeg"),
            (ImageFormat::WebP, "image/webp"),
        ] {
            let bytes = encode(&image, format).unwrap();
            let result = upload(&bytes).unwrap();
            assert_eq!(result.media_type, mime);
            let scaled = decode_b64(&result.data);
            assert_eq!(canvas(&scaled).unwrap().dimensions(), (2000, 400));
        }
        let gif =
            b"GIF89a\x01\0\x01\0\x80\0\0\0\0\0\xff\xff\xff,\0\0\0\0\x01\0\x01\0\0\x02\x02D\x01\0;";
        assert_eq!(decode_b64(&upload(gif).unwrap().data), gif);
        assert!(canvas(gif).unwrap_err().contains("animation"));
        let mut too_big = gif.to_vec();
        too_big.resize(MAX_IMAGE_BYTES + 1, 0);
        assert!(upload(&too_big).unwrap_err().contains("5 MiB"));
        assert!(upload(b"not an image").is_err());
    }

    #[test]
    fn invalid_or_truncated_stills_are_never_uploaded_as_files() {
        assert!(picture(Path::new("x.WeBp")));
        assert!(picture(Path::new("y.JPEG")));
        assert!(!picture(Path::new("photo.zip")));
        assert!(upload(b"\x89PNG\r\n\x1a\n").is_err());
        assert!(canvas(b"\xff\xd8\xff").is_err());
    }
}
