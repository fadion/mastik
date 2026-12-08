//! vello's image atlas: the one factor every picture is shrunk by so a page's
//! pictures fit it, and the side a mesh's picture takes there.

use super::*;

/// vello's image atlas at its largest, in pixels a side.
///
/// Upstream's private `MAX_ATLAS_SIZE` in `vello_encoding-0.9.0`, so a vello
/// upgrade can silently invalidate it (as [`crate::cpu::MAX_RASTER_SIDE`]). A
/// picture that does not fit is silently not drawn, so the canvas must arrange in
/// advance not to lose one (§15 D745).
pub const ATLAS_EDGE: u32 = 8192;

/// The most a picture is shrunk before the canvas gives up on fitting it.
///
/// Past it [`atlas_downscale`] stops looking and the drop happens after all.
pub const MAX_ATLAS_DOWNSCALE: u32 = 64;

/// Whether every one of `sizes` fits an atlas `side` pixels square.
///
/// A *shelf* packing, where vello uses a guillotine allocator. Shelf packing is
/// strictly worse, so "the shelf fits" implies "the guillotine fits". Tallest
/// first, or a short picture could open a shelf a tall one has to leave.
pub(super) fn fits_by_shelf(sizes: &[(u32, u32)], side: u32) -> bool {
    let mut v: Vec<(u32, u32)> = sizes.to_vec();
    v.sort_by_key(|s| std::cmp::Reverse(s.1));
    let (mut x, mut y, mut shelf) = (0u32, 0u32, 0u32);
    for (w, h) in v {
        if w > side || h > side {
            return false;
        }
        if x + w > side {
            y += shelf;
            x = 0;
            shelf = 0;
        }
        if y + h > side {
            return false;
        }
        x += w;
        shelf = shelf.max(h);
    }
    true
}

/// The one integer factor every picture is shrunk by before the GPU sees it, so
/// that the page's pictures fit the atlas.
///
/// Searches upward from 1, so a page that fits is untouched. One factor for all,
/// since per-picture factors disagree about sharpness and depend on placement
/// order. Integer, because [`reduced_by`] box-averages whole blocks.
pub fn atlas_downscale(sizes: &[(u32, u32)], side: u32) -> u32 {
    atlas_downscale_beside(sizes, &[], side)
}

/// [`atlas_downscale`] for `sizes` sharing the atlas with `fixed`, pictures the
/// factor does not shrink (meshes', sized by [`mesh_atlas_side`] instead).
pub fn atlas_downscale_beside(sizes: &[(u32, u32)], fixed: &[(u32, u32)], side: u32) -> u32 {
    (1..=MAX_ATLAS_DOWNSCALE)
        .find(|f| {
            let scaled: Vec<(u32, u32)> = sizes
                .iter()
                .map(|(w, h)| (w.div_ceil(*f).max(1), h.div_ceil(*f).max(1)))
                .chain(fixed.iter().copied())
                .collect();
            fits_by_shelf(&scaled, side)
        })
        .unwrap_or(MAX_ATLAS_DOWNSCALE)
}

/// The longest side a mesh's picture may take on the canvas when the document
/// holds `meshes` of them: [`crate::mesh::ATLAS_SIDE`] while they all fit a
/// quarter of the atlas at it, smaller once they do not, so meshes never crowd
/// out the photographs or each other.
pub fn mesh_atlas_side(meshes: usize) -> u32 {
    let (edge, band) = (ATLAS_EDGE, ATLAS_EDGE / 4);
    let mut side = crate::mesh::ATLAS_SIDE;
    while side > 8 && ((edge / side) as usize) * ((band / side) as usize) < meshes {
        side = side * 4 / 5;
    }
    side
}

/// The distinct mesh pictures `doc`'s fills and strokes paint, by
/// [`mastik_core::mesh::MeshGradient::picture_key`]. A mesh shared by many layers
/// counts once, which the picture cache shares while their sizes agree.
pub(super) fn mesh_count(doc: &Document) -> usize {
    let mut keys = rustc_hash::FxHashSet::default();
    for id in doc.node_ids() {
        let Some(node) = doc.get(id) else { continue };
        let paint = node.paint();
        for b in paint
            .fills
            .iter()
            .map(|f| &f.brush)
            .chain(paint.strokes.iter().map(|s| &s.brush))
        {
            if let Some(mastik_core::Brush::Mesh(m)) = b.literal() {
                keys.insert(m.picture_key());
            }
        }
    }
    keys.len()
}

impl ImageStore {
    /// The factor [`Self::atlas_pixels`] shrinks by — `1` when everything fits.
    ///
    /// `max(1)` because `Default` leaves the field at zero and an unprepared store
    /// must still answer "no reduction".
    pub fn atlas_factor(&self) -> u32 {
        self.atlas_factor.max(1)
    }

    /// The longest side a mesh's picture takes on the canvas, so the meshes the
    /// document holds fit the atlas beside its photographs.
    pub fn mesh_side(&self) -> u32 {
        match self.mesh_side {
            0 => crate::mesh::ATLAS_SIDE,
            s => s,
        }
    }

    /// [`Self::pixels`], shrunk to the page's share of vello's image atlas.
    ///
    /// The GPU backend's accessor, where the backends are meant to disagree (§15
    /// D745): vello silently draws nothing when a picture will not fit its atlas,
    /// while the CPU backend and `--svg` keep calling [`Self::pixels`].
    ///
    /// Applied to whatever buffer comes back, not the decode: reducing a preview
    /// again is one step softer until the slider stops. Returns the unreduced
    /// answer when [`reduced_by`] declines: better a picture that may not fit than
    /// none.
    pub fn atlas_pixels(&self, r: &mastik_core::ImageRef) -> Option<Pixels> {
        let px = self.pixels(r)?;
        let f = self.atlas_factor();
        if f < 2 {
            return Some(px);
        }
        let key = (px.data.data.id(), f);
        let mut cache = self.derived.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((data, to_source)) = cache.atlas.get(&key) {
            return Some(Pixels {
                data: data.clone(),
                // Composed, not replaced: a preview under an adjustment carries both.
                to_source: px.to_source * *to_source,
            });
        }
        let Some((data, to_source)) = reduced_by(&px.data, f) else {
            return Some(px);
        };
        cache.atlas.insert(key, (data.clone(), to_source));
        Some(Pixels {
            data,
            to_source: px.to_source * to_source,
        })
    }

    /// How many reduced copies the atlas cache holds.
    #[cfg(test)]
    pub(super) fn atlas_len(&self) -> usize {
        let cache = self.derived.lock().unwrap_or_else(|e| e.into_inner());
        cache.atlas.len()
    }
}
