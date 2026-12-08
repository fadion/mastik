//! A pattern fill for the writers that have no pattern of their own (Penpot,
//! Sketch): its tiles over the filled layer's box, drawn by the CPU backend as
//! the canvas draws them, as a PNG the writer stretches over that box.

use mastik_core::kurbo::{Affine, Rect};
use mastik_core::pattern::PatternPaint;
use mastik_core::{Document, Resolved};
use mastik_render::{ImageStore, VelloCpuRenderer, Viewport};

/// How many picture pixels each unit of the box gets: twice, as a mesh's.
const DENSITY: f64 = 2.0;
/// The longest side a pattern's picture is drawn at.
const MAX_SIDE: u32 = 4096;

/// Pattern pictures for one export. The pictures a source may hold are decoded
/// once, on the first pattern, so an export with none decodes nothing.
#[derive(Default)]
pub struct Pictures {
    images: Option<ImageStore>,
}

impl Pictures {
    /// `p`'s picture as PNG bytes, with its size, for a unit box `unit_to_local`
    /// maps onto the filled layer's box. `None` when the source is gone (the
    /// canvas then draws nothing) or the box is empty. The pattern's opacity is
    /// left to the writer.
    pub fn png(
        &mut self,
        doc: &Document,
        res: &Resolved,
        p: &PatternPaint,
        unit_to_local: Affine,
    ) -> Option<(Vec<u8>, u32, u32)> {
        mastik_core::pattern::tile_box(doc, res, p.source)?;
        let cover = unit_to_local.transform_rect_bbox(Rect::new(0.0, 0.0, 1.0, 1.0));
        let (bw, bh) = (cover.width(), cover.height());
        if !(bw.is_finite() && bh.is_finite() && bw > 0.0 && bh > 0.0) {
            return None;
        }
        let side = f64::from(MAX_SIDE);
        let scale = DENSITY.min(side / bw).min(side / bh);
        let px = |v: f64| ((v * scale).ceil() as u32).clamp(1, MAX_SIDE);
        let vp = Viewport {
            view: cover,
            pixel_size: (px(bw), px(bh)),
        };
        let images = self.images.get_or_insert_with(|| {
            let mut store = crate::media::feed::store();
            store.prepare(doc);
            store
        });
        let (rgba, w, h) =
            VelloCpuRenderer::new().render_pattern_to_rgba(doc, res, &vp, images, p, cover);
        Some((crate::png::encode_rgba8(&rgba, w, h), w, h))
    }
}

/// A name for a picture's bytes, so a writer stores one picture once however
/// many fills draw it.
pub fn key(bytes: &[u8]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::hash::DefaultHasher::new();
    bytes.hash(&mut h);
    h.finish()
}
