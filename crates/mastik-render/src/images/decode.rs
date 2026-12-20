//! Decoding a still: encoded bytes to straight-alpha sRGB RGBA8, the accepted
//! formats decided in code and an ICC profile converted at the decode.

use super::*;

/// Whether these bytes carry the signature of one of the four formats v1 accepts.
///
/// Bytes `image` cannot place at all are accepted and left to the hinted decoder.
/// Split out of [`fn@decode`] so it can be asserted directly: the end-to-end BMP
/// test only discriminates under `cargo test --workspace` (§15 D600).
pub(super) fn signature_is_accepted(bytes: &[u8]) -> bool {
    match image::guess_format(bytes) {
        Ok(f) => matches!(
            f,
            image::ImageFormat::Png
                | image::ImageFormat::Jpeg
                | image::ImageFormat::WebP
                | image::ImageFormat::Gif
        ),
        Err(_) => true,
    }
}

/// Encoded bytes to straight-alpha RGBA8, on any thread: an import decodes on a
/// worker and hands the pixels to [`ImageStore::adopt`].
///
/// The claimed format is a hint, not the authority: `image` sniffs the content.
/// The entry's format still matters for what an SVG data URI and *Export original*
/// write.
///
/// The four accepted formats are decided in code, not by a feature list (§15
/// D600): cargo unifies features, so dependencies such as `arboard` add a decoder
/// per platform and a mislabelled file would draw on one and not another; see
/// [`signature_is_accepted`].
///
/// A picture carrying an ICC profile is converted to sRGB here ([`to_srgb`]), so
/// every reader of decoded pixels sees the same colours; the stored bytes stay
/// the original.
pub fn decode(bytes: &[u8], format: ImageFormat) -> Result<ImageData, DecodeError> {
    let hinted = match format {
        ImageFormat::Png => image::ImageFormat::Png,
        ImageFormat::Jpeg => image::ImageFormat::Jpeg,
        ImageFormat::Webp => image::ImageFormat::WebP,
        ImageFormat::Gif => image::ImageFormat::Gif,
        // A video's frames come from the codec a store is lent, never from here.
        ImageFormat::Mp4 => return Err(DecodeError::Corrupt),
    };
    // Only a recognised format is refused; unknown signatures go to the hinted
    // decoder.
    if !signature_is_accepted(bytes) {
        return Err(DecodeError::Corrupt);
    }
    // The hint is tried only when the sniffed format was another (or none):
    // the same decoder again would repeat the whole allocation and failure.
    let sniffed = image::guess_format(bytes).ok();
    let (decoded, icc) = match read(bytes, None) {
        Err(DecodeError::Corrupt) if sniffed != Some(hinted) => read(bytes, Some(hinted))?,
        other => other?,
    };
    let (width, height) = (decoded.width(), decoded.height());
    let rgba = match icc.as_deref().and_then(to_srgb) {
        Some(convert) => convert.apply(decoded),
        None => decoded.into_rgba8().into_raw(),
    };
    Ok(ImageData {
        data: Blob::new(Arc::new(rgba)),
        format: PenikoFormat::Rgba8,
        // Straight alpha (invariant 7); the CPU backend premultiplies on its own.
        alpha_type: ImageAlphaType::Alpha,
        width,
        height,
    })
}

/// `bytes` decoded as `format`, or as their signature says when `None`, with the
/// ICC profile they carry. `load_from_memory`'s two steps, keeping the profile.
///
/// The header's size is weighed before anything is decoded: `from_decoder`
/// allocates the decoder's whole buffer and `ImageReader`'s `max_alloc` is never
/// consulted on this path, so a 68-byte PNG claiming 65535² would otherwise ask
/// for 34 GB, and a failed allocation aborts.
fn read(
    bytes: &[u8],
    format: Option<image::ImageFormat>,
) -> Result<(image::DynamicImage, Option<Vec<u8>>), DecodeError> {
    use image::ImageDecoder;
    #[cfg(test)]
    tests::READS.set(tests::READS.get() + 1);
    let corrupt = |_: image::ImageError| DecodeError::Corrupt;
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes));
    match format {
        Some(f) => reader.set_format(f),
        None => {
            reader = reader
                .with_guessed_format()
                .map_err(|_| DecodeError::Corrupt)?;
        }
    }
    let mut decoder = reader.into_decoder().map_err(corrupt)?;
    weigh(decoder.dimensions(), decoder.total_bytes())?;
    // A profile that cannot be read is no profile: the pixels are taken as sRGB.
    let icc = decoder.icc_profile().ok().flatten();
    let decoded = image::DynamicImage::from_decoder(decoder).map_err(corrupt)?;
    Ok((decoded, icc))
}

/// Refuse a picture of `width`×`height` whose decoder buffer is `buffer` bytes,
/// before either that buffer or its RGBA8 expansion is allocated (§15 D449).
/// The buffer may be twice the RGBA cap, for 16-bit RGBA. A paste asks it of
/// the clipboard's size before encoding anything.
pub fn weigh((width, height): (u32, u32), buffer: u64) -> Result<(), DecodeError> {
    if width > MAX_EDGE || height > MAX_EDGE {
        return Err(DecodeError::TooLarge { width, height });
    }
    if width == 0 || height == 0 {
        return Err(DecodeError::Corrupt);
    }
    let bytes = u64::from(width) * u64::from(height) * 4;
    if bytes > MAX_DECODED_BYTES || buffer > 2 * MAX_DECODED_BYTES {
        return Err(DecodeError::TooMuchPixelData {
            width,
            height,
            bytes,
        });
    }
    Ok(())
}

/// A conversion from a picture's own RGB profile to sRGB.
struct ToSrgb {
    eight: Arc<moxcms::Transform8BitExecutor>,
    sixteen: Arc<moxcms::Transform16BitExecutor>,
}

/// The conversion `icc` asks for, or `None` to take the pixels as they are: a
/// profile that does not parse, is not RGB, or draws sRGB already (every level
/// of a coarse probe within one of itself), so an sRGB-tagged picture decodes
/// as an untagged one does.
fn to_srgb(icc: &[u8]) -> Option<ToSrgb> {
    use moxcms::{ColorProfile, DataColorSpace, Layout, TransformOptions};
    let from = ColorProfile::new_from_slice(icc).ok()?;
    if from.color_space != DataColorSpace::Rgb {
        return None;
    }
    let srgb = ColorProfile::new_srgb();
    let options = TransformOptions::default();
    let eight = from
        .create_transform_8bit(Layout::Rgba, &srgb, Layout::Rgba, options)
        .ok()?;
    let probe: Vec<u8> = (0..17u32 * 17 * 17)
        .flat_map(|i| {
            let level = |k: u32| (k * 255 / 16) as u8;
            [level(i % 17), level(i / 17 % 17), level(i / 289), 255]
        })
        .collect();
    let mut out = vec![0u8; probe.len()];
    eight.transform(&probe, &mut out).ok()?;
    if probe.iter().zip(&out).all(|(a, b)| a.abs_diff(*b) <= 1) {
        return None;
    }
    let sixteen = from
        .create_transform_16bit(Layout::Rgba, &srgb, Layout::Rgba, options)
        .ok()?;
    Some(ToSrgb { eight, sixteen })
}

impl ToSrgb {
    /// `image` as straight-alpha sRGB RGBA8, alpha untouched. A 16-bit picture
    /// is converted at 16 bits a row at a time, so no wide copy of the whole is
    /// made past `MAX_DECODED_BYTES`' guard, and only then rounded to 8. Should
    /// the engine refuse, the pixels go through unconverted.
    fn apply(&self, image: image::DynamicImage) -> Vec<u8> {
        use image::DynamicImage as D;
        let width = image.width() as usize;
        // Each 16-bit layout's samples per pixel, and how one widens to RGBA.
        let wide: Option<(&[u16], usize)> = match &image {
            D::ImageRgba16(b) => Some((b.as_raw(), 4)),
            D::ImageRgb16(b) => Some((b.as_raw(), 3)),
            D::ImageLumaA16(b) => Some((b.as_raw(), 2)),
            D::ImageLuma16(b) => Some((b.as_raw(), 1)),
            _ => None,
        };
        if let Some((samples, n)) = wide {
            let mut out = Vec::with_capacity(samples.len() / n * 4);
            let (mut src, mut row) = (vec![0u16; width * 4], vec![0u16; width * 4]);
            for line in samples.chunks(width * n) {
                for (px, s) in src.chunks_mut(4).zip(line.chunks(n)) {
                    let (g, a) = (s[0], *s.last().unwrap_or(&u16::MAX));
                    px.copy_from_slice(&match n {
                        4 => [s[0], s[1], s[2], s[3]],
                        3 => [s[0], s[1], s[2], u16::MAX],
                        2 => [g, g, g, a],
                        _ => [g, g, g, u16::MAX],
                    });
                }
                if self.sixteen.transform(&src, &mut row).is_err() {
                    row.copy_from_slice(&src);
                }
                out.extend(row.iter().map(|v| ((u32::from(*v) + 128) / 257) as u8));
            }
            return out;
        }
        // A row at a time back into the buffer, so the picture is held once.
        let mut rgba = image.into_rgba8().into_raw();
        let mut row = vec![0u8; width * 4];
        for line in rgba.chunks_mut(width * 4) {
            if self.eight.transform(line, &mut row).is_ok() {
                line.copy_from_slice(&row);
            }
        }
        rgba
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    thread_local! {
        /// How many times `read` ran on this thread.
        pub(super) static READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    /// A truncated PNG labelled PNG is decoded once, not again by the hint;
    /// bytes whose signature says nothing still fall back to the hint.
    /// flip: `decode` retrying the hint on every `Corrupt` → fails at "once".
    #[test]
    fn a_picture_that_fails_to_decode_is_decoded_once() {
        let mut png = Vec::new();
        image::RgbaImage::from_pixel(64, 64, image::Rgba([1, 2, 3, 255]))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .expect("encode");
        png.truncate(png.len() / 2);
        READS.set(0);
        assert!(decode(&png, ImageFormat::Png).is_err());
        assert_eq!(READS.get(), 1, "once");
        READS.set(0);
        assert!(decode(&[0u8; 16], ImageFormat::Png).is_err());
        assert_eq!(
            READS.get(),
            2,
            "control: an unknown signature tries the hint"
        );
    }
}
