//! Reduced copies of a picture: the box-averaged reductions previews, the atlas
//! and thumbnails draw from, and the square thumbnail the chrome shows.

use super::*;

/// The shortest a scrub preview's long edge is allowed to get — a **floor**, not
/// a ceiling (see [`reduced`]).
///
/// The reduction is by a whole factor, so a preview's long edge lands between this
/// and twice it, and a picture under twice this is not reduced at all — unless
/// that leaves it over [`PREVIEW_PIXELS`], which wins.
pub const PREVIEW_EDGE: u32 = 1024;

/// The most pixels a scrub preview holds. The adjust pass runs on the frame at
/// about 6 ns a pixel, so this keeps a slider's preview near 12 ms; a 4032×3024
/// phone photo, left at 2016×1512 by the edge floor alone, costs 18 ms.
pub const PREVIEW_PIXELS: u64 = 2_000_000;

/// The scrub preview of `src`: [`reduced`] at [`PREVIEW_EDGE`], by a larger
/// whole factor where that still leaves more than [`PREVIEW_PIXELS`].
pub(super) fn preview_reduced(src: &ImageData) -> Option<(ImageData, Affine)> {
    let (w, h) = (u64::from(src.width), u64::from(src.height));
    let mut f = (src.width.max(src.height) / PREVIEW_EDGE).max(1);
    while w.div_ceil(u64::from(f)) * h.div_ceil(u64::from(f)) > PREVIEW_PIXELS {
        f += 1;
    }
    reduced_by(src, f)
}

/// The long edge a picture is reduced to **once**, before any thumbnail is cut
/// out of it.
///
/// [`reduced`] reads every source pixel, so doing it per thumbnail would run a
/// full box filter each frame of a scrub (a new [`ThumbKey`] per frame). 128
/// leaves headroom over a row's twenty points at 300% scaling and centre-cropped
/// 16:9. At 64 KB a picture it rides on the decode cache's eviction.
pub const THUMB_BASE: u32 = 128;

/// What a thumbnail's pixels depend on, so the chrome can cache a texture
/// without knowing how any of it is spelled.
///
/// Every field is one the drawing changes with. The framing *mode* is absent
/// because a thumbnail has no box but its own square. Opaque, so [`Self::of`] owns
/// normalizing `-0.0`.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct ThumbKey {
    id: ImageId,
    adjust: AdjustKey,
    /// `ImageOrient` is not `Hash`; these are the two fields read, through
    /// `quarters()` so a hand-written `4` keys as the `0` it draws as.
    orient: (u8, bool),
    crop: [u64; 4],
    /// A moving picture's poster, as bits; a still's draws the same at any.
    poster: u64,
    /// Device pixels, not points, so display scale changes the key and the
    /// caller's stale sweep collects the old size.
    edge: u32,
}

impl ThumbKey {
    /// The key `r` draws under at `edge` device pixels.
    pub fn of(r: &ImageRef, edge: u32) -> Self {
        Self {
            id: r.id.clone(),
            // The neutral adjustment collapses to one key, not to its own bits:
            // `-0.0` and `0.0` differ in bits, so keying on them would give one
            // drawing two textures that never hit.
            adjust: match r.adjust.pipeline() {
                Some(_) => AdjustKey::of(&r.adjust),
                None => AdjustKey([0; ImageAdjust::KEY_LEN]),
            },
            orient: (r.orient.quarters(), r.orient.mirrored),
            crop: [r.crop.x0, r.crop.y0, r.crop.x1, r.crop.y1].map(f64::to_bits),
            // `+ 0.0` folds `-0.0` into the `0.0` it draws as.
            poster: (r.poster + 0.0).to_bits(),
            edge,
        }
    }
}

impl ImageStore {
    /// A square thumbnail of what `r` shows, `edge` device pixels on a side, in
    /// the same straight-alpha RGBA8 [`Self::get`] answers in.
    ///
    /// Deliberately not [`Self::pixels`]: that notes an ask, and repeating it
    /// builds the full-resolution buffer ([`SETTLED_FRAMES`]) and holds
    /// [`Self::wants_frame`] true, wasted on a twenty-pixel chip. This touches
    /// neither clock.
    ///
    /// Reduce, then adjust, the opposite order to the canvas; the nonlinear tone
    /// curve makes them differ, invisibly at this size, and the pass runs over
    /// hundreds of pixels instead of millions. Orientation and crop apply; the
    /// framing mode does not, giving a **centre-crop** (see [`square_of`]).
    ///
    /// `None` for a picture the store cannot draw, as [`Self::get`] (§15 D179).
    pub fn thumbnail(&self, r: &ImageRef, edge: u32) -> Option<ImageData> {
        if edge == 0 {
            return None;
        }
        let base = self.entries.get(&r.id)?;
        // A moving picture's thumbnail is its poster, never the frame playing:
        // a video whose poster does not decode shows its first frame.
        let poster = (base.video.as_ref()).map(|v| {
            self.video_poster(&r.id, v, r.poster)
                .unwrap_or_else(|| v.first.clone())
        });
        let (frame, source) = match (base.frames_at(r.poster), &poster) {
            (Some(m), _) => {
                let i = m.index_at(r.poster);
                (i, &m.frames[i])
            }
            // A video's poster keys by its moment, there being no frame list.
            (None, Some(p)) => (r.poster.to_bits() as usize, p),
            (None, None) => (0, &base.data),
        };
        let small = {
            let mut cache = self.derived.lock().unwrap_or_else(|e| e.into_inner());
            let key = (r.id.clone(), frame);
            match cache.thumb_base.get(&key) {
                Some(d) => d.clone(),
                None => {
                    // `reduced` declines a picture under twice `THUMB_BASE`,
                    // which is already small enough to cut from directly.
                    let d = reduced(source, THUMB_BASE).map_or_else(|| source.clone(), |(d, _)| d);
                    cache.thumb_base.insert(key, d.clone());
                    d
                }
            }
        };
        if base.moving() || base.video.is_some() {
            return square_of(&small, r, edge);
        }
        // The lock is released before the sampling, the one part that is not a
        // hash lookup.
        let square = square_of(&small, r, edge)?;
        Some(match r.adjust.pipeline() {
            Some(p) => adjusted_data(&square, &p),
            None => square,
        })
    }
}

/// `src` reduced by the largest whole factor that still leaves its long edge at
/// or above `edge`, with the map from the reduced grid back onto the source's —
/// or [`None`] when no such factor exists, which is every picture under twice
/// `edge`.
///
/// `edge` is a floor, not a ceiling: the factor is `long_edge / edge` rounded
/// down, so the result lies between `edge` and `2·edge`. Rounding up would halve a
/// 1200-pixel photograph.
///
/// A box average in premultiplied space, converted back: straight-alpha averaging
/// would let transparent pixels' arbitrary colour darken soft edges. The map back
/// is computed from the actual dimensions, not the factor, since the last row and
/// column of blocks are short when the factor does not divide the size.
pub(super) fn reduced(src: &ImageData, edge: u32) -> Option<(ImageData, Affine)> {
    let (w, h) = (src.width, src.height);
    if edge == 0 {
        return None;
    }
    // Integer division, so `edge` is a floor: a picture merely over it is left
    // alone. The atlas budget needs a cap, so it calls `reduced_by` directly.
    let f = w.max(h) / edge;
    if f < 2 {
        return None;
    }
    reduced_by(src, f)
}

/// [`reduced`] at a factor the caller has already chosen.
///
/// Split out for the atlas budget (§15 D745), which needs a cap where `reduced`'s
/// `edge` is a floor: `reduced(src, 8192)` answers `None` for 9504 pixels.
pub(super) fn reduced_by(src: &ImageData, f: u32) -> Option<(ImageData, Affine)> {
    let (w, h) = (src.width, src.height);
    let bytes = src.data.data();
    if f < 2 || src.format != PenikoFormat::Rgba8 || bytes.len() < (w * h * 4) as usize {
        return None;
    }
    let (pw, ph) = (w.div_ceil(f).max(1), h.div_ceil(f).max(1));
    let mut out = Vec::with_capacity((pw * ph * 4) as usize);
    for by in 0..ph {
        for bx in 0..pw {
            let (mut sr, mut sg, mut sb, mut sa, mut n) = (0u64, 0u64, 0u64, 0u64, 0u64);
            for y in by * f..((by + 1) * f).min(h) {
                for x in bx * f..((bx + 1) * f).min(w) {
                    let i = ((y * w + x) * 4) as usize;
                    let a = bytes[i + 3] as u64;
                    sr += bytes[i] as u64 * a;
                    sg += bytes[i + 1] as u64 * a;
                    sb += bytes[i + 2] as u64 * a;
                    sa += a;
                    n += 1;
                }
            }
            let n = n.max(1);
            let (r, g, b) = match sa {
                0 => (0, 0, 0),
                _ => (
                    ((sr + sa / 2) / sa) as u8,
                    ((sg + sa / 2) / sa) as u8,
                    ((sb + sa / 2) / sa) as u8,
                ),
            };
            out.extend([r, g, b, ((sa + n / 2) / n) as u8]);
        }
    }
    Some((
        ImageData {
            data: Blob::new(Arc::new(out)),
            format: src.format,
            alpha_type: src.alpha_type,
            width: pw,
            height: ph,
        },
        Affine::scale_non_uniform(w as f64 / pw as f64, h as f64 / ph as f64),
    ))
}

/// The centre square of what `r` frames, cut out of `src` at `edge` pixels a
/// side.
///
/// `src` is already reduced to [`THUMB_BASE`], so the box average runs over a few
/// source pixels per output, alpha-weighted as in [`reduced`]. Centre-crop, not
/// fit: a fitted 16:9 photograph is a sliver.
fn square_of(src: &ImageData, r: &ImageRef, edge: u32) -> Option<ImageData> {
    let (bw, bh) = (src.width, src.height);
    let bytes = src.data.data();
    if src.format != PenikoFormat::Rgba8 || bytes.len() < (bw * bh * 4) as usize {
        return None;
    }
    let (q, mirrored) = (r.orient.quarters(), r.orient.mirrored);
    // The picture as the orientation leaves it: an odd number of quarter turns
    // trades the axes, and `crop` is normalized to this, not the source (§5.5a).
    let (ow, oh) = match q % 2 {
        1 => (bh, bw),
        _ => (bw, bh),
    };
    let (fow, foh) = (f64::from(ow), f64::from(oh));
    // Clamped rather than refused: coordinates outside `0..1` sample the edge
    // pixel in core too (`Extend::Pad`).
    let x0 = r.crop.x0.min(r.crop.x1).clamp(0.0, 1.0) * fow;
    let x1 = r.crop.x0.max(r.crop.x1).clamp(0.0, 1.0) * fow;
    let y0 = r.crop.y0.min(r.crop.y1).clamp(0.0, 1.0) * foh;
    let y1 = r.crop.y0.max(r.crop.y1).clamp(0.0, 1.0) * foh;
    // A rectangle with no pixels shows the whole picture: an empty thumbnail would
    // read as a broken image.
    let (x0, x1, y0, y1) = match (x1 - x0 >= 1.0, y1 - y0 >= 1.0) {
        (true, true) => (x0, x1, y0, y1),
        _ => (0.0, fow, 0.0, foh),
    };
    let side = (x1 - x0).min(y1 - y0);
    let (sx, sy) = (x0 + (x1 - x0 - side) / 2.0, y0 + (y1 - y0 - side) / 2.0);
    let step = side / f64::from(edge);
    let mut out = Vec::with_capacity((edge * edge * 4) as usize);
    for py in 0..edge {
        for px in 0..edge {
            let (fx, fy) = (sx + f64::from(px) * step, sy + f64::from(py) * step);
            // At least one whole source pixel per block: a crop tighter than the
            // thumbnail is a zoom, where `ceil` alone would equal `floor` and the
            // loop below would average nothing.
            let ix0 = (fx.floor().max(0.0) as u32).min(ow - 1);
            let iy0 = (fy.floor().max(0.0) as u32).min(oh - 1);
            let ix1 = ((fx + step).ceil().max(0.0) as u32).clamp(ix0 + 1, ow);
            let iy1 = ((fy + step).ceil().max(0.0) as u32).clamp(iy0 + 1, oh);
            let (mut sr, mut sg, mut sb, mut sa, mut n) = (0u64, 0u64, 0u64, 0u64, 0u64);
            for oy in iy0..iy1 {
                for ox in ix0..ix1 {
                    let (bx, by) = un_orient(ox, oy, bw, bh, q, mirrored);
                    let i = ((by * bw + bx) * 4) as usize;
                    let a = u64::from(bytes[i + 3]);
                    sr += u64::from(bytes[i]) * a;
                    sg += u64::from(bytes[i + 1]) * a;
                    sb += u64::from(bytes[i + 2]) * a;
                    sa += a;
                    n += 1;
                }
            }
            let n = n.max(1);
            let (red, green, blue) = match sa {
                0 => (0, 0, 0),
                _ => (
                    ((sr + sa / 2) / sa) as u8,
                    ((sg + sa / 2) / sa) as u8,
                    ((sb + sa / 2) / sa) as u8,
                ),
            };
            out.extend([red, green, blue, ((sa + n / 2) / n) as u8]);
        }
    }
    Some(ImageData {
        data: Blob::new(Arc::new(out)),
        format: src.format,
        alpha_type: src.alpha_type,
        width: edge,
        height: edge,
    })
}

/// Which source pixel the *oriented* picture's `(ox, oy)` comes from.
///
/// `(bw, bh)` are the **source's** dimensions; the caller holds the oriented
/// ones, which trade places for an odd `q`.
///
/// The inverse of `ImageOrient`'s composition — mirror first, then `q` quarter
/// turns clockwise. The forward maps are `(mx, my)` to `(bh-1-my, mx)`,
/// `(bw-1-mx, bh-1-my)` and `(my, bw-1-mx)` for one to three turns; the arms are
/// those solved for `(mx, my)`. The forward map for one turn is the inverse for
/// three, so writing it here turns every picture the wrong way.
fn un_orient(ox: u32, oy: u32, bw: u32, bh: u32, q: u8, mirrored: bool) -> (u32, u32) {
    let (mx, my) = match q % 4 {
        1 => (oy, bh - 1 - ox),
        2 => (bw - 1 - ox, bh - 1 - oy),
        3 => (bw - 1 - oy, ox),
        _ => (ox, oy),
    };
    (if mirrored { bw - 1 - mx } else { mx }, my)
}
