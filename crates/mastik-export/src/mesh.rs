//! A mesh gradient for the writers that have no mesh of their own (SVG, and PDF
//! through it, CSS, Penpot, Sketch): the picture the canvas draws, as a PNG.

use mastik_core::kurbo::Affine;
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
    use base64::Engine as _;
    let (bytes, _, _) = png(m, unit_to_local);
    format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    )
}
