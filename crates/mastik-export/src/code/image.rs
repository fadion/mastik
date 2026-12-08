//! Image fills as `background` layers, and the picture files they link to.
//!
//! A layer reads its framing off `ImageRef::framing`, so the four modes land
//! where the canvas puts them: Fill and Fit are `cover` and `contain`, Crop and
//! Tile an exact size and position. What CSS cannot do to a background — turn or
//! mirror it — is baked into the file instead, which is the original bytes
//! whenever nothing needed baking.

use super::css::px;
use super::dom::slug;
use mastik_core::kurbo::{Rect, Size};
use mastik_core::peniko::{Extend, ImageQuality};
use mastik_core::{Document, ImageBrush, ImageFit, ImageFormat, ImageOrient, ImageRef};

/// An image fill CSS can draw: its `background` layer and the file it needs.
pub(crate) struct Layer {
    pub css: String,
    pub path: String,
    /// Nearest-neighbour sampling, which the element asks for as a whole.
    pub pixelated: bool,
}

/// `brush` as a background layer on a `size` box, or why CSS cannot draw it.
pub(crate) fn layer(doc: &Document, brush: &ImageBrush, size: Size) -> Result<Layer, String> {
    let r = &brush.image;
    let entry = doc.image(&r.id).ok_or("a missing picture")?;
    if entry.is_linked() {
        return Err("a linked picture".into());
    }
    // What draws, not what the file keeps: picked duotone ends at amount 0 draw nothing.
    if r.adjust.pipeline().is_some() {
        return Err("a picture with colour adjustments".into());
    }
    // CSS has no opacity for one background layer.
    if brush.sampler.alpha < 1.0 {
        return Err("a picture fill under 100%".into());
    }
    // The file carries the orientation, so the framing is the oriented picture's.
    let (iw, ih) = r.oriented_size(entry.width, entry.height);
    let upright = ImageRef {
        orient: ImageOrient::IDENTITY,
        ..r.clone()
    };
    let frame = Rect::from_origin_size((0.0, 0.0), size);
    let framing = upright.framing(frame, iw.round() as u32, ih.round() as u32);
    let [a, b, c, d, e, f] = framing.transform.as_coeffs();
    if b != 0.0 || c != 0.0 || a <= 0.0 || d <= 0.0 {
        return Err("a picture CSS cannot frame".into());
    }
    let (w, h) = (iw * a, ih * d);
    // Past the picture's edge the canvas smears its last pixels, which CSS cannot.
    let tol = 1e-6;
    if framing.extend == Extend::Pad
        && framing.clip.is_none()
        && (e > tol || f > tol || e + w < size.width - tol || f + h < size.height - tol)
    {
        return Err("a crop reaching past the picture".into());
    }
    let path = path_of(r, entry.format);
    let place = match r.fit {
        ImageFit::Fill => "center / cover no-repeat".to_string(),
        ImageFit::Fit => "center / contain no-repeat".to_string(),
        ImageFit::Crop => format!("{} {} / {} {} no-repeat", px(e), px(f), px(w), px(h)),
        ImageFit::Tile => format!("{} {} / {} {} repeat", px(e), px(f), px(w), px(h)),
    };
    Ok(Layer {
        css: format!("url(\"{path}\") {place}"),
        path,
        pixelated: brush.sampler.quality == ImageQuality::Low,
    })
}

/// A video fill as a `<video>` plays it: its file, its poster's, and where it
/// sits in a `size` box.
pub(crate) struct Video {
    pub src: String,
    pub poster: String,
    pub place: VideoPlace,
}

/// How a `<video>` is framed: `object-fit` across the whole box, or an exact
/// rectangle in it (left, top, width, height), clipped to the box.
pub(crate) enum VideoPlace {
    Cover,
    Contain,
    Exact(Rect),
}

/// `brush`, a video fill, as a [`Video`], or why it stays its poster: a
/// `<video>` cannot tile or turn. Answers `None` for anything but a video.
pub(crate) fn video(
    doc: &Document,
    brush: &ImageBrush,
    size: Size,
) -> Option<Result<Video, String>> {
    let r = &brush.image;
    let entry = doc.image(&r.id).filter(|e| e.format.is_video())?;
    let poster = match layer(doc, brush, size) {
        Ok(l) => l.path,
        Err(why) => return Some(Err(why)),
    };
    if r.orient != ImageOrient::IDENTITY {
        return Some(Err("a turned video".into()));
    }
    let place = match r.fit {
        ImageFit::Fill => VideoPlace::Cover,
        ImageFit::Fit => VideoPlace::Contain,
        ImageFit::Tile => return Some(Err("a tiled video".into())),
        ImageFit::Crop => {
            let frame = Rect::from_origin_size((0.0, 0.0), size);
            let framing = r.framing(frame, entry.width, entry.height);
            let [a, _, _, d, e, f] = framing.transform.as_coeffs();
            let (w, h) = (f64::from(entry.width) * a, f64::from(entry.height) * d);
            VideoPlace::Exact(Rect::from_origin_size((e, f), (w, h)))
        }
    };
    let mut name = slug(&r.id.0);
    if name.is_empty() {
        name = "video".into();
    }
    Some(Ok(Video {
        src: format!("assets/{name}.{}", entry.format.extension()),
        poster,
        place,
    }))
}

/// The file an inline SVG links `r`'s picture to, upright as the SVG writer's
/// payload is (its pattern turns it), and the bytes for it: a video's at `r`'s
/// poster. `None` for a linked or missing picture, which the writer leaves as
/// it is.
pub(crate) fn payload(doc: &Document, r: &ImageRef) -> Option<(String, Vec<u8>)> {
    let entry = doc.image(&r.id).filter(|e| !e.is_linked())?;
    let mut upright = ImageRef::new(r.id.clone());
    upright.poster = r.poster;
    Some((path_of(&upright, entry.format), file(doc, &upright)?))
}

/// Where a picture's file goes: one per image, orientation and baked poster, so
/// two fills of one picture share it.
fn path_of(r: &ImageRef, format: ImageFormat) -> String {
    let mut name = slug(&r.id.0);
    if name.is_empty() {
        name = "picture".into();
    }
    let o = r.orient;
    if o != ImageOrient::IDENTITY {
        name.push_str(&format!(
            "-r{}{}",
            o.quarters(),
            if o.mirrored { "m" } else { "" }
        ));
    }
    // A baked moving picture is its poster, which another use may pick apart.
    if needs_bake(r, format) && r.poster > 0.0 {
        name.push_str(&format!("-p{}", (r.poster * 1000.0).round()));
    }
    let ext = if needs_bake(r, format) {
        "png"
    } else {
        format.extension()
    };
    format!("assets/{name}.{ext}")
}

/// Whether the stored bytes cannot be shipped as they are: a turned or mirrored
/// picture, or a video, which a `background` cannot play and so is its poster.
/// A GIF ships as itself, so a moving one plays in the browser as on the
/// canvas; turned, it is baked at its poster.
fn needs_bake(r: &ImageRef, format: ImageFormat) -> bool {
    r.orient != ImageOrient::IDENTITY || format.is_video()
}

/// The file at [`Layer::path`]: the stored bytes, or the decoded picture turned
/// as `r` says and written as PNG. `None` when the bytes do not decode.
pub(crate) fn file(doc: &Document, r: &ImageRef) -> Option<Vec<u8>> {
    let entry = doc.image(&r.id)?;
    let bytes = entry.bytes()?;
    if !needs_bake(r, entry.format) {
        return Some(bytes.to_vec());
    }
    // The canvas's decode, so a picture's colour profile is converted before the
    // PNG, which carries none, is written.
    let mut img = match mastik_render::images::decode_frames(bytes, entry.format) {
        _ if entry.format.is_video() => crate::media::clip::poster(bytes, r.poster).ok()?,
        Some(m) => {
            let f = m.frame(m.index_at(r.poster))?;
            image::RgbaImage::from_raw(f.width, f.height, f.data.data().to_vec())?
        }
        None => {
            let d = mastik_render::images::decode(bytes, entry.format).ok()?;
            image::RgbaImage::from_raw(d.width, d.height, d.data.data().to_vec())?
        }
    };
    // Mirror first, then the clockwise quarter turns, as `ImageOrient` reads.
    if r.orient.mirrored {
        img = image::imageops::flip_horizontal(&img);
    }
    for _ in 0..r.orient.quarters() {
        img = image::imageops::rotate90(&img);
    }
    Some(crate::png::encode_rgba8(
        img.as_raw(),
        img.width(),
        img.height(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use mastik_core::{ImageEntry, ImageId, ImageSource, Operation, Transaction};

    /// Picked duotone ends at amount 0 draw nothing, so the picture is a plain
    /// background; a raised amount is refused with its reason.
    /// flip: `layer` testing `is_default` → fails at "unadjusted".
    #[test]
    fn duotone_colours_at_zero_are_no_adjustment() {
        let id = ImageId("p".into());
        let mut doc = Document::new(mastik_core::IdSource::new(1).mint());
        doc.apply(&Transaction(vec![Operation::AddImage {
            id: id.clone(),
            entry: ImageEntry {
                source: ImageSource::Embedded(vec![0u8; 4].into()),
                format: ImageFormat::Png,
                width: 2,
                height: 2,
            },
        }]))
        .unwrap();
        let mut image = ImageRef::new(id);
        image.adjust.duotone_light = mastik_core::peniko::Color::from_rgb8(255, 0, 0);
        let mut brush = ImageBrush {
            image,
            sampler: Default::default(),
        };
        let size = Size::new(10.0, 10.0);
        assert!(
            !brush.image.adjust.is_default(),
            "the fixture: a picked end"
        );
        assert!(layer(&doc, &brush, size).is_ok(), "unadjusted");
        brush.image.adjust.duotone = 0.5;
        assert_eq!(
            layer(&doc, &brush, size).err().as_deref(),
            Some("a picture with colour adjustments")
        );
    }

    /// A mirrored Display P3 picture is written as the PNG the canvas draws: its
    /// colour converted to sRGB, since the PNG carries no profile.
    /// flip: `file` decoding with `image::load_from_memory` → fails at the colour.
    #[test]
    fn a_baked_picture_is_converted_from_its_profile() {
        let mut bytes = Vec::new();
        {
            let mut info = png::Info::with_size(1, 1);
            info.color_type = png::ColorType::Rgb;
            info.bit_depth = png::BitDepth::Eight;
            let p3 = moxcms::ColorProfile::new_display_p3().encode().unwrap();
            info.icc_profile = Some(p3.into());
            let enc = png::Encoder::with_info(&mut bytes, info).unwrap();
            enc.write_header()
                .unwrap()
                .write_image_data(&[204, 77, 51])
                .unwrap();
        }
        let id = ImageId("p3".into());
        let mut doc = Document::new(mastik_core::IdSource::new(1).mint());
        doc.apply(&Transaction(vec![Operation::AddImage {
            id: id.clone(),
            entry: ImageEntry {
                source: ImageSource::Embedded(bytes.into()),
                format: ImageFormat::Png,
                width: 1,
                height: 1,
            },
        }]))
        .unwrap();
        let mut r = ImageRef::new(id);
        r.orient.mirrored = true;
        let out = file(&doc, &r).expect("baked");
        let px = image::load_from_memory(&out)
            .unwrap()
            .into_rgba8()
            .into_raw();
        assert!(
            px[..3]
                .iter()
                .zip([221u8, 64, 37])
                .all(|(a, b)| a.abs_diff(b) <= 2),
            "{px:?}"
        );
    }
}
