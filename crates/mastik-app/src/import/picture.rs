//! Picture bytes read without the app: sniffed, hashed and decoded into a
//! [`LoadedImage`] on any thread, or refused with the reason the status line gives.

use mastik_core::{ImageEntry, ImageId, ImageSource};

/// Why a byte run did not become a placeable picture: not a picture at all, or one
/// Mastik will not draw (with `DecodeError`'s reason).
#[derive(Debug)]
pub(crate) enum ImageRefusal {
    /// Neither the magic bytes nor the extension name a format this app reads.
    NotAnImage,
    /// A format this app reads, refused by the decoder or by a renderer bound.
    Decode(mastik_render::images::DecodeError),
    /// A video refused by its preparation, or one whose preparing was stopped.
    Video(mastik_export::media::clip::ClipError),
}

impl ImageRefusal {
    /// What to tell the user about `name`, as one sentence with the numbers.
    pub(crate) fn message(&self, name: &str) -> String {
        use mastik_render::images::{DecodeError, MAX_DECODED_BYTES, MAX_EDGE};
        match self {
            Self::NotAnImage | Self::Decode(DecodeError::Corrupt) => {
                format!("Could not read “{name}”")
            }
            Self::Decode(DecodeError::TooLarge { width, height }) => format!(
                "“{name}” is {width} × {height}; the largest Mastik can draw is {MAX_EDGE} on a side"
            ),
            Self::Decode(DecodeError::TooMuchPixelData {
                width,
                height,
                bytes,
            }) => format!(
                "“{name}” is {width} × {height}, which is {} of pixels; the limit is {}",
                crate::settings::human_bytes(*bytes),
                crate::settings::human_bytes(MAX_DECODED_BYTES)
            ),
            Self::Video(e) => video_refusal(e, name),
        }
    }
}

/// What to say about a video `name` its preparation refused.
fn video_refusal(e: &mastik_export::media::clip::ClipError, name: &str) -> String {
    use crate::app::spoken_length;
    use mastik_export::media::clip::{ClipError, MAX_SECONDS, MAX_SOURCE_BYTES};
    match e {
        ClipError::NotH264Mp4 => {
            format!("“{name}” is not H.264 in MP4, the one kind of video Mastik reads for now")
        }
        ClipError::TooLarge { bytes } => format!(
            "“{name}” is {}; the largest video Mastik takes is {}",
            crate::settings::human_bytes(*bytes),
            crate::settings::human_bytes(MAX_SOURCE_BYTES)
        ),
        ClipError::TooLong { seconds } => format!(
            "“{name}” is {}; a video in a design can be at most {}. Trim it first",
            spoken_length(*seconds),
            spoken_length(MAX_SECONDS)
        ),
        ClipError::Decode(_) => format!("Could not read “{name}”"),
        ClipError::Cancelled => format!("Stopped preparing “{name}”"),
    }
}

/// One image picked and decoded, waiting to be placed (`MastikApp::pending_images`).
/// `Clone` so the tool can hand one on without borrowing the queue.
#[derive(Clone)]
pub(crate) struct LoadedImage {
    pub(crate) id: ImageId,
    pub(crate) entry: ImageEntry,
    /// The decoded pixel size, which is what the fit rule measures.
    pub(crate) intrinsic: mastik_core::kurbo::Size,
    /// The file's own name, which becomes the layer's. [`None`] for a paste, which
    /// [`crate::app::MastikApp::create_image_at`] numbers like any other new layer.
    pub(crate) name: Option<String>,
}

impl LoadedImage {
    /// What a status message calls this picture (not the layer name, which is numbered
    /// against siblings).
    pub(crate) fn label(&self) -> &str {
        self.name.as_deref().unwrap_or("the pasted image")
    }
}

/// The document-wide id for these bytes: `sha256:<hex>` of the encoded original, never
/// the decode (not bit-exact across decoder versions), so `sha256sum` on an exported
/// original reproduces the stored id.
pub(crate) fn content_hash(bytes: &[u8]) -> ImageId {
    ImageId(format!(
        "sha256:{}",
        crate::infra::atomic::sha256_hex(bytes)
    ))
}

/// Hash, sniff, decode and name a picture's bytes, on any thread — the one reader
/// for pick, drop and paste. `ext` is a second opinion when the magic number says
/// nothing; `None` for a paste. The pixels go to the decode cache when it lands.
pub(crate) fn read_picture(
    bytes: Vec<u8>,
    ext: Option<String>,
    name: Option<String>,
) -> Result<(LoadedImage, mastik_core::peniko::ImageData), ImageRefusal> {
    let Some(format) = image_format_of(ext.as_deref(), &bytes) else {
        return Err(ImageRefusal::NotAnImage);
    };
    let id = content_hash(&bytes);
    // Decoded here: gives the intrinsic size and proves the file drawable.
    let pixels = mastik_render::images::decode(&bytes, format).map_err(ImageRefusal::Decode)?;
    let (w, h) = (pixels.width, pixels.height);
    let image = LoadedImage {
        entry: ImageEntry {
            source: ImageSource::Embedded(bytes.into()),
            format,
            width: w,
            height: h,
        },
        id,
        intrinsic: mastik_core::kurbo::Size::new(f64::from(w), f64::from(h)),
        name,
    };
    Ok((image, pixels))
}

/// The RGBA a clipboard holds as a lossless PNG, on any thread.
pub(crate) fn rgba_to_png(rgba: &[u8], (w, h): (u32, u32)) -> Option<Vec<u8>> {
    let mut png = Vec::new();
    image::write_buffer_with_format(
        &mut std::io::Cursor::new(&mut png),
        rgba,
        w,
        h,
        image::ExtendedColorType::Rgba8,
        image::ImageFormat::Png,
    )
    .ok()?;
    Some(png)
}

/// Which of the four formats a picked file is. The bytes decide, as the decoder
/// will; the extension answers only when the magic number says nothing.
pub(crate) fn image_format_of(ext: Option<&str>, bytes: &[u8]) -> Option<mastik_core::ImageFormat> {
    use mastik_core::ImageFormat as F;
    let sniffed = image::guess_format(bytes).ok();
    let by_ext = || match ext.map(str::to_ascii_lowercase).as_deref() {
        Some("png") => Some(F::Png),
        Some("jpg" | "jpeg") => Some(F::Jpeg),
        Some("webp") => Some(F::Webp),
        Some("gif") => Some(F::Gif),
        _ => None,
    };
    match sniffed {
        Some(image::ImageFormat::Png) => Some(F::Png),
        Some(image::ImageFormat::Jpeg) => Some(F::Jpeg),
        Some(image::ImageFormat::WebP) => Some(F::Webp),
        Some(image::ImageFormat::Gif) => Some(F::Gif),
        // Unaccepted or unknown: a wrong extension guess costs only a decode failure.
        _ => by_ext(),
    }
}

#[cfg(test)]
mod tests {
    //! What the app says when a byte run is not a picture it can draw.

    use super::{ImageRefusal, read_picture};

    /// A picture Mastik will not draw is not reported as one it could not read; the
    /// negative assertion matters, since a message saying both would pass the others.
    ///
    /// flip: `.ok().ok_or(ImageRefusal::NotAnImage)` back on `read_picture`'s `decode` → fails at the first assertion
    #[test]
    fn a_picture_too_big_to_draw_says_so_rather_than_could_not_read() {
        let (w, h) = (70_000_u32, 100_u32);
        let mut png = Vec::new();
        image::write_buffer_with_format(
            &mut std::io::Cursor::new(&mut png),
            &vec![0u8; (w * h) as usize],
            w,
            h,
            image::ExtendedColorType::L8,
            image::ImageFormat::Png,
        )
        .expect("a uniform grey PNG");

        // No `unwrap_err`: it needs `Debug` on `LoadedImage`, which holds the encoded bytes.
        let Err(err) = read_picture(png, Some("png".into()), Some("panorama.png".into())) else {
            panic!("70000 wide is past MAX_EDGE and was accepted")
        };
        assert!(
            matches!(
                err,
                ImageRefusal::Decode(mastik_render::images::DecodeError::TooLarge { .. })
            ),
            "the refusal lost its reason: {err:?}"
        );

        let said = err.message("panorama.png");
        assert!(
            !said.contains("Could not read"),
            "the file reads perfectly well: {said:?}"
        );
        assert!(
            said.contains("70000") && said.contains("100") && said.contains("65535"),
            "the message has to say what to change and by how much: {said:?}"
        );

        let Err(plain) = read_picture(b"not a picture at all".to_vec(), None, None) else {
            panic!("twenty bytes of prose became a picture")
        };
        assert_eq!(plain.message("notes.txt"), "Could not read “notes.txt”");
    }
}
