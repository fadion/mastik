//! Adjusted pixels: a picture with an [`ImageAdjust`] applied, previewed small
//! while a slider moves and promoted to full resolution off the frame once it
//! stands still, under a budget of its own; and the tone histograms.

use super::*;

/// Adjusted pixels held before the least recently asked-for are dropped.
///
/// A separate ceiling from [`DECODED_BYTES`]: every one of these is recomputable
/// from a decode, so this is a working-set bound and eviction costs a recompute.
pub const ADJUSTED_BYTES: usize = 256 * 1024 * 1024;

/// How many consecutive frames an adjustment has to stand still before its
/// full-resolution buffer is built.
///
/// Two, not one: the same adjustment asked twice running is what a released
/// slider looks like; one frame would spend a full pass on every scrubbed value.
pub(super) const SETTLED_FRAMES: u64 = 2;

/// One picture with one set of adjustments applied to it.
pub(super) struct Derived {
    pub(super) data: ImageData,
    /// Kept so a promotion can redo the work at full resolution without
    /// rebuilding an [`ImageAdjust`] out of the key's bit patterns.
    pub(super) pipeline: AdjustPipeline,
    pub(super) to_source: Affine,
    /// Whether `data` is the picture at its own size rather than a preview.
    pub(super) full: bool,
    pub(super) bytes: usize,
    /// The clock of the most recent frame that asked for this, and of the frame
    /// that asked before it (see [`SETTLED_FRAMES`]).
    ///
    /// `None` rather than zero for "no frame before": a sentinel 0 collides with
    /// clock 0.
    pub(super) asked: u64,
    pub(super) asked_before: Option<u64>,
}

impl Derived {
    pub(super) fn note_ask(&mut self, clock: u64) {
        if self.asked != clock {
            self.asked_before = Some(self.asked);
            self.asked = clock;
        }
    }

    pub(super) fn pixels(&self) -> Pixels {
        Pixels {
            data: self.data.clone(),
            to_source: self.to_source,
        }
    }
}

/// A full-resolution buffer being built off the frame, for the derived entry
/// `key`: a full pass over a large photograph takes a sixth of a second or more,
/// which on the frame's thread is that long a freeze.
pub(super) struct Promotion {
    pub(super) key: (ImageId, AdjustKey),
    /// The atlas factor when it was started, which its reduced copy was cut at.
    factor: u32,
    worker: std::thread::JoinHandle<Promoted>,
}

/// What a [`Promotion`] hands back: the picture at its own size and, under an
/// atlas factor of 2 or more, that buffer already reduced for the GPU, since
/// [`ImageStore::atlas_pixels`] would otherwise make the same pass on the frame.
struct Promoted {
    data: ImageData,
    atlas: Option<(ImageData, Affine)>,
}

/// The adjustment's numbers as bits ([`ImageAdjust::key_bits`]) — an
/// [`ImageAdjust`] is `f32`s and so is neither `Eq` nor `Hash`, and a cache key has
/// to be both.
///
/// Bitwise comparison is safe because the neutral value never reaches this:
/// [`ImageAdjust::pipeline`] answers `None` for it, resolving `-0.0` vs `0.0`.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub(super) struct AdjustKey(pub(super) [u32; ImageAdjust::KEY_LEN]);

impl AdjustKey {
    pub(super) fn of(a: &ImageAdjust) -> Self {
        Self(a.key_bits())
    }
}

#[derive(Default)]
pub(super) struct Adjusted {
    pub(super) entries: FxHashMap<(ImageId, AdjustKey), Derived>,
    /// One reduced copy per picture, shared by every adjustment of it.
    pub(super) small: FxHashMap<ImageId, (ImageData, Affine)>,
    /// One picture reduced to [`THUMB_BASE`], shared by every thumbnail of it.
    /// Keyed by picture and frame (`0` for a still), so a scrub's new
    /// [`ThumbKey`] each frame never recomputes it.
    pub(super) thumb_base: FxHashMap<(ImageId, usize), ImageData>,
    /// One picture reduced to the atlas budget's factor (§15 D745).
    ///
    /// Keyed by the *blob's* id, not the picture's: the buffer
    /// [`ImageStore::pixels`] returns may be the decode, a preview or an adjusted
    /// copy (vello keys its atlas the same way). [`ImageStore::prepare`] drops
    /// entries at any factor but the current one.
    pub(super) atlas: FxHashMap<(u64, u32), (ImageData, Affine)>,
}

impl ImageStore {
    /// Whether a derived buffer for `r` is held, without building one as
    /// `Self::pixels` would.
    #[cfg(test)]
    pub(super) fn holds_derived(&self, r: &ImageRef) -> bool {
        let key = (r.id.clone(), AdjustKey::of(&r.adjust));
        let cache = self.derived.lock().unwrap_or_else(|e| e.into_inner());
        cache.entries.contains_key(&key)
    }

    /// Shrink the derived-buffer budget, for a test that would otherwise have to
    /// build 256 MB of pixels to reach it.
    #[cfg(test)]
    pub(super) fn set_derived_budget(&mut self, bytes: usize) {
        self.derived_budget = bytes;
    }

    /// Start building the full-resolution answer for an adjustment that has
    /// stood still, on a worker; [`Self::land_promotion`] swaps it in for the
    /// preview on a later frame, which goes on drawing the preview meanwhile.
    ///
    /// Runs off the two previous frames' asks (see [`SETTLED_FRAMES`]). The
    /// pipeline comes from the entry, since the previewed value may be an override
    /// the document never saw. One at a time; one whose value the last frame did
    /// not draw (the slider moved on) is let go, its thread left to finish unheard.
    /// The pick is sorted so the order is not a hash order.
    pub(super) fn promote_settled(&mut self) {
        let clock = self.clock;
        if clock < SETTLED_FRAMES {
            return;
        }
        let cache = self.derived.get_mut().unwrap_or_else(|e| e.into_inner());
        // Still wanted while the last frame drew its value.
        if self.promotion.as_ref().is_some_and(|p| {
            cache
                .entries
                .get(&p.key)
                .is_some_and(|d| d.asked + 1 == clock)
        }) {
            return;
        }
        let due: Option<((ImageId, AdjustKey), AdjustPipeline)> = cache
            .entries
            .iter()
            .filter(|(_, d)| {
                // Asked on the previous frame and the one before it.
                !d.full && d.asked + 1 == clock && d.asked_before == Some(clock - SETTLED_FRAMES)
            })
            .min_by(|a, b| a.0.cmp(b.0))
            .map(|(k, d)| (k.clone(), d.pipeline));
        let Some((key, pipeline)) = due else {
            return;
        };
        let Some(base) = self.entries.get(&key.0) else {
            return;
        };
        let source = base.data.clone();
        let factor = self.atlas_factor();
        let build = move || {
            let data = adjusted_data(&source, &pipeline);
            let atlas = (factor >= 2).then(|| reduced_by(&data, factor)).flatten();
            Promoted { data, atlas }
        };
        // A machine that will not start a thread still gets the picture, at the
        // old cost of a frozen frame.
        let worker = std::thread::Builder::new()
            .name("adjust-promote".into())
            .spawn(build.clone());
        match worker {
            Ok(worker) => {
                self.promotion = Some(Promotion {
                    key,
                    factor,
                    worker,
                });
            }
            Err(_) => {
                let done = build();
                self.install_promoted(&key, factor, done);
            }
        }
    }

    /// Swap a finished [`Promotion`] in for its preview, waiting for it when
    /// `block` (a test's way to stand in for the frames a worker takes). Nothing
    /// lands when the entry it was built for has gone or the worker panicked.
    pub(super) fn land_promotion(&mut self, block: bool) {
        let ready = self
            .promotion
            .as_ref()
            .is_some_and(|p| block || p.worker.is_finished());
        if !ready {
            return;
        }
        let Some(p) = self.promotion.take() else {
            return;
        };
        if let Ok(done) = p.worker.join() {
            self.install_promoted(&p.key, p.factor, done);
        }
    }

    /// Put `done` in place of `key`'s preview, if that preview is still held and
    /// was drawn on the last frame (a full buffer is kept until the budget needs
    /// it, so one for a value the slider left would be held for nothing), with its
    /// reduced copy where the atlas factor is still the one it was cut at.
    fn install_promoted(&mut self, key: &(ImageId, AdjustKey), factor: u32, done: Promoted) {
        let (current, clock) = (self.atlas_factor(), self.clock);
        let cache = self.derived.get_mut().unwrap_or_else(|e| e.into_inner());
        let Some(d) = cache
            .entries
            .get_mut(key)
            .filter(|d| !d.full && d.asked + 1 >= clock)
        else {
            return;
        };
        let blob = done.data.data.id();
        d.bytes = done.data.data.data().len();
        d.data = done.data;
        d.to_source = Affine::IDENTITY;
        d.full = true;
        if let Some(atlas) = done.atlas.filter(|_| factor == current) {
            cache.atlas.insert((blob, factor), atlas);
        }
        self.generation += 1;
    }

    /// Wait for the promotion in flight and land it, for a test.
    #[cfg(test)]
    pub(super) fn settle_promotion(&mut self) {
        self.land_promotion(true);
    }

    /// Drop derived buffers nothing is looking at.
    ///
    /// A **preview** is one position of a slider nobody returns to, so it goes as
    /// soon as it is stale. A **full** buffer cost real work, so it goes only under
    /// the budget (§15 D160). The budget is enforced by [`trim_derived`], which
    /// [`Self::pixels`] also calls: paths that `prepare` once never reach this.
    pub(super) fn evict_derived(&mut self) {
        let clock = self.clock;
        let cache = self.derived.get_mut().unwrap_or_else(|e| e.into_inner());
        let live = |asked: u64| asked + SETTLED_FRAMES >= clock;
        let sources = &self.entries;
        cache
            .entries
            .retain(|(id, _), d| sources.contains_key(id) && (d.full || live(d.asked)));
        trim_derived(cache, self.derived_budget, clock, None);
        // A reduced copy exists only to feed previews of one picture; when none
        // of them is left it is a megabyte nobody can reach.
        cache
            .small
            .retain(|id, _| cache.entries.keys().any(|(k, _)| k == id));
        // The thumbnail base goes with the picture, not the last adjustment of it:
        // `thumbnail` makes no derived entry, so the `small` rule would throw the
        // base away every frame.
        cache
            .thumb_base
            .retain(|(id, _), _| sources.contains_key(id));
        let posters = self.posters.get_mut().unwrap_or_else(|e| e.into_inner());
        (posters.frames).retain(|(id, _), _| sources.contains_key(id));
        // A reduced copy for the atlas is keyed by its buffer's blob, and a buffer
        // no decode or derived entry holds any more is never asked for again: a
        // scrub makes a new blob every frame.
        let held: rustc_hash::FxHashSet<u64> = sources
            .values()
            .map(|e| e.data.data.id())
            .chain(
                sources
                    .values()
                    .filter_map(|e| e.decoded())
                    .flat_map(|m| m.frames.iter().map(|f| f.data.id())),
            )
            .chain(cache.entries.values().map(|d| d.data.data.id()))
            .collect();
        cache.atlas.retain(|(blob, _), _| held.contains(blob));
    }

    /// Whether a repaint is owed: some adjustment is still showing a preview and
    /// will be promoted once it has stood still.
    ///
    /// The caller owes this a `request_repaint`: promotion happens in a later
    /// frame's `prepare`, and the releasing frame is often egui's last.
    pub fn wants_frame(&self) -> bool {
        let cache = self.derived.lock().unwrap_or_else(|e| e.into_inner());
        let clock = self.clock;
        cache
            .entries
            .values()
            .any(|d| !d.full && d.asked + 1 >= clock)
    }

    /// How many adjusted buffers are held — decoded pictures do not count.
    pub fn derived_len(&self) -> usize {
        let cache = self.derived.lock().unwrap_or_else(|e| e.into_inner());
        cache.entries.len()
    }

    /// How many of those are the picture at its own size rather than a preview.
    ///
    /// The number a scrub must not run up: it is the observable difference between
    /// the two-frame rule and a one-frame one, which nothing on screen shows.
    pub fn derived_full_len(&self) -> usize {
        let cache = self.derived.lock().unwrap_or_else(|e| e.into_inner());
        cache.entries.values().filter(|d| d.full).count()
    }
}

/// One over an 8-bit channel's full scale, in the fixed point [`AdjustLut`]
/// sums in.
const FIXED_ONE: i32 = 1 << 16;

/// What one input channel at one level contributes to each of the three output
/// channels, in [`FIXED_ONE`]ths.
///
/// Wide, because a duotone colour far outside 0..1 (any finite one loads) makes
/// terms past `i32`, and saturating two of opposite sign loses their sum's sign.
/// Indexed by the input channel first: a pixel is then three loads of adjacent
/// bytes instead of nine scattered ones.
type Contributions = Box<[[[i64; 3]; 256]; 3]>;

/// An [`AdjustPipeline`] compiled to lookup tables.
///
/// A memoization of core's function, not a second copy: every number is read out
/// of the pipeline or produced by [`mastik_core::image::transfer`]. It exists because one
/// `apply` per pixel is too slow for a scrub, which rebuilds the buffer every
/// frame; the tables and the dev profile's `opt-level` are separate fixes.
pub(super) struct AdjustLut {
    /// The matrix as [`Contributions`], with its fifth column beside as the
    /// per-output-channel offset.
    matrix: Option<(Contributions, [i64; 3])>,
    /// Each channel's tone curve at each of the 256 levels a byte has, read when
    /// there is no matrix and the input is a byte.
    curve: Option<[[u8; 256]; 3]>,
    /// Each channel's tone curve at [`CURVE_STEPS`] + 1 levels, read from the
    /// matrix's fixed-point sum: end points that meet make the curve a step as
    /// steep as 32, which a byte of input would carry up to sixteen levels off.
    fine: Option<Box<[[u8; CURVE_STEPS + 1]; 3]>>,
}

/// How finely [`AdjustLut::fine`] reads the curve between 0 and 1.
const CURVE_STEPS: usize = 4096;

impl AdjustLut {
    pub(super) fn build(p: &AdjustPipeline) -> Self {
        let matrix = p.matrix.map(|m| {
            let mut contrib = Box::new([[[0i64; 3]; 256]; 3]);
            let one = f64::from(FIXED_ONE);
            for (inp, table) in contrib.iter_mut().enumerate() {
                for (v, cell) in table.iter_mut().enumerate() {
                    for (out, term) in cell.iter_mut().enumerate() {
                        let k = f64::from(m[out * 5 + inp]);
                        *term = (k * v as f64 / 255.0 * one).round() as i64;
                    }
                }
            }
            let offset = [0, 1, 2].map(|out| (f64::from(m[out * 5 + 4]) * one).round() as i64);
            (contrib, offset)
        });
        let level = |c: &[f32; mastik_core::image::TONE_STEPS], x: f32| {
            (mastik_core::image::transfer(c, x) * 255.0 + 0.5) as u8
        };
        let curve = p.curve.filter(|_| matrix.is_none()).map(|c| {
            let mut lut = [[0u8; 256]; 3];
            for (table, out) in c.iter().zip(lut.iter_mut()) {
                for (v, cell) in out.iter_mut().enumerate() {
                    *cell = level(table, v as f32 / 255.0);
                }
            }
            lut
        });
        let fine = p.curve.filter(|_| matrix.is_some()).map(|c| {
            let mut lut = Box::new([[0u8; CURVE_STEPS + 1]; 3]);
            for (table, out) in c.iter().zip(lut.iter_mut()) {
                for (v, cell) in out.iter_mut().enumerate() {
                    *cell = level(table, v as f32 / CURVE_STEPS as f32);
                }
            }
            lut
        });
        Self {
            matrix,
            curve,
            fine,
        }
    }

    /// One pixel's colour channels, as bytes.
    ///
    /// The tone curve reads the matrix result at [`CURVE_STEPS`] levels, where
    /// [`AdjustPipeline::apply`] passes a float: the one difference, under one level.
    #[inline]
    pub(super) fn apply(&self, rgb: [u8; 3]) -> [u8; 3] {
        let Some((c, off)) = &self.matrix else {
            return match &self.curve {
                Some(lut) => [0, 1, 2].map(|ch| lut[ch][rgb[ch] as usize]),
                None => rgb,
            };
        };
        let (cr, cg, cb) = (
            &c[0][rgb[0] as usize],
            &c[1][rgb[1] as usize],
            &c[2][rgb[2] as usize],
        );
        [0, 1, 2].map(|out| {
            let sum = cr[out]
                .saturating_add(cg[out])
                .saturating_add(cb[out])
                .saturating_add(off[out]);
            // Clamped to `0..=1` before rounding, as `apply` does.
            let sum = sum.clamp(0, i64::from(FIXED_ONE)) as i32;
            match &self.fine {
                Some(lut) => {
                    let at = (i64::from(sum) * CURVE_STEPS as i64 + i64::from(FIXED_ONE / 2)) >> 16;
                    lut[out][at as usize]
                }
                None => ((sum * 255 + FIXED_ONE / 2) >> 16) as u8,
            }
        })
    }
}

/// Bring the derived cache under `budget`, dropping least-useful first and never
/// `keep`.
///
/// Stale before live, then least recently asked first (§15 D160). A live buffer
/// is evictable as a last resort: in a one-shot render every entry is live, and a
/// loop that spared them would free nothing. `keep` is the entry just built and
/// about to be returned, never a candidate.
pub(super) fn trim_derived(
    cache: &mut Adjusted,
    budget: usize,
    clock: u64,
    keep: Option<&(ImageId, AdjustKey)>,
) {
    let mut held: usize = cache.entries.values().map(|d| d.bytes).sum();
    if held <= budget {
        return;
    }
    let mut order: Vec<((ImageId, AdjustKey), (bool, u64))> = cache
        .entries
        .iter()
        .filter(|(k, _)| keep != Some(*k))
        .map(|(k, d)| (k.clone(), (d.asked + SETTLED_FRAMES >= clock, d.asked)))
        .collect();
    // `false < true`, so the stale ones sort first; then oldest ask; then the key
    // itself, so the order is total and two runs over one fixture agree.
    order.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
    for (key, _) in order {
        if held <= budget {
            break;
        }
        if let Some(d) = cache.entries.remove(&key) {
            held -= d.bytes;
        }
    }
}

/// `src` with `pipeline` applied to every pixel.
///
/// The arithmetic is core's ([`AdjustPipeline::apply`], also what the SVG writer
/// emits as a filter), through [`AdjustLut`]. Alpha is copied through and is
/// straight (invariant 7); adjusting premultiplied would tint soft edges.
pub(super) fn adjusted_data(src: &ImageData, pipeline: &AdjustPipeline) -> ImageData {
    let bytes = src.data.data();
    if src.format != PenikoFormat::Rgba8 || bytes.len() < (src.width * src.height * 4) as usize {
        return src.clone();
    }
    let lut = AdjustLut::build(pipeline);
    let mut out = vec![0u8; bytes.len()];
    for (dst, px) in out
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(bytes.as_chunks::<4>().0)
    {
        dst[..3].copy_from_slice(&lut.apply([px[0], px[1], px[2]]));
        dst[3] = px[3];
    }
    ImageData {
        data: Blob::new(Arc::new(out)),
        format: src.format,
        alpha_type: src.alpha_type,
        width: src.width,
        height: src.height,
    }
}

/// How many even bins [`tone_histograms`] counts into.
pub const HISTOGRAM_BINS: usize = 64;

/// The most pixels [`tone_histograms`] reads; a larger picture is read on a
/// stride, which a histogram drawn a few hundred points wide cannot tell apart.
pub(super) const HISTOGRAM_READS: u64 = 1 << 16;

/// How `src`'s tones spread, for the Curves graph: its pixels counted into
/// [`HISTOGRAM_BINS`] bins, dark to light, four ways in one pass — by luminance
/// (SVG's coefficients, as the adjustments use), then by red, green and blue
/// alone. Fully transparent pixels are not counted; a buffer that is not
/// straight RGBA8 counts nothing.
pub fn tone_histograms(src: &ImageData) -> [[u32; HISTOGRAM_BINS]; 4] {
    let mut bins = [[0u32; HISTOGRAM_BINS]; 4];
    let (w, h) = (src.width as usize, src.height as usize);
    let bytes = src.data.data();
    if src.format != PenikoFormat::Rgba8 || bytes.len() < w * h * 4 {
        return bins;
    }
    let total = (w as u64) * (h as u64);
    let step = ((total as f64 / HISTOGRAM_READS as f64).sqrt().ceil() as usize).max(1);
    let [lr, lg, lb] = mastik_core::LUMINANCE;
    for y in (0..h).step_by(step) {
        for x in (0..w).step_by(step) {
            let i = (y * w + x) * 4;
            let px = &bytes[i..i + 4];
            if px[3] == 0 {
                continue;
            }
            let l = (lr * f32::from(px[0]) + lg * f32::from(px[1]) + lb * f32::from(px[2])) / 255.0;
            let bin = |v: f32| ((v * HISTOGRAM_BINS as f32) as usize).min(HISTOGRAM_BINS - 1);
            bins[0][bin(l)] += 1;
            for c in 0..3 {
                bins[c + 1][bin(f32::from(px[c]) / 255.0)] += 1;
            }
        }
    }
    bins
}
