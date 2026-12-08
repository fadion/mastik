//! A mesh gradient for the writers that have no mesh of their own (SVG, and PDF
//! through it, CSS, Penpot, Sketch): the picture the canvas draws, as a PNG.

use mastik_core::kurbo::{Affine, Rect};
use mastik_core::mesh::MeshGradient;

/// What every writer reports when it writes a mesh as its picture.
pub const AS_PICTURE: &str = "a mesh gradient, as a picture";

/// How many picture pixels a writer gives each unit of the frame: twice, so the
/// picture stays smooth on a high-density screen.
const DENSITY: f64 = 2.0;

/// The mesh's picture as PNG bytes, with its size, for a unit box `unit_to_local`
/// maps onto the frame. Sized as the export renderer sizes it at twice the frame,
/// so a writer's picture is the canvas's; the opacity is left to the writer.
pub fn png(m: &MeshGradient, unit_to_local: Affine) -> (Vec<u8>, u32, u32) {
    let (w, h) = mastik_render::mesh::picture_size(
        Affine::scale(DENSITY) * unit_to_local,
        mastik_render::mesh::SOURCE_SIDE,
    );
    let pixels = mastik_render::mesh::picture(m, w, h);
    (crate::png::encode_rgba8(pixels.data.data(), w, h), w, h)
}

/// [`png()`] as a `data:` URL, for a writer that embeds its pictures.
pub fn data_url(m: &MeshGradient, unit_to_local: Affine) -> String {
    let (bytes, _, _) = png(m, unit_to_local);
    as_data_url(&bytes)
}

/// The mesh's picture over `frame` grown by `pad` on every side, each pixel
/// past the frame taking its nearest edge's colour as the canvas's sampler
/// pads: a `data:` URL and the rectangle it covers, for a writer whose
/// pattern would otherwise tile round past the frame (a stroke's outer half).
pub fn padded_data_url(m: &MeshGradient, frame: Rect, pad: f64) -> (String, Rect) {
    let unit = mastik_core::mesh::framing(frame).transform;
    let (w, h) = mastik_render::mesh::picture_size(
        Affine::scale(DENSITY) * unit,
        mastik_render::mesh::SOURCE_SIDE,
    );
    let pixels = mastik_render::mesh::picture(m, w, h);
    let (fw, fh) = (frame.width(), frame.height());
    if !(pad > 0.0 && pad.is_finite() && fw > 0.0 && fh > 0.0) {
        let png = crate::png::encode_rgba8(pixels.data.data(), w, h);
        return (as_data_url(&png), frame);
    }
    // Whole pixels each side, the rectangle grown by exactly what they cover.
    let px = |side: f64, n: u32| (pad / side * f64::from(n)).ceil().min(4096.0) as u32;
    let (px_x, px_y) = (px(fw, w), px(fh, h));
    let (pw, ph) = (w + 2 * px_x, h + 2 * px_y);
    let from = pixels.data.data();
    let mut out = Vec::with_capacity((pw * ph * 4) as usize);
    for y in 0..ph {
        let sy = y.saturating_sub(px_y).min(h - 1);
        for x in 0..pw {
            let sx = x.saturating_sub(px_x).min(w - 1);
            let at = ((sy * w + sx) * 4) as usize;
            out.extend_from_slice(&from[at..at + 4]);
        }
    }
    let (gx, gy) = (
        fw * f64::from(px_x) / f64::from(w),
        fh * f64::from(px_y) / f64::from(h),
    );
    let png = crate::png::encode_rgba8(&out, pw, ph);
    (as_data_url(&png), frame.inflate(gx, gy))
}

fn as_data_url(png: &[u8]) -> String {
    use base64::Engine as _;
    format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(png)
    )
}
