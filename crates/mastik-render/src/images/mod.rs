//! The decode cache: encoded bytes in, `peniko::ImageData` out, once per image.
//!
//! It lives here because the canvas and `mastik-export` both need decoded pixels
//! and core does no decoding (§3). It stores the shared `peniko::ImageData`; each
//! backend converts at the boundary (`cpu.rs` memoizes the CPU's per render). The
//! budget bounds bytes, not a count.
//!
//! It also holds pixels *derived* from a decode, since an [`ImageAdjust`] is a
//! per-pixel function: keyed by `(id, adjustment)`, under its own budget, filled
//! where *read* because only the scene walk knows the fills. Hence the lock, and
//! [`ImageStore::pixels`], not [`ImageStore::get`], is what a backend paints with.
//!
//! It does not bound a document: eviction drops only images the document no
//! longer carries, or a referenced one would be decoded and evicted every frame.
//!
//! [`ImageRef`]: mastik_core::ImageRef
//! [`ImageAdjust`]: mastik_core::ImageAdjust

use mastik_core::{
    AdjustPipeline, Document, ImageAdjust, ImageFormat, ImageId, ImageRef,
    ImageSource as CoreSource, kurbo::Affine,
};
use peniko::{Blob, ImageAlphaType, ImageData, ImageFormat as PenikoFormat};
use rustc_hash::FxHashMap;
use std::sync::{Arc, Mutex};

mod adjust;
mod atlas;
mod decode;
mod motion;
mod pending;
mod thumb;
mod video;

use adjust::*;
use atlas::*;
#[cfg(test)]
use decode::signature_is_accepted;
use pending::*;
use thumb::*;
use video::*;

pub use adjust::{ADJUSTED_BYTES, HISTOGRAM_BINS, tone_histograms};
pub use atlas::{
    ATLAS_EDGE, MAX_ATLAS_DOWNSCALE, atlas_downscale, atlas_downscale_beside, mesh_atlas_side,
};
pub use decode::{decode, weigh};
pub use motion::{Motion, decode_frames, gif_timing, moves};
pub use thumb::{PREVIEW_EDGE, PREVIEW_PIXELS, THUMB_BASE, ThumbKey};
pub use video::VideoInfo;

/// Decoded bytes held before anything is dropped, when the document stops
/// referring to them.
///
/// It bounds *stale* decodes (see the module docs), a ceiling on waste rather than
/// on the working set.
pub const DECODED_BYTES: usize = 256 * 1024 * 1024;

/// The largest edge either backend will accept.
///
/// A guard against a panic: `vello_cpu` builds its `Pixmap` from `u16` dimensions
/// and asserts on this bound, so it is refused at the decode.
pub const MAX_EDGE: u32 = u16::MAX as u32;

/// The most RGBA a single picture may expand to (§15 D449).
///
/// No other cap is in decoded RGBA bytes of a live image. `decode` weighs it, and
/// the decoder's own buffer, from the header before either is allocated
/// (`into_rgba8` quadruples grayscale, and an allocation failure aborts);
/// [`MAX_EDGE`] counts edge pixels, and
/// [`DECODED_BYTES`] weighs only stale entries. It cannot go below a 50 MP camera
/// file (240 MB of RGBA), so it bounds the unbounded tail, not an 8000×8000.
pub const MAX_DECODED_BYTES: u64 = DECODED_BYTES as u64;

/// Why an image could not be decoded, for the caller that wants to say so.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodeError {
    /// The bytes are not a readable image of the format the entry claims.
    Corrupt,
    /// Wider or taller than [`MAX_EDGE`], which the CPU backend cannot hold.
    TooLarge { width: u32, height: u32 },
    /// Small enough on both edges and still too much RGBA — see
    /// [`MAX_DECODED_BYTES`]. Separate from [`Self::TooLarge`] so a caller can say
    /// which: that is a bound the renderer asserts on, this is memory.
    TooMuchPixelData { width: u32, height: u32, bytes: u64 },
}

struct Entry {
    data: ImageData,
    /// Decoded size in bytes — what the budget counts.
    bytes: usize,
    /// `prepare`'s clock when this was last seen in the document.
    touched: u64,
    /// Every frame, when the picture moves; `data` is the first of them.
    /// `None` both for a still and for pixels adopted from elsewhere until a
    /// `prepare` has read the frames from the bytes (`frames_read`).
    motion: Option<Arc<Motion>>,
    /// Whether `motion` has been decided from the bytes: an adopted decode
    /// carries only the first frame.
    frames_read: bool,
    /// A moving GIF a store that does not play holds by its first frame alone
    /// ([`ImageStore::playing`]); `motion` is then `None`.
    later: Option<Later>,
    /// A video's feed, when the picture is one; `data` is the newest frame it
    /// handed over.
    video: Option<Video>,
}

/// A moving GIF's bytes, its frames decoded the first time a poster past the
/// first frame is drawn.
struct Later {
    bytes: Arc<[u8]>,
    frames: std::sync::OnceLock<Option<Arc<Motion>>>,
}

impl Entry {
    /// Whether the picture moves, whether or not its frames are decoded.
    fn moving(&self) -> bool {
        self.motion.is_some() || self.later.is_some()
    }

    /// The frames moment `t` is drawn from: `motion`, or a held GIF's frames,
    /// decoded here unless `t` is the first frame's. `None` draws `data`.
    fn frames_at(&self, t: f64) -> Option<&Arc<Motion>> {
        if let Some(m) = &self.motion {
            return Some(m);
        }
        let later = self.later.as_ref().filter(|_| t != 0.0)?;
        let decode = || decode_frames(&later.bytes, ImageFormat::Gif).map(Arc::new);
        later.frames.get_or_init(decode).as_ref()
    }

    /// The frames decoded so far, without decoding any.
    fn decoded(&self) -> Option<&Arc<Motion>> {
        let later = || self.later.as_ref()?.frames.get()?.as_ref();
        self.motion.as_ref().or_else(later)
    }

    /// The bytes held: the counted decode and any held GIF's frames decoded
    /// since.
    fn held(&self) -> usize {
        let later = self.later.as_ref().and_then(|l| l.frames.get()?.as_ref());
        self.bytes + later.map_or(0, |m| m.bytes())
    }
}

/// What an image reference resolves to: pixels, and where they sit relative to
/// the picture's own grid.
///
/// [`mastik_core::ImageRef::framing`] maps *source-pixel space* onto the frame, so a
/// reduced buffer needs `to_source` composed under it; the identity for every
/// full-resolution answer.
#[derive(Clone)]
pub struct Pixels {
    pub data: ImageData,
    /// This buffer's pixel grid → the source's.
    pub to_source: Affine,
}

/// Decoded images, keyed by the id a fill refers to.
#[derive(Default)]
pub struct ImageStore {
    entries: FxHashMap<ImageId, Entry>,
    /// Ids that failed to decode, so a corrupt image is not re-decoded every
    /// prepare. Cleared with the entry it belongs to.
    failed: FxHashMap<ImageId, DecodeError>,
    /// Pixels derived from those by an [`ImageAdjust`].
    ///
    /// Behind a lock because it is filled where it is read, by a scene walk that
    /// holds the store immutably.
    derived: Mutex<Adjusted>,
    budget: usize,
    derived_budget: usize,
    /// Whether a miss may be answered with a reduced picture while the value is
    /// still moving.
    ///
    /// Off by default, so an export never silently writes a downsampled
    /// photograph; only [`Self::interactive`] opts in.
    previews: bool,
    /// Whether a moving GIF's frames are all decoded as it is read: the
    /// canvas's store ([`Self::playing`]) and any store once its clock runs.
    /// Otherwise it is held by its first frame ([`Entry::later`]), since a
    /// still drawing shows one poster.
    plays: bool,
    clock: u64,
    /// The integer factor every picture is shrunk by before the GPU sees it, so
    /// the page's pictures fit vello's atlas (§15 D745).
    ///
    /// Recomputed by [`Self::prepare`] from the document's table, not from what a
    /// frame draws, or a photograph would resharpen as its neighbour scrolled off.
    /// `0` from `Default`, read as `1` ([`Self::atlas_factor`]).
    atlas_factor: u32,
    /// The longest side a mesh's picture takes on the canvas ([`mesh_atlas_side`]),
    /// from the meshes the document holds. `0` from `Default`, read as
    /// [`crate::mesh::ATLAS_SIDE`] ([`Self::mesh_side`]).
    mesh_side: u32,
    /// Bumped whenever what [`Self::pixels`] or [`Self::atlas_pixels`] would
    /// answer changes — see [`Self::generation`].
    generation: u64,
    /// The share of `generation` moved by a moving picture showing another
    /// frame — see [`Self::still_generation`].
    frame_moves: u64,
    /// The one full-resolution buffer being built off the frame, if any.
    promotion: Option<Promotion>,
    /// Where moving pictures are: seconds on the one clock every moving picture
    /// reads, or `None` to show each one's poster, as an export and the paused
    /// canvas do.
    time: Option<f64>,
    /// The moving pictures the drawing on show asked for, by id and poster,
    /// with the frame each was given: what [`Self::set_time`] checks for a
    /// frame that has changed, and what [`Self::next_frame_in`] waits on, so a
    /// moving picture off screen costs no repaint. Cleared by
    /// [`Self::begin_draw`].
    shown_moving: Mutex<FxHashMap<(ImageId, u64), usize>>,
    /// A moving picture held at its poster while the clock runs: the one whose
    /// poster is being scrubbed, so the person sees the frame they pick.
    held: Option<ImageId>,
    /// What plays a video, when whoever made the store has a decoder; without
    /// one a video is a missing picture.
    codec: Option<crate::video::SharedCodec>,
    /// Videos being opened off the frame, through a codec with a waker.
    opening: FxHashMap<ImageId, Opening>,
    /// Stills `prepare` found missing, decoding off the frame through the same
    /// waker.
    decoding: FxHashMap<ImageId, Decoding>,
    /// Videos' poster frames, by picture and poster, decoded once each.
    posters: Mutex<Posters>,
    /// Pictures another open document carries ([`Self::keep_behind`]): a
    /// video among them is not counted against [`STALE_VIDEOS`].
    behind: rustc_hash::FxHashSet<ImageId>,
}

impl ImageStore {
    /// A store that always answers at full resolution, as `mastik export --png`
    /// needs.
    pub fn new() -> Self {
        Self::with_budget(DECODED_BYTES)
    }

    /// [`Self::new`], plus permission to answer a *fresh* adjustment with a
    /// reduced picture until it has stood still for [`SETTLED_FRAMES`] frames,
    /// and [`Self::playing`].
    ///
    /// For the canvas alone. The caller owes a repaint while [`Self::wants_frame`]
    /// is true, or the last frame of a scrub stays soft.
    pub fn interactive() -> Self {
        Self {
            previews: true,
            ..Self::new()
        }
        .playing()
    }

    /// This store decoding every frame of a moving GIF as it reads it, for a
    /// caller that reads [`Self::motion`] before its clock runs, as the canvas
    /// does. A store does so anyway from the first [`Self::set_time`] that
    /// starts its clock.
    pub fn playing(mut self) -> Self {
        self.plays = true;
        self
    }

    pub fn with_budget(budget: usize) -> Self {
        Self {
            entries: FxHashMap::default(),
            failed: FxHashMap::default(),
            derived: Mutex::default(),
            budget,
            derived_budget: ADJUSTED_BYTES,
            previews: false,
            plays: false,
            clock: 0,
            // "No reduction" until a `prepare` has seen what the document holds.
            atlas_factor: 1,
            mesh_side: crate::mesh::ATLAS_SIDE,
            generation: 0,
            frame_moves: 0,
            promotion: None,
            time: None,
            shown_moving: Mutex::default(),
            held: None,
            codec: None,
            opening: FxHashMap::default(),
            decoding: FxHashMap::default(),
            posters: Mutex::default(),
            behind: Default::default(),
        }
    }

    /// The pictures the open documents not being drawn carry. A video among
    /// them stays held past [`STALE_VIDEOS`], so switching back to its document
    /// finds it playing rather than opening it again; the budget still lets it
    /// go.
    pub fn keep_behind(&mut self, ids: impl IntoIterator<Item = ImageId>) {
        self.behind = ids.into_iter().collect();
    }

    /// A number that moves whenever a picture would draw differently: a decode
    /// lands or is evicted, a moving picture shows another frame, the atlas
    /// factor changes, or a preview is promoted to full resolution.
    ///
    /// What a cache of drawn pixels keys on beside the document. A first ask of an
    /// adjustment does not move it, since the frame that asked drew the answer.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// [`Self::generation`] without a moving picture's frame advances: it moves
    /// for a decode, an eviction, an atlas change or a promotion. A chrome picture
    /// keys on it, as it is drawn once per change and never per frame.
    pub fn still_generation(&self) -> u64 {
        self.generation - self.frame_moves
    }

    /// Decode everything `doc` carries that is not decoded yet, and drop what it
    /// no longer carries once that exceeds the budget.
    ///
    /// Cheap enough to call every frame, as the canvas does; a change signal would
    /// eventually miss one. Linked images are skipped: whoever has the bytes calls
    /// [`Self::insert`], and until then it is a missing image (§15 D179).
    pub fn prepare(&mut self, doc: &Document) {
        self.clock += 1;
        for (id, entry) in doc.images() {
            let CoreSource::Embedded(bytes) = &entry.source else {
                continue;
            };
            match entry.format.is_video() {
                true => self.ensure_video(id, bytes),
                false => self.ensure(id, bytes, Some(bytes), entry.format),
            }
        }
        // After the walk, which marks the opens the document still carries.
        self.land_opened();
        self.land_decoded();
        self.take_video_frames();
        // Anything the document has stopped carrying: `touched` is the clock of
        // the last prepare that saw it, so it is stale exactly when it is behind.
        let now = self.clock;
        self.evict_stale(now);
        // After the eviction, so a photograph the document dropped does not go on
        // shrinking the ones it still carries. Each mesh's picture shares the
        // atlas too, counted at the largest it may take: a mesh's picture follows
        // the zoom, and a photograph must not resharpen as one zooms.
        let meshes = mesh_count(doc);
        let mesh_side = mesh_atlas_side(meshes);
        let sizes: Vec<(u32, u32)> = self
            .entries
            .values()
            .map(|e| (e.data.width, e.data.height))
            .collect();
        let was = (self.atlas_factor, self.mesh_side);
        let fixed = vec![(mesh_side, mesh_side); meshes];
        self.atlas_factor = atlas_downscale_beside(&sizes, &fixed, ATLAS_EDGE);
        self.mesh_side = mesh_side;
        if (self.atlas_factor, self.mesh_side) != was {
            self.generation += 1;
            let f = self.atlas_factor;
            let mut cache = self.derived.lock().unwrap_or_else(|e| e.into_inner());
            cache.atlas.retain(|(_, at), _| *at == f);
        }
        self.land_promotion(false);
        self.promote_settled();
        self.evict_derived();
    }

    /// The pixels `r` draws from, adjustments and all.
    ///
    /// This, not [`Self::get`], is what a backend paints with; `get` answers the
    /// decode and is still the question for "can this be drawn at all"
    /// (`ScenePainter::has_image`).
    ///
    /// A neutral adjustment resolves to the decode itself: an `Arc` clone of the
    /// blob, no cache entry.
    pub fn pixels(&self, r: &ImageRef) -> Option<Pixels> {
        let base = self.entries.get(&r.id)?;
        // A moving picture takes no adjustments: its frame is drawn as decoded.
        if let Some(m) = base.frames_at(self.moment(&r.id, r.poster)) {
            let i = self.frame_of(r, m);
            let mut shown = self.shown_moving.lock().unwrap_or_else(|e| e.into_inner());
            shown.insert((r.id.clone(), r.poster.to_bits()), i);
            return Some(Pixels {
                data: m.frames[i].clone(),
                to_source: Affine::IDENTITY,
            });
        }
        if base.later.is_some() {
            return Some(Pixels {
                data: base.data.clone(),
                to_source: Affine::IDENTITY,
            });
        }
        // A video is the newest frame its feed handed over while the clock runs,
        // and its poster while it does not. Noted on show either way, so the
        // clock starting or stopping redraws it.
        if let Some(v) = &base.video {
            let (i, data) = match (self.time, self.held.as_ref() == Some(&r.id)) {
                (Some(t), false) => (
                    crate::video::frame_index(t, v.fps, v.length) as usize,
                    base.data.clone(),
                ),
                _ => (0, self.video_poster(&r.id, v, r.poster)?),
            };
            let mut shown = self.shown_moving.lock().unwrap_or_else(|e| e.into_inner());
            shown.insert((r.id.clone(), r.poster.to_bits()), i);
            return Some(Pixels {
                data,
                to_source: Affine::IDENTITY,
            });
        }
        let Some(pipeline) = r.adjust.pipeline() else {
            return Some(Pixels {
                data: base.data.clone(),
                to_source: Affine::IDENTITY,
            });
        };
        let key = (r.id.clone(), AdjustKey::of(&r.adjust));
        let mut cache = self.derived.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(d) = cache.entries.get_mut(&key) {
            d.note_ask(self.clock);
            return Some(d.pixels());
        }
        // A miss. The reduced copy is shared between every adjustment of this
        // picture.
        let (source, to_source) = match self.previews {
            true => match cache.small.get(&r.id) {
                Some(small) => small.clone(),
                None => {
                    let small = thumb::preview_reduced(&base.data)
                        .unwrap_or_else(|| (base.data.clone(), Affine::IDENTITY));
                    cache.small.insert(r.id.clone(), small.clone());
                    small
                }
            },
            false => (base.data.clone(), Affine::IDENTITY),
        };
        let data = adjusted_data(&source, &pipeline);
        let derived = Derived {
            bytes: data.data.data().len(),
            // The geometric test, not `!previews`: a picture smaller than
            // `PREVIEW_EDGE` is its own preview, so there is nothing to promote.
            full: to_source == Affine::IDENTITY,
            data,
            pipeline,
            to_source,
            asked: self.clock,
            asked_before: None,
        };
        let out = derived.pixels();
        cache.entries.insert(key.clone(), derived);
        // Enforced on insertion, not only from `prepare`: export callers `prepare`
        // once before the first read, so a cap checked only there never fires.
        trim_derived(&mut cache, self.derived_budget, self.clock, Some(&key));
        Some(out)
    }

    /// Decode `bytes` under `id` if it is not already held.
    ///
    /// The entry point for bytes that did not come out of the table, such as a
    /// linked image or one being placed. Returns the intrinsic size, so a caller
    /// need not decode twice.
    pub fn insert(
        &mut self,
        id: &ImageId,
        bytes: &[u8],
        format: ImageFormat,
    ) -> Result<(u32, u32), DecodeError> {
        self.ensure(id, bytes, None, format);
        match self.entries.get(id) {
            Some(e) => Ok((e.data.width, e.data.height)),
            None => Err(self.failed.get(id).cloned().unwrap_or(DecodeError::Corrupt)),
        }
    }

    /// Hold `data`, decoded by [`fn@decode`] elsewhere, under `id` unless it is held
    /// already. Clears a failure recorded for `id`, since these pixels drew.
    pub fn adopt(&mut self, id: &ImageId, data: ImageData) {
        self.failed.remove(id);
        if let Some(entry) = self.entries.get_mut(id) {
            // A stand-in's pin stays.
            entry.touched = entry.touched.max(self.clock);
            return;
        }
        let bytes = data.data.data().len();
        self.entries.insert(
            id.clone(),
            Entry {
                data,
                bytes,
                touched: self.clock,
                motion: None,
                frames_read: false,
                later: None,
                video: None,
            },
        );
        self.generation += 1;
    }

    /// Hold `data` under `id`, **replacing** whatever it held, and drop every copy
    /// made from the old pixels: the retouch mode's live picture, under an id the
    /// document never carries. Unlike [`Self::adopt`], which keeps what it holds,
    /// so each call is a new picture to every cache: call it when the pixels
    /// change. It is never evicted, as no `prepare` sees the document carry it
    /// and it would be stale to every one; [`Self::forget`] lets it go.
    pub fn stand_in(&mut self, id: &ImageId, data: ImageData) {
        self.forget(id);
        self.adopt(id, data);
        if let Some(e) = self.entries.get_mut(id) {
            e.touched = u64::MAX;
        }
    }

    /// The pixel size held under `id`, which the scene frames a picture by
    /// where the document's table has no entry: a stand-in ([`Self::stand_in`]),
    /// or a picture adopted for a placement the document has not committed yet.
    pub fn held_size(&self, id: &ImageId) -> Option<(u32, u32)> {
        self.get(id).map(|d| (d.width, d.height))
    }

    /// Drop `id`'s pixels and every copy made from them.
    pub fn forget(&mut self, id: &ImageId) {
        if self.entries.remove(id).is_none() {
            return;
        }
        self.failed.remove(id);
        let mut cache = self.derived.lock().unwrap_or_else(|e| e.into_inner());
        cache.entries.retain(|(k, _), _| k != id);
        cache.small.remove(id);
        cache.thumb_base.retain(|(k, _), _| k != id);
        drop(cache);
        self.generation += 1;
    }

    /// Decode `bytes` under `id` unless held, and read a moving GIF's frames as
    /// [`Self::playing`] says. `shared` is `bytes` when the caller holds them
    /// shared, which a held GIF keeps rather than a copy.
    fn ensure(
        &mut self,
        id: &ImageId,
        bytes: &[u8],
        shared: Option<&Arc<[u8]>>,
        format: ImageFormat,
    ) {
        if !self.entries.contains_key(id) {
            if self.failed.contains_key(id) {
                return;
            }
            // Only `prepare`'s misses go off the frame: `insert`'s caller reads
            // the answer at once.
            if let Some(shared) = shared
                && self.decode_off_frame(id, shared, format)
            {
                return;
            }
            match decode(bytes, format) {
                Ok(data) => self.adopt(id, data),
                Err(e) => {
                    self.failed.insert(id.clone(), e);
                    return;
                }
            }
        }
        let plays = self.plays;
        let Some(entry) = self.entries.get_mut(id) else {
            return;
        };
        entry.touched = self.clock;
        if entry.frames_read {
            return;
        }
        entry.frames_read = true;
        if !plays {
            let plays_at_all = format == ImageFormat::Gif && gif_timing(bytes).is_some();
            entry.later = plays_at_all.then(|| Later {
                bytes: shared.map_or_else(|| Arc::from(bytes), Arc::clone),
                frames: Default::default(),
            });
            return;
        }
        if let Some(m) = decode_frames(bytes, format) {
            Self::read_motion(entry, Arc::new(m));
            self.generation += 1;
        }
    }

    /// Drop entries nothing saw this pass, oldest first, until the held bytes are
    /// back under budget and no more than [`STALE_VIDEOS`] stale videos are left,
    /// a video another open document carries not counted.
    ///
    /// Oldest-first rather than largest-first: the biggest stale image is as
    /// likely as any to be the one an undo brings back.
    fn evict_stale(&mut self, now: u64) {
        let behind = &self.behind;
        let stale_video =
            |id: &ImageId, e: &Entry| e.touched < now && e.video.is_some() && !behind.contains(id);
        let mut videos = (self.entries.iter())
            .filter(|(id, e)| stale_video(id, e))
            .count();
        let mut held = self.bytes_held();
        if held <= self.budget && videos <= STALE_VIDEOS {
            return;
        }
        let mut stale: Vec<(u64, ImageId)> = self
            .entries
            .iter()
            .filter(|(_, e)| e.touched < now)
            .map(|(id, e)| (e.touched, id.clone()))
            .collect();
        stale.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        for (_, id) in stale {
            let video = stale_video(&id, &self.entries[&id]);
            if held <= self.budget && !(video && videos > STALE_VIDEOS) {
                continue;
            }
            if let Some(e) = self.entries.remove(&id) {
                held -= e.held();
                videos -= usize::from(video);
                self.generation += 1;
            }
            self.failed.remove(&id);
        }
    }

    /// The decoded pixels for `id`, or `None` for one that is missing, still a
    /// link, or refused.
    ///
    /// `None` is not an error at this seam: both backends answer
    /// `ScenePainter::has_image` with this, so it makes the fill come out as the
    /// grey cross (§5.5a, §15 D179).
    pub fn get(&self, id: &ImageId) -> Option<&ImageData> {
        self.entries.get(id).map(|e| &e.data)
    }

    /// Why `id` has no pixels, when the answer is that decoding refused them.
    pub fn failure(&self, id: &ImageId) -> Option<&DecodeError> {
        self.failed.get(id)
    }

    pub fn bytes_held(&self) -> usize {
        self.entries.values().map(Entry::held).sum()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A `w`×`h` straight RGBA8 buffer of one pixel repeated.
    fn filled(w: u32, h: u32, px: [u8; 4]) -> ImageData {
        ImageData {
            data: Blob::new(Arc::new(px.repeat((w * h) as usize))),
            format: PenikoFormat::Rgba8,
            alpha_type: ImageAlphaType::Alpha,
            width: w,
            height: h,
        }
    }

    /// The histogram puts black in the first bin and white in the last, skips
    /// clear pixels, counts each channel by its own value, and reads a large
    /// picture on a stride.
    ///
    /// flip: dropping the `px[3] == 0` skip in `tone_histograms` → fails at
    /// "a clear pixel is not a tone".
    #[test]
    fn the_histogram_counts_tones_dark_to_light() {
        let mut bytes = vec![0, 0, 0, 255, 255, 255, 255, 255, 200, 200, 200, 0];
        bytes.extend([128, 128, 128, 255]);
        let picture = ImageData {
            data: Blob::new(Arc::new(bytes)),
            ..filled(4, 1, [0; 4])
        };
        let [bins, ..] = tone_histograms(&picture);
        assert_eq!(bins[0], 1, "black is the darkest bin");
        assert_eq!(bins[HISTOGRAM_BINS - 1], 1, "white is the lightest bin");
        assert_eq!(bins[HISTOGRAM_BINS / 2], 1, "mid-grey sits in the middle");
        assert_eq!(bins.iter().sum::<u32>(), 3, "a clear pixel is not a tone");

        let [_, red, green, _] = tone_histograms(&filled(1, 1, [255, 0, 0, 255]));
        assert_eq!(red[HISTOGRAM_BINS - 1], 1, "red counts red's own value");
        assert_eq!(green[0], 1, "and green its own");

        let [big, ..] = tone_histograms(&filled(2000, 1500, [90, 90, 90, 255]));
        let read: u64 = big.iter().map(|b| u64::from(*b)).sum();
        assert!(
            read > 0 && read <= HISTOGRAM_READS,
            "a large picture is read on a stride, not whole: {read} reads"
        );
    }

    /// Pins `atlas_downscale` to the device measurements: 8192×64 fits and 8193×64
    /// does not, two 4500×3000 photographs fit at factor 1 and three do not. Both
    /// of the pair are needed, or a model that refused everything passes.
    #[test]
    fn the_atlas_budget_agrees_with_what_the_device_measured() {
        let photo = (4500, 3000);
        assert_eq!(
            atlas_downscale(&[(8192, 64)], ATLAS_EDGE),
            1,
            "a picture at exactly the atlas edge fits"
        );
        assert!(
            atlas_downscale(&[(8193, 64)], ATLAS_EDGE) > 1,
            "and one pixel more does not"
        );
        assert_eq!(
            atlas_downscale(&[photo, photo], ATLAS_EDGE),
            1,
            "two photographs fit at full resolution and must not be touched"
        );
        assert!(
            atlas_downscale(&[photo, photo, photo], ATLAS_EDGE) > 1,
            "the third is what the user loses today, so it is what must shrink"
        );
        assert_eq!(
            atlas_downscale(&[], ATLAS_EDGE),
            1,
            "a page with no pictures on it"
        );
    }

    /// Meshes keep their full side while they fit a quarter of the atlas, and
    /// however many there are, they fit it at the side they are given.
    #[test]
    fn meshes_fit_a_quarter_of_the_atlas_at_their_side() {
        assert_eq!(mesh_atlas_side(0), crate::mesh::ATLAS_SIDE);
        assert_eq!(mesh_atlas_side(16), crate::mesh::ATLAS_SIDE);
        assert!(mesh_atlas_side(17) < crate::mesh::ATLAS_SIDE);
        for n in [1, 17, 64, 300, 2000] {
            let s = mesh_atlas_side(n);
            assert!(
                fits_by_shelf(&vec![(s, s); n], ATLAS_EDGE) && n * (s * s) as usize <= 1 << 24,
                "{n} meshes at {s}"
            );
        }
    }

    /// Two photographs that fill the atlas between them shrink once meshes join
    /// them, so nothing is dropped; alone they are untouched. That `prepare` hands
    /// the meshes to it is not pinned: photographs that large decode too slowly
    /// for a unit test.
    #[test]
    fn meshes_share_the_atlas_with_the_photographs() {
        let photo = (8192, 4000);
        assert_eq!(atlas_downscale_beside(&[photo, photo], &[], ATLAS_EDGE), 1);
        let side = mesh_atlas_side(3);
        assert!(
            atlas_downscale_beside(&[photo, photo], &[(side, side); 3], ATLAS_EDGE) > 1,
            "the meshes need room"
        );
    }

    /// `prepare` reads the document's meshes: forty distinct ones take a smaller
    /// side than one does.
    /// flip: `mesh_count` answering 0 → fails at "forty meshes".
    #[test]
    fn prepare_sizes_the_meshes_the_document_holds() {
        use mastik_core::{Brush, Fill, NodeKind, Operation, Transaction};
        let mut ids = mastik_core::IdSource::new(3);
        let mut doc = mastik_core::Document::new(ids.mint());
        let page = doc.first_page();
        let ops: Vec<Operation> = (0..40)
            .flat_map(|i| {
                let id = ids.mint();
                let mesh = mastik_core::mesh::MeshGradient::grid(2, 2, move |s, t| {
                    mastik_core::peniko::Color::from_rgba8(
                        i as u8 * 6,
                        (s * 255.0) as u8,
                        (t * 255.0) as u8,
                        255,
                    )
                });
                [
                    Operation::CreateNode {
                        id,
                        parent: page,
                        index: 0,
                        kind: NodeKind::Rect {
                            size: mastik_core::kurbo::Size::new(100.0, 100.0),
                            corner_radii: Default::default(),
                            corner_smoothing: 0.0,
                        },
                        transform: None,
                        name: None,
                    },
                    Operation::SetFills {
                        id,
                        fills: mastik_core::item::keyed_by_position([Fill {
                            brush: Brush::Mesh(mesh).into(),
                            visible: true,
                        }]),
                    },
                ]
            })
            .collect();
        doc.apply(&Transaction(ops))
            .expect("the meshes are written");
        let mut store = ImageStore::new();
        store.prepare(&doc);
        assert_eq!(store.mesh_side(), mesh_atlas_side(40), "forty meshes");
        assert!(store.mesh_side() < crate::mesh::ATLAS_SIDE);
    }

    /// The reduced set actually fits, not merely "the factor is above one".
    #[test]
    fn whatever_factor_comes_back_makes_the_page_fit() {
        for page in [
            vec![(4500u32, 3000u32); 3],
            vec![(4500, 3000); 9],
            vec![(9504, 6336)],
            vec![(8193, 8193)],
            vec![(1200, 800); 40],
        ] {
            let f = atlas_downscale(&page, ATLAS_EDGE);
            let scaled: Vec<(u32, u32)> = page
                .iter()
                .map(|(w, h)| (w.div_ceil(f).max(1), h.div_ceil(f).max(1)))
                .collect();
            assert!(
                fits_by_shelf(&scaled, ATLAS_EDGE),
                "{page:?} at factor {f} still does not fit"
            );
        }
    }

    /// Tallest-first matters only with three pictures (4096 wide: two 5000 tall,
    /// one 800), where the order decides whether the second tall one wraps past
    /// 8192. With two the order cannot matter, so that fixture is the control.
    /// flip: remove the `sort_by` in `fits_by_shelf` → fails at the first assertion.
    #[test]
    fn a_short_picture_does_not_open_a_shelf_a_tall_one_has_to_leave() {
        assert!(
            fits_by_shelf(&[(4096, 5000), (4096, 800), (4096, 5000)], ATLAS_EDGE),
            "sorted tallest-first the two tall ones share a shelf"
        );
        assert!(
            fits_by_shelf(&[(4096, 100), (4096, 8000)], ATLAS_EDGE),
            "the control: with two pictures the order cannot matter"
        );
    }

    /// A 1×1 PNG of `rgba` (fractions), 8 or 16 bits deep, carrying `icc`.
    fn tagged_png(rgba: [f64; 4], sixteen: bool, icc: Option<Vec<u8>>) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut info = png::Info::with_size(1, 1);
            info.color_type = png::ColorType::Rgba;
            info.icc_profile = icc.map(std::borrow::Cow::Owned);
            let data: Vec<u8> = match sixteen {
                true => {
                    info.bit_depth = png::BitDepth::Sixteen;
                    rgba.iter()
                        .flat_map(|v| ((v * 65535.0).round() as u16).to_be_bytes())
                        .collect()
                }
                false => {
                    info.bit_depth = png::BitDepth::Eight;
                    rgba.iter().map(|v| (v * 255.0).round() as u8).collect()
                }
            };
            let enc = png::Encoder::with_info(&mut out, info).unwrap();
            enc.write_header().unwrap().write_image_data(&data).unwrap();
        }
        out
    }

    /// The one pixel of a decoded 1×1 picture.
    fn pixel(bytes: &[u8]) -> [u8; 4] {
        let d = decode(bytes, ImageFormat::Png).expect("decodes");
        d.data.data()[..4].try_into().unwrap()
    }

    fn p3() -> Vec<u8> {
        moxcms::ColorProfile::new_display_p3().encode().unwrap()
    }

    /// A Display P3 picture is converted to sRGB at decode, 8 and 16 bits deep,
    /// alpha untouched: P3 (0.8, 0.3, 0.2) is sRGB (221, 64, 37) by the
    /// published P3-to-sRGB matrix, where taken as sRGB it would stay (204, 77, 51).
    /// flip: `decode` ignoring the profile `read` returns → fails at "8 bits";
    /// `ToSrgb::apply` skipping its 16-bit transform → fails at "16 bits".
    #[test]
    fn a_display_p3_picture_decodes_to_its_srgb_colour() {
        let want = [221u8, 64, 37];
        for sixteen in [false, true] {
            let px = pixel(&tagged_png([0.8, 0.3, 0.2, 0.5], sixteen, Some(p3())));
            let label = if sixteen { "16 bits" } else { "8 bits" };
            assert!(
                px[..3].iter().zip(want).all(|(a, b)| a.abs_diff(b) <= 2),
                "{label}: {px:?} against {want:?}"
            );
            assert_eq!(px[3], 128, "{label}: alpha untouched");
        }
    }

    /// An untagged picture, an sRGB-tagged one and one whose profile is garbage
    /// all decode byte for byte as `image` alone decodes the untagged one: the
    /// fast path converts nothing, and a bad profile never fails the decode.
    /// flip: `to_srgb` without its identity probe passes — the engine maps its
    /// own sRGB onto itself exactly, so the probe's tolerance for a camera's sRGB
    /// profile one level off is not covered here.
    #[test]
    fn untagged_srgb_tagged_and_malformed_profiles_decode_unconverted() {
        let colour = [0.8, 0.3, 0.2, 0.5];
        let untagged = tagged_png(colour, false, None);
        let before = image::load_from_memory(&untagged)
            .unwrap()
            .into_rgba8()
            .into_raw();
        assert_eq!(pixel(&untagged).to_vec(), before, "untagged");
        let srgb = moxcms::ColorProfile::new_srgb().encode().unwrap();
        assert_eq!(
            pixel(&tagged_png(colour, false, Some(srgb))).to_vec(),
            before,
            "sRGB-tagged"
        );
        let garbage = b"not an icc profile at all".to_vec();
        assert_eq!(
            pixel(&tagged_png(colour, false, Some(garbage))).to_vec(),
            before,
            "malformed"
        );
        // The 2×2 fixture every other decode test reads is untouched too.
        let d = decode(&png_2x2(), ImageFormat::Png).unwrap();
        let raw = image::load_from_memory(&png_2x2()).unwrap().into_rgba8();
        assert_eq!(d.data.data(), raw.as_raw().as_slice());
    }

    /// A 2×2 PNG: red, green / blue, transparent, with known pixels.
    fn png_2x2() -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut out, 2, 2);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut w = enc.write_header().unwrap();
            w.write_image_data(&[
                255, 0, 0, 255, // red
                0, 255, 0, 255, // green
                0, 0, 255, 255, // blue
                0, 0, 0, 0, // transparent
            ])
            .unwrap();
        }
        out
    }

    fn id(s: &str) -> ImageId {
        ImageId(s.into())
    }

    /// A PNG whose header claims `w`×`h`, with its CRC put right, over
    /// `png_2x2`'s four pixels of data.
    fn png_claiming(w: u32, h: u32) -> Vec<u8> {
        let mut bytes = png_2x2();
        bytes[16..20].copy_from_slice(&w.to_be_bytes());
        bytes[20..24].copy_from_slice(&h.to_be_bytes());
        // CRC-32 over the chunk type and data, bytes 12..29.
        let mut crc = 0xFFFF_FFFFu32;
        for &b in &bytes[12..29] {
            crc ^= u32::from(b);
            for _ in 0..8 {
                crc = if crc & 1 == 1 {
                    (crc >> 1) ^ 0xEDB8_8320
                } else {
                    crc >> 1
                };
            }
        }
        bytes[29..33].copy_from_slice(&(!crc).to_be_bytes());
        bytes
    }

    /// A header claiming more pixels than the cap is refused from the header,
    /// before the decoder's buffer is allocated.
    /// flip: `read` not calling `weigh` → fails at the error kind, as the 324 MB
    /// buffer is allocated and the short data then reads as `Corrupt`.
    #[test]
    fn a_header_too_large_is_refused_before_the_decode() {
        assert!(
            decode(&png_claiming(2, 2), ImageFormat::Png).is_ok(),
            "fixture: the CRC is right"
        );
        assert!(matches!(
            decode(&png_claiming(9000, 9000), ImageFormat::Png),
            Err(DecodeError::TooMuchPixelData {
                width: 9000,
                height: 9000,
                ..
            })
        ));
    }

    /// A uniform grayscale PNG, `w` × `h`: it compresses to almost nothing and
    /// `into_rgba8` quadruples it.
    fn gray_png(w: u32, h: u32) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut out, w, h);
            enc.set_color(png::ColorType::Grayscale);
            enc.set_depth(png::BitDepth::Eight);
            let mut wr = enc.write_header().unwrap();
            wr.write_image_data(&vec![128u8; (w as usize) * (h as usize)])
                .unwrap();
        }
        out
    }

    /// A 1×1 red BMP, written by hand since no encoder is available. It is valid
    /// on purpose: a malformed one would be refused by every build.
    fn bmp_1x1() -> Vec<u8> {
        let mut out = Vec::with_capacity(58);
        out.extend_from_slice(b"BM");
        out.extend_from_slice(&58u32.to_le_bytes()); // file size
        out.extend_from_slice(&0u32.to_le_bytes()); // reserved
        out.extend_from_slice(&54u32.to_le_bytes()); // offset to pixels
        out.extend_from_slice(&40u32.to_le_bytes()); // DIB header size
        out.extend_from_slice(&1i32.to_le_bytes()); // width
        out.extend_from_slice(&1i32.to_le_bytes()); // height
        out.extend_from_slice(&1u16.to_le_bytes()); // planes
        out.extend_from_slice(&24u16.to_le_bytes()); // bits per pixel
        out.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
        out.extend_from_slice(&4u32.to_le_bytes()); // image size
        out.extend_from_slice(&2835i32.to_le_bytes()); // x pixels per metre
        out.extend_from_slice(&2835i32.to_le_bytes()); // y pixels per metre
        out.extend_from_slice(&0u32.to_le_bytes()); // palette entries used
        out.extend_from_slice(&0u32.to_le_bytes()); // palette entries required
        out.extend_from_slice(&[0, 0, 255, 0]); // one BGR pixel, then the row pad
        out
    }

    /// BMP bytes labelled PNG are refused on every platform (§15 D600). The
    /// `Corrupt` assertion bites only under `cargo test --workspace`, which
    /// compiles the `bmp` decoder; the `signature_is_accepted` ones bite under
    /// either. Control: `a_png_is_still_a_png`.
    #[test]
    fn a_format_outside_the_four_is_refused_whatever_the_platform_compiled() {
        // The fixture has to actually be a BMP.
        assert_eq!(
            image::guess_format(&bmp_1x1()).ok(),
            Some(image::ImageFormat::Bmp),
            "the fixture is not a BMP"
        );
        // The guard itself, which says the same thing under `-p` and `--workspace`.
        assert!(
            !signature_is_accepted(&bmp_1x1()),
            "a fifth format is refused by the code, whatever cargo compiled"
        );
        assert!(
            signature_is_accepted(&png_2x2()),
            "and the four are not refused"
        );

        let mut store = ImageStore::new();
        assert_eq!(
            store.insert(&id("mislabelled"), &bmp_1x1(), ImageFormat::Png),
            Err(DecodeError::Corrupt),
            "BMP bytes under a PNG label are not one of the four v1 accepts"
        );
        assert!(store.is_empty(), "and nothing is held");
    }

    /// The control for the guard above: an accepted format still decodes, pixels
    /// and all.
    #[test]
    fn a_png_is_still_a_png() {
        let mut store = ImageStore::new();
        assert_eq!(
            store.insert(&id("ok"), &png_2x2(), ImageFormat::Png),
            Ok((2, 2))
        );
        let data = store.get(&id("ok")).expect("decoded");
        assert_eq!(data.data.as_ref()[..4], [255, 0, 0, 255], "the red pixel");
    }

    /// A picture's RGBA expansion is bounded in RGBA bytes. The control matters as
    /// much: a 50 MP camera file (240 MB) must be accepted. A cap on the encoded
    /// file bytes stays green here. flip: delete the guard in `decode` → fails at
    /// the `Err` assertion.
    #[test]
    fn a_pictures_rgba_expansion_is_bounded_in_rgba_bytes() {
        // 9000² is 324 MB of RGBA — over the cap — from a file of ~100 KB.
        let bytes = gray_png(9000, 9000);
        let mut store = ImageStore::new();
        let got = store.insert(&id("huge"), &bytes, ImageFormat::Png);

        assert_eq!(
            got,
            Err(DecodeError::TooMuchPixelData {
                width: 9000,
                height: 9000,
                bytes: 9000 * 9000 * 4,
            }),
            "a {} byte file expanding to 324 MB is refused",
            bytes.len()
        );
        assert!(
            store.is_empty(),
            "and nothing is held: {} bytes",
            store.bytes_held()
        );

        // The control: 9504×6336 is 240 MB and must come in.
        let mut store = ImageStore::new();
        let camera = gray_png(9504, 6336);
        assert_eq!(
            store.insert(&id("a7rv"), &camera, ImageFormat::Png),
            Ok((9504, 6336)),
            "a 50 MP photograph is not what this cap is for"
        );
    }

    #[test]
    fn a_png_decodes_to_straight_alpha_rgba() {
        let mut store = ImageStore::new();
        let size = store
            .insert(&id("a"), &png_2x2(), ImageFormat::Png)
            .expect("a 2x2 PNG decodes");
        assert_eq!(size, (2, 2));

        let data = store.get(&id("a")).unwrap();
        assert_eq!(data.format, PenikoFormat::Rgba8);
        assert_eq!(
            data.alpha_type,
            ImageAlphaType::Alpha,
            "the backends premultiply; claiming premultiplied here doubles it"
        );
        assert_eq!(data.data.data().len(), 2 * 2 * 4);
        assert_eq!(
            &data.data.data()[0..4],
            &[255, 0, 0, 255],
            "top-left is red"
        );
        assert_eq!(
            &data.data.data()[12..16],
            &[0, 0, 0, 0],
            "bottom-right is transparent"
        );
    }

    /// The same id asked for twice does not decode twice.
    #[test]
    fn a_second_ask_for_the_same_id_reuses_the_decoded_buffer() {
        let mut store = ImageStore::new();
        store
            .insert(&id("a"), &png_2x2(), ImageFormat::Png)
            .unwrap();
        let first = store.get(&id("a")).unwrap().data.data().as_ptr();

        // Different bytes under the same id cannot happen honestly (an id is a
        // content hash); the unchanged *pointer* proves nothing was decoded.
        store
            .insert(&id("a"), &[0xFF; 16], ImageFormat::Png)
            .unwrap();
        assert_eq!(store.len(), 1);
        assert_eq!(
            store.get(&id("a")).unwrap().data.data().as_ptr(),
            first,
            "the second insert re-decoded instead of hitting the cache"
        );
    }

    #[test]
    fn corrupt_bytes_are_refused_once_and_remembered() {
        let mut store = ImageStore::new();
        let err = store.insert(&id("bad"), b"not an image", ImageFormat::Png);
        assert_eq!(err, Err(DecodeError::Corrupt));
        assert_eq!(store.get(&id("bad")), None);
        assert_eq!(store.failure(&id("bad")), Some(&DecodeError::Corrupt));
        assert!(store.is_empty(), "a refusal must not occupy the budget");
    }

    /// Pixels decoded elsewhere are held under their id, answer `get` and replace a
    /// refusal remembered for it.
    ///
    /// flip: `adopt` leaving `failed` alone → fails at "the refusal is forgotten".
    #[test]
    fn adopted_pixels_are_held_and_forget_a_refusal() {
        let mut store = ImageStore::new();
        let _ = store.insert(&id("a"), b"not an image", ImageFormat::Png);
        let pixels = decode(&png_2x2(), ImageFormat::Png).expect("a PNG");
        store.adopt(&id("a"), pixels);
        assert_eq!(
            store.get(&id("a")).map(|d| (d.width, d.height)),
            Some((2, 2))
        );
        assert_eq!(store.failure(&id("a")), None, "the refusal is forgotten");
        assert_eq!(store.insert(&id("a"), &[], ImageFormat::Png), Ok((2, 2)));
    }

    /// A mislabelled image decodes as what it is; the bytes are the authority.
    #[test]
    fn the_claimed_format_does_not_have_to_be_right() {
        let mut store = ImageStore::new();
        let size = store.insert(&id("a"), &png_2x2(), ImageFormat::Jpeg);
        assert_eq!(size, Ok((2, 2)), "a PNG labelled JPEG still decodes");
    }

    /// A square PNG `n`×`n`, decoding to `n * n * 4` bytes.
    fn png_square(n: u32) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut out, n, n);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut w = enc.write_header().unwrap();
            w.write_image_data(&vec![128u8; (n * n * 4) as usize])
                .unwrap();
        }
        out
    }

    /// A document carrying `ids`, each an `n`×`n` embedded PNG.
    fn doc_with(ids: &[&str], n: u32) -> mastik_core::Document {
        let mut source = mastik_core::IdSource::new(3);
        let mut doc = mastik_core::Document::new(source.mint());
        let ops = ids
            .iter()
            .map(|s| mastik_core::Operation::AddImage {
                id: ImageId((*s).into()),
                entry: mastik_core::ImageEntry {
                    source: CoreSource::Embedded(png_square(n).into()),
                    format: ImageFormat::Png,
                    width: n,
                    height: n,
                },
            })
            .collect();
        doc.apply(&mastik_core::Transaction(ops)).unwrap();
        doc
    }

    /// `prepare` decodes what the document carries and counts decoded bytes.
    #[test]
    fn prepare_decodes_the_documents_images_and_counts_their_decoded_size() {
        let doc = doc_with(&["a", "b"], 8);
        let mut store = ImageStore::new();
        store.prepare(&doc);
        assert_eq!(store.len(), 2);
        assert_eq!(
            store.bytes_held(),
            2 * 8 * 8 * 4,
            "the budget counts decoded RGBA, not the encoded PNG"
        );
    }

    /// An image the document no longer carries is dropped, oldest first, once that
    /// puts the store over budget, and not before.
    #[test]
    fn an_image_the_document_dropped_is_evicted_oldest_first_when_over_budget() {
        let one = 8 * 8 * 4;
        // Room for exactly three.
        let mut store = ImageStore::with_budget(one * 3);

        // Two entries must go stale at different times and both survive to the
        // eviction, or the id tie-break decides without `touched` being read.
        store.prepare(&doc_with(&["a", "b", "c"], 8));
        store.prepare(&doc_with(&["b", "c"], 8)); // "a" goes stale at clock 2
        store.prepare(&doc_with(&["c"], 8)); // "b" goes stale at clock 3
        assert_eq!(store.len(), 3, "nothing is dropped while under budget");

        store.prepare(&doc_with(&["c", "d"], 8)); // "d" pushes it over

        assert_eq!(store.bytes_held(), one * 3, "back to the budget, not below");
        assert!(
            store.get(&ImageId("c".into())).is_some(),
            "still referenced"
        );
        assert!(store.get(&ImageId("d".into())).is_some(), "just decoded");
        assert!(
            store.get(&ImageId("a".into())).is_none(),
            "the *oldest* stale entry is the one that goes"
        );
        assert!(
            store.get(&ImageId("b".into())).is_some(),
            "eviction stops at the budget rather than clearing everything stale"
        );
    }

    /// A stand-in the document never carries outlives every `prepare` over
    /// budget, adopted between or not, until it is forgotten.
    /// flip: `stand_in` leaving the entry at the clock → fails at "kept over
    /// budget".
    #[test]
    fn a_stand_in_is_never_evicted() {
        let one = 8 * 8 * 4;
        let mut store = ImageStore::with_budget(one);
        let id = ImageId("retouch:a:1".into());
        store.stand_in(&id, filled(16, 16, [9, 9, 9, 255]));
        store.prepare(&doc_with(&["a"], 8));
        store.adopt(&id, filled(16, 16, [9, 9, 9, 255]));
        store.prepare(&doc_with(&["a"], 8));
        assert!(store.get(&id).is_some(), "kept over budget");
        store.forget(&id);
        assert!(store.get(&id).is_none());
    }

    /// Nothing the document still carries is ever evicted, however far over budget
    /// that leaves the store; otherwise it would decode and evict every frame
    /// (§15 D160).
    #[test]
    fn an_image_the_document_still_carries_is_never_evicted() {
        let one = 8 * 8 * 4;
        // Room for less than one of them.
        let mut store = ImageStore::with_budget(one / 2);
        let doc = doc_with(&["a", "b", "c"], 8);

        for _ in 0..3 {
            store.prepare(&doc);
            assert_eq!(
                store.len(),
                3,
                "a referenced image was evicted, so the next frame re-decodes it"
            );
        }
        assert_eq!(store.bytes_held(), one * 3, "over budget, and correctly so");
    }

    /// A linked image is not decoded by `prepare`; until something calls `insert`
    /// with its bytes it behaves as a missing image.
    #[test]
    fn a_linked_image_is_left_for_its_caller_to_supply() {
        let mut source = mastik_core::IdSource::new(5);
        let mut doc = mastik_core::Document::new(source.mint());
        let id = ImageId("linked".into());
        doc.apply(&mastik_core::Transaction(vec![
            mastik_core::Operation::AddImage {
                id: id.clone(),
                entry: mastik_core::ImageEntry {
                    source: CoreSource::Linked("/photos/hero.png".into()),
                    format: ImageFormat::Png,
                    width: 8,
                    height: 8,
                },
            },
        ]))
        .unwrap();

        let mut store = ImageStore::new();
        store.prepare(&doc);
        assert!(store.is_empty(), "prepare must not read the filesystem");
        assert_eq!(store.get(&id), None);

        // And once its caller supplies the bytes, it is an image like any other.
        store.insert(&id, &png_square(8), ImageFormat::Png).unwrap();
        assert!(store.get(&id).is_some());
    }

    mod adjust_tests {
        use super::*;

        fn reference(name: &str, set: impl FnOnce(&mut ImageAdjust)) -> ImageRef {
            let mut r = ImageRef::new(id(name));
            set(&mut r.adjust);
            r
        }

        /// A store already holding one `n`×`n` picture under `"a"`.
        fn store_with(n: u32, previews: bool) -> ImageStore {
            let mut store = if previews {
                ImageStore::interactive()
            } else {
                ImageStore::new()
            };
            store
                .insert(&id("a"), &png_square(n), ImageFormat::Png)
                .expect("the fixture decodes");
            store
        }

        /// An unadjusted picture costs no second buffer or cache entry; the
        /// pointer is the assertion, as a copy would look identical on screen.
        #[test]
        fn an_unadjusted_picture_resolves_to_the_decode_itself() {
            let store = store_with(8, true);
            let plain = ImageRef::new(id("a"));
            let px = store.pixels(&plain).expect("the store holds it");
            assert_eq!(px.to_source, Affine::IDENTITY);
            assert_eq!(
                px.data.data.data().as_ptr(),
                store.get(&id("a")).unwrap().data.data().as_ptr(),
                "a neutral adjustment must hand back the decode, not a copy of it"
            );
            assert!(
                !store.wants_frame(),
                "and it must not leave a promotion owed"
            );
        }

        /// The key is the picture and what was done to it.
        #[test]
        fn adjusted_pixels_are_keyed_by_the_picture_and_the_adjustment() {
            let store = store_with(8, false);
            let warm = store
                .pixels(&reference("a", |a| a.temperature = 0.5))
                .unwrap();
            let cool = store
                .pixels(&reference("a", |a| a.temperature = -0.5))
                .unwrap();
            assert_ne!(
                warm.data.data.data(),
                cool.data.data.data(),
                "two adjustments of one picture are two pictures"
            );

            let again = store
                .pixels(&reference("a", |a| a.temperature = 0.5))
                .unwrap();
            assert_eq!(
                again.data.data.data().as_ptr(),
                warm.data.data.data().as_ptr(),
                "the same adjustment asked for twice re-did the work"
            );
        }

        /// An export store never answers with a preview, however large the
        /// picture. Asserted on the dimensions, not a flag.
        #[test]
        fn only_an_interactive_store_ever_reduces_a_picture() {
            let big = PREVIEW_EDGE * 2;
            let r = reference("a", |a| a.exposure = 0.5);

            let exact = store_with(big, false);
            let px = exact.pixels(&r).expect("held");
            assert_eq!(
                (px.data.width, px.data.height),
                (big, big),
                "an export store must adjust the picture, not a reduction of it"
            );
            assert_eq!(px.to_source, Affine::IDENTITY);

            let live = store_with(big, true);
            let px = live.pixels(&r).expect("held");
            assert!(
                px.data.width >= PREVIEW_EDGE && px.data.width < big,
                "the canvas answers a fresh adjustment with a reduction that stops \
                 at the floor, got {}",
                px.data.width
            );
            assert_ne!(px.to_source, Affine::IDENTITY);
        }

        /// The width of the preview an interactive store answers for an `n`-pixel
        /// square picture.
        fn preview_width(n: u32) -> u32 {
            let mut store = ImageStore::interactive();
            store
                .insert(&id("a"), &png_square(n), ImageFormat::Png)
                .expect("the fixture decodes");
            store
                .pixels(&reference("a", |a| a.exposure = 0.5))
                .expect("held")
                .data
                .width
        }

        /// `PREVIEW_EDGE` is a floor: a picture merely over it, and within
        /// `PREVIEW_PIXELS`, is not reduced, and one that is reduced for the floor
        /// alone never drops below it. flip: round the factor up in
        /// `preview_reduced` → the first loop fails, as every size reduces.
        #[test]
        fn a_picture_just_over_the_floor_keeps_all_of_itself() {
            let probe = preview_width;
            for n in [PREVIEW_EDGE + 1, 1414] {
                assert_eq!(
                    probe(n),
                    n,
                    "a {n}-pixel picture is under twice the floor and within the \
                     pixel budget, and must be left alone"
                );
            }
            for n in [PREVIEW_EDGE * 2, PREVIEW_EDGE * 3 + 7] {
                let got = probe(n);
                assert!(
                    (PREVIEW_EDGE..n).contains(&got),
                    "a {n}-pixel picture reduced to {got}, outside [{PREVIEW_EDGE}, {n})"
                );
            }
        }

        /// A preview never holds more than `PREVIEW_PIXELS`, even where the edge
        /// floor alone would leave it larger (a 2047 square: 4.2 Mpx).
        /// flip: `preview_reduced` without its budget loop → fails at 1415.
        #[test]
        fn a_preview_stays_within_its_pixel_budget() {
            for n in [1415, PREVIEW_EDGE * 2 - 1, 2900, 4032] {
                let got = u64::from(preview_width(n));
                assert!(
                    got * got <= PREVIEW_PIXELS,
                    "a {n}-pixel square previewed at {got}², over the budget"
                );
            }
        }

        /// The tables agree with `AdjustPipeline::apply` (§15 D186); a drifted table
        /// would still look like a photograph. One level of tolerance: the tables
        /// round twice, and the curve reads the matrix at `CURVE_STEPS` levels, fine
        /// enough under the steepest curve the end points make.
        /// flip: the curve read at the matrix's rounded byte → fails at the end
        /// points that meet.
        #[test]
        fn the_table_agrees_with_the_function_it_compiles() {
            let sliders = [
                ImageAdjust {
                    exposure: 0.8,
                    ..ImageAdjust::NEUTRAL
                },
                ImageAdjust {
                    contrast: -0.6,
                    ..ImageAdjust::NEUTRAL
                },
                ImageAdjust {
                    saturation: 1.0,
                    ..ImageAdjust::NEUTRAL
                },
                ImageAdjust {
                    temperature: 0.9,
                    tint: -0.7,
                    ..ImageAdjust::NEUTRAL
                },
                ImageAdjust {
                    highlights: -1.0,
                    ..ImageAdjust::NEUTRAL
                },
                ImageAdjust {
                    shadows: 1.0,
                    ..ImageAdjust::NEUTRAL
                },
                // Everything at once, and hard enough that the matrix overshoots
                // white — the case where the two spellings' clamps have to agree.
                ImageAdjust {
                    exposure: 1.0,
                    contrast: 0.7,
                    saturation: -0.5,
                    temperature: -0.8,
                    tint: 0.6,
                    highlights: -0.9,
                    shadows: 0.4,
                    ..ImageAdjust::NEUTRAL
                },
                ImageAdjust {
                    hue: 0.6,
                    greyscale: 0.3,
                    ..ImageAdjust::NEUTRAL
                },
                ImageAdjust {
                    invert: 0.8,
                    duotone: 0.7,
                    ..ImageAdjust::NEUTRAL
                },
                // End points that meet: a step at 0.5, the curve's steepest.
                ImageAdjust {
                    exposure: 0.5,
                    black_point: 0.5,
                    white_point: 0.5,
                    ..ImageAdjust::NEUTRAL
                },
                ImageAdjust {
                    contrast: 0.3,
                    black_point: 0.4,
                    white_point: 0.55,
                    fade: 0.2,
                    ..ImageAdjust::NEUTRAL
                },
            ];
            let mut worst = 0i32;
            for adj in sliders {
                let p = adj.pipeline().expect("a moved slider");
                let lut = AdjustLut::build(&p);
                // Coarse enough to run fast and fine enough to hit both ends,
                // every corner of the colour cube, and the middle.
                for r in (0..=255u32).step_by(17) {
                    for g in (0..=255u32).step_by(17) {
                        for b in (0..=255u32).step_by(17) {
                            let rgb = [r as u8, g as u8, b as u8];
                            let want = p
                                .apply(rgb.map(|c| c as f32 / 255.0))
                                .map(|c| (c * 255.0 + 0.5) as u8);
                            let got = lut.apply(rgb);
                            for c in 0..3 {
                                let d = (want[c] as i32 - got[c] as i32).abs();
                                worst = worst.max(d);
                                assert!(
                                    d <= 1,
                                    "{adj:?} on {rgb:?}: the function says {want:?}, \
                                     the table says {got:?}"
                                );
                            }
                        }
                    }
                }
            }
            assert!(worst <= 1, "worst channel difference was {worst}");
        }

        /// A duotone colour far outside 0..1, which any finite value in a file
        /// can be, clamps in the table as the function and SVG clamp it, rather
        /// than wrapping (or panicking with overflow checks on).
        /// flip: `AdjustLut::apply` summing in `i32` → fails (overflow panic).
        #[test]
        fn an_extreme_duotone_clamps_and_never_wraps() {
            let adj = ImageAdjust {
                duotone: 1.0,
                duotone_light: mastik_core::peniko::Color::new([40_000.0, 0.0, 0.0, 1.0]),
                ..ImageAdjust::NEUTRAL
            };
            let p = adj.pipeline().expect("finite, so drawn");
            let want = p.apply([1.0; 3]).map(|c| (c * 255.0 + 0.5) as u8);
            assert_eq!(AdjustLut::build(&p).apply([255; 3]), want);
            assert_eq!(want[0], 255, "red clamps high");
        }

        /// Terms of opposite sign each too large for `i32` keep the sign of their
        /// sum: a duotone from red −40 000 to +40 000 turns a green pixel's red
        /// on, as the function and SVG do.
        /// flip: `AdjustLut::build` making its terms as `i32` → fails at "red".
        #[test]
        fn an_extreme_duotone_keeps_the_sign_of_saturated_terms() {
            let adj = ImageAdjust {
                duotone: 1.0,
                duotone_dark: mastik_core::peniko::Color::new([-40_000.0, 0.0, 0.0, 1.0]),
                duotone_light: mastik_core::peniko::Color::new([40_000.0, 0.0, 0.0, 1.0]),
                ..ImageAdjust::NEUTRAL
            };
            let p = adj.pipeline().expect("finite, so drawn");
            let want = p.apply([0.0, 1.0, 0.0]).map(|c| (c * 255.0 + 0.5) as u8);
            assert_eq!(want[0], 255, "the function turns red on");
            assert_eq!(AdjustLut::build(&p).apply([0, 255, 0]), want, "red");
        }

        /// A reduction maps back onto the source's box corner to corner, at sizes
        /// the factor does not divide, where a map built from the factor is wrong.
        #[test]
        fn a_reduced_picture_maps_onto_the_source_box_corner_to_corner() {
            for n in [PREVIEW_EDGE * 2 + 33, PREVIEW_EDGE * 3 + 7] {
                let store = store_with(n, true);
                let px = store
                    .pixels(&reference("a", |a| a.exposure = 0.5))
                    .expect("held");
                // A size that is not reduced would make the assertions below trivial.
                assert!(px.data.width < n, "{n} was not reduced at all");
                let far = px.to_source
                    * mastik_core::kurbo::Point::new(px.data.width as f64, px.data.height as f64);
                assert!(
                    (far.x - n as f64).abs() < 1e-9 && (far.y - n as f64).abs() < 1e-9,
                    "a {n}-wide picture reduced to {} maps its far corner to {far:?}",
                    px.data.width
                );
                assert_eq!(
                    px.to_source * mastik_core::kurbo::Point::ZERO,
                    mastik_core::kurbo::Point::ZERO,
                    "and its near corner to the origin"
                );
            }
        }

        /// A picture already smaller than the preview edge is its own preview, so
        /// nothing is promoted and no repaint is owed.
        #[test]
        fn a_small_picture_is_answered_at_full_resolution_even_interactively() {
            let store = store_with(8, true);
            let px = store
                .pixels(&reference("a", |a| a.exposure = 0.5))
                .expect("held");
            assert_eq!((px.data.width, px.data.height), (8, 8));
            assert!(
                !store.wants_frame(),
                "nothing was reduced, so no frame is owed"
            );
        }

        /// A settled adjustment is promoted and a moving one is not; the failure
        /// modes mirror each other, so it is one test. The drag half asserts
        /// `derived_full_len`, not the width: a fresh key always gets a preview, and
        /// the eager rule's fault is a full buffer only the count can see. The
        /// promotion is built off the frame: the frame that starts it still draws
        /// the preview.
        ///
        /// flip: `promote_settled` building the buffer on the frame (its no-thread
        /// fallback) → fails at "the frame that settled it waited".
        #[test]
        fn a_settled_adjustment_reaches_full_resolution_and_a_moving_one_does_not() {
            let n = PREVIEW_EDGE * 2;
            let mut store = store_with(n, true);
            let doc = doc_with(&[], 8);

            // A slider being dragged: a different value every frame.
            for i in 0..8 {
                store.prepare(&doc);
                let px = store
                    .pixels(&reference("a", |a| a.exposure = 0.1 * (i + 1) as f32))
                    .expect("held");
                assert!(
                    px.data.width < n,
                    "frame {i} of a drag was answered at full resolution"
                );
                assert_eq!(
                    store.derived_full_len(),
                    0,
                    "frame {i} of a drag built a full-resolution buffer nothing will draw"
                );
                assert!(
                    store.wants_frame(),
                    "a preview is showing, so a frame is owed"
                );
            }

            // Released: the same value every frame from here on. The third frame's
            // prepare is the first to see it asked twice, and starts the worker.
            let settled = reference("a", |a| a.exposure = 0.95);
            let mut widths = Vec::new();
            let generation = store.generation();
            for _ in 0..3 {
                store.prepare(&doc);
                widths.push(store.pixels(&settled).expect("held").data.width);
            }
            assert!(
                widths.iter().all(|w| *w < n),
                "the frame that settled it waited for the full pass: {widths:?}"
            );
            assert!(
                store.promotion.is_some(),
                "the full pass is under way off the frame"
            );
            store.settle_promotion();
            store.prepare(&doc);
            widths.push(store.pixels(&settled).expect("held").data.width);
            assert!(
                widths.last() == Some(&n),
                "a slider that stopped never reached full resolution: {widths:?}"
            );
            assert!(
                !store.wants_frame(),
                "and once it is the picture, no more frames are owed"
            );
            assert_ne!(
                store.generation(),
                generation,
                "the promotion must move the generation, or a kept canvas goes on showing the preview"
            );
        }

        /// A value the slider left while its full pass was under way is let go:
        /// the next value to settle starts its own at once, and the left one never
        /// lands.
        ///
        /// flip: `promote_settled` waiting on any promotion in flight, whether its
        /// entry is held or not → fails at "the newly settled value waited".
        #[test]
        fn a_promotion_the_slider_left_is_let_go() {
            let n = PREVIEW_EDGE * 2;
            let mut store = store_with(n, true);
            let doc = doc_with(&[], 8);
            let left = reference("a", |a| a.exposure = 0.5);
            for _ in 0..3 {
                store.prepare(&doc);
                store.pixels(&left);
            }
            let started = store.promotion.as_ref().map(|p| p.key.clone());
            assert_eq!(
                started,
                Some((id("a"), AdjustKey::of(&left.adjust))),
                "fixture: the first value's full pass is under way"
            );
            // Moved on and held: the first value's preview goes stale.
            let held = reference("a", |a| a.exposure = -0.5);
            for _ in 0..3 {
                store.prepare(&doc);
                store.pixels(&held);
            }
            assert_eq!(
                store.promotion.as_ref().map(|p| p.key.clone()),
                Some((id("a"), AdjustKey::of(&held.adjust))),
                "the newly settled value waited on one nobody will draw"
            );
            store.settle_promotion();
            store.prepare(&doc);
            assert_eq!(store.pixels(&held).expect("held").data.width, n);
            assert!(!store.holds_derived(&left), "the left value went");
            assert_eq!(store.derived_full_len(), 1, "and only the held one landed");
        }

        /// A scrolled-past preview is dropped and a full-resolution answer is kept.
        #[test]
        fn a_stale_preview_is_dropped_where_a_stale_full_answer_is_not() {
            let n = PREVIEW_EDGE * 2;
            let mut store = store_with(n, true);
            let doc = doc_with(&[], 8);

            // One adjustment held still long enough to be promoted...
            let kept = reference("a", |a| a.exposure = 0.5);
            for _ in 0..3 {
                store.prepare(&doc);
                store.pixels(&kept);
            }
            store.settle_promotion();
            store.prepare(&doc);
            store.pixels(&kept);
            assert_eq!(store.derived_full_len(), 1, "fixture: it was promoted");
            assert_eq!(store.derived_len(), 1);

            // ...then a run of values nobody comes back to.
            for i in 0..5 {
                store.prepare(&doc);
                store.pixels(&reference("a", |a| a.contrast = 0.1 * (i + 1) as f32));
            }
            // Several frames with nothing asking, so every preview has gone stale.
            for _ in 0..4 {
                store.prepare(&doc);
            }
            assert_eq!(
                store.derived_len(),
                1,
                "the previews outlived the drag that made them"
            );
            assert_eq!(
                store.pixels(&kept).expect("held").data.width,
                n,
                "and the settled answer survived rather than being swept with them"
            );
        }

        /// Derived pixels go when their picture does; they would be unreachable.
        #[test]
        fn dropping_a_picture_drops_what_was_derived_from_it() {
            let one = 8 * 8 * 4;
            let mut store = ImageStore::with_budget(one);
            store.prepare(&doc_with(&["a"], 8));
            store
                .pixels(&reference("a", |adj| adj.exposure = 0.5))
                .expect("held");
            assert_eq!(store.derived_len(), 1);

            // "a" leaves the document and is pushed out by two that do not fit
            // beside it.
            store.prepare(&doc_with(&["b"], 8));
            store.prepare(&doc_with(&["b"], 8));
            assert!(store.get(&id("a")).is_none(), "the fixture evicted it");
            assert_eq!(
                store.derived_len(),
                0,
                "its adjusted buffer is unreachable and must go with it"
            );
        }

        /// An export-shaped run stays under the derived budget. No `prepare`, so
        /// the clock stands at 0 and every entry is live, as in an export. flip:
        /// remove the `trim_derived` call from `pixels`, or filter its candidates
        /// to `!live(d.asked)` → each fails at the final count (the second leaves
        /// `a_stale_derived_buffer_goes_before_a_live_one` green).
        #[test]
        fn an_export_shaped_run_does_not_exceed_the_derived_budget() {
            let mut store = store_with(16, false);
            store.set_derived_budget(16 * 16 * 4 * 3);

            // The export's own shape: the clock stands still and six distinct
            // adjustments are read once each.
            for i in 0..6 {
                let r = reference("a", |a| a.exposure = 0.1 * (i as f32 + 1.0));
                assert!(store.pixels(&r).is_some(), "each read must answer");
                if i == 0 {
                    // The fixture: a built buffer must fit the budget.
                    assert_eq!(
                        store.derived_len(),
                        1,
                        "the fixture: one buffer must fit the budget"
                    );
                }
            }

            assert_eq!(
                store.derived_len(),
                3,
                "the export path held every buffer it built"
            );
        }

        /// The atlas's reduced copies go with the buffers they were cut from: a
        /// run of adjustments asked once each leaves no more of them than the
        /// derived entries and the decode still hold.
        /// flip: `evict_derived` without its atlas `retain` → fails at the count.
        #[test]
        fn the_atlas_copies_go_with_their_buffers() {
            let mut store = store_with(64, false);
            store.atlas_factor = 2;
            store.set_derived_budget(64 * 64 * 4 * 3);
            for i in 0..12 {
                let r = reference("a", |a| a.exposure = 0.05 * (i as f32 + 1.0));
                let px = store.atlas_pixels(&r).expect("each read must answer");
                assert_eq!(px.data.width, 32, "the fixture: a reduced copy");
            }
            assert_eq!(store.atlas_len(), 12, "the fixture: one copy per buffer");
            store.evict_derived();
            assert!(
                store.atlas_len() <= store.derived_len(),
                "{} atlas copies for {} derived buffers",
                store.atlas_len(),
                store.derived_len()
            );
        }

        /// The control: a stale buffer goes before a live one (§15 D160). Survivors
        /// are read with `holds_derived`, since `pixels` rebuilds. flip: invert the
        /// sort key in `trim_derived` → fails at "the live buffer was evicted while
        /// a stale one was available".
        #[test]
        fn a_stale_derived_buffer_goes_before_a_live_one() {
            let doc = doc_with(&["a"], 16);
            let mut store = ImageStore::new();
            store.prepare(&doc);
            let one = 16 * 16 * 4;
            store.set_derived_budget(one * 3);

            let at = |e: f32| reference("a", move |a| a.exposure = e);
            store.pixels(&at(0.1));
            store.pixels(&at(0.2));
            // Three `prepare`s put the clock past `SETTLED_FRAMES`, so the two
            // above are stale by the time anything else is asked for.
            for _ in 0..3 {
                store.prepare(&doc);
            }
            store.pixels(&at(0.3));
            assert_eq!(
                store.derived_len(),
                3,
                "the fixture: three buffers, two of them stale, and under budget"
            );

            store.pixels(&at(0.4));
            assert_eq!(store.derived_len(), 3, "the budget still holds");

            // Asked of `holds_derived`, not `pixels`, which would rebuild.
            assert!(
                store.holds_derived(&at(0.3)),
                "the live buffer was evicted while a stale one was available"
            );
            assert!(
                store.holds_derived(&at(0.4)),
                "and the one just built must never be a candidate"
            );
            assert!(
                !store.holds_derived(&at(0.1)),
                "the oldest stale buffer is the one that should have gone"
            );
        }
    }

    mod thumb_tests {
        use super::*;

        /// A `w`×`h` PNG with the pixels given, RGBA and row-major.
        fn png_rgba(w: u32, h: u32, px: &[u8]) -> Vec<u8> {
            assert_eq!(
                px.len(),
                (w * h * 4) as usize,
                "the fixture is the wrong size"
            );
            let mut out = Vec::new();
            {
                let mut enc = png::Encoder::new(&mut out, w, h);
                enc.set_color(png::ColorType::Rgba);
                enc.set_depth(png::BitDepth::Eight);
                let mut writer = enc.write_header().unwrap();
                writer.write_image_data(px).unwrap();
            }
            out
        }

        /// The four opaque pixels of a thumbnail, as `(r, g, b)` triples in
        /// reading order.
        fn quads(data: &ImageData) -> Vec<(u8, u8, u8)> {
            data.data
                .data()
                .as_chunks::<4>()
                .0
                .iter()
                .map(|p| (p[0], p[1], p[2]))
                .collect()
        }

        const RED: [u8; 4] = [255, 0, 0, 255];
        const GREEN: [u8; 4] = [0, 255, 0, 255];
        const BLUE: [u8; 4] = [0, 0, 255, 255];
        const WHITE: [u8; 4] = [255, 255, 255, 255];

        /// A store holding a 2×2 under `"a"`: red green over blue white, asymmetric
        /// so an orientation can be read off.
        fn store_2x2() -> ImageStore {
            let mut px = Vec::new();
            for c in [RED, GREEN, BLUE, WHITE] {
                px.extend(c);
            }
            let mut store = ImageStore::interactive();
            store
                .insert(&id("a"), &png_rgba(2, 2, &px), ImageFormat::Png)
                .expect("the fixture decodes");
            store
        }

        /// A quarter turn puts the picture's top-left at the thumbnail's top-right.
        /// flip: use the forward map in `un_orient` instead of its inverse → fails
        /// at the one-quarter assertion with `green` where `blue` is expected.
        #[test]
        fn a_quarter_turn_turns_the_thumbnail_the_way_the_canvas_turns_the_picture() {
            let store = store_2x2();
            let mut r = ImageRef::new(id("a"));
            // `reduced` declines a 2×2, so the thumbnail is cut from the decode:
            // one source pixel per output pixel, and the assertion is the map alone.
            assert_eq!(
                quads(&store.thumbnail(&r, 2).expect("held")),
                vec![(255, 0, 0), (0, 255, 0), (0, 0, 255), (255, 255, 255)],
                "unturned, a thumbnail is the picture"
            );

            r.orient.quarters = 1;
            assert_eq!(
                quads(&store.thumbnail(&r, 2).expect("held")),
                vec![(0, 0, 255), (255, 0, 0), (255, 255, 255), (0, 255, 0)],
                "one quarter clockwise: the left column becomes the top row"
            );

            r.orient.quarters = 3;
            assert_eq!(
                quads(&store.thumbnail(&r, 2).expect("held")),
                vec![(0, 255, 0), (255, 255, 255), (255, 0, 0), (0, 0, 255)],
                "three quarters is the other way, and must not equal one"
            );

            r.orient = Default::default();
            r.orient.mirrored = true;
            assert_eq!(
                quads(&store.thumbnail(&r, 2).expect("held")),
                vec![(0, 255, 0), (255, 0, 0), (255, 255, 255), (0, 0, 255)],
                "mirrored swaps the columns and leaves the rows alone"
            );
        }

        /// A wide picture is centre-cropped, not fitted: a fit averages to grey and
        /// a crop from the origin answers red.
        #[test]
        fn a_wide_picture_is_cropped_to_its_middle_rather_than_squeezed_into_the_square() {
            let mut px = Vec::new();
            for c in [RED, GREEN, BLUE] {
                px.extend(c);
            }
            let mut store = ImageStore::new();
            store
                .insert(&id("wide"), &png_rgba(3, 1, &px), ImageFormat::Png)
                .expect("the fixture decodes");

            let thumb = store
                .thumbnail(&ImageRef::new(id("wide")), 1)
                .expect("held");
            assert_eq!(thumb.width, 1, "a thumbnail is square whatever it holds");
            assert_eq!(thumb.height, 1);
            assert_eq!(
                quads(&thumb),
                vec![(0, 255, 0)],
                "the centre pixel: red is a crop from the origin, and a muddy \
                 grey is a fit"
            );
        }

        /// The crop is read in the *oriented* picture's space (§5.5a): one
        /// rectangle under two orientations selects different pixels.
        #[test]
        fn the_crop_rectangle_is_normalized_to_the_oriented_picture() {
            let store = store_2x2();
            // The left half of whatever is on screen.
            let left = mastik_core::kurbo::Rect::new(0.0, 0.0, 0.5, 1.0);

            let mut upright = ImageRef::new(id("a"));
            upright.crop = left;
            assert_eq!(
                quads(&store.thumbnail(&upright, 1).expect("held")),
                // Half a pixel wide, so the block rounds out to the whole left
                // column and averages red over blue.
                vec![(128, 0, 128)],
                "upright, the left half is the red/blue column"
            );

            let mut turned = ImageRef::new(id("a"));
            turned.crop = left;
            turned.orient.quarters = 1;
            assert_eq!(
                quads(&store.thumbnail(&turned, 1).expect("held")),
                // Turned, the left column of what is shown is blue over white.
                vec![(128, 128, 255)],
                "the same rectangle over a turned picture must select different \
                 pixels, or it is being read in the source's space"
            );
        }

        /// A thumbnail must not enter the promotion machinery. The closing `pixels`
        /// call is the contrast against a store that cached nothing, and the
        /// fixture must exceed `2 · PREVIEW_EDGE`, or `wants_frame` is false
        /// whatever either function does.
        #[test]
        fn asking_for_a_thumbnail_leaves_the_adjustment_cache_alone() {
            let mut store = ImageStore::interactive();
            store
                .insert(&id("a"), &png_square(2100), ImageFormat::Png)
                .expect("the fixture decodes");
            let mut r = ImageRef::new(id("a"));
            r.adjust.exposure = 0.5;

            // Twice, since one ask could never promote whatever the implementation.
            for _ in 0..2 {
                store.thumbnail(&r, 8).expect("held");
            }
            assert_eq!(
                store.derived_len(),
                0,
                "a thumbnail must leave no adjusted buffer behind"
            );
            assert!(
                !store.wants_frame(),
                "and must not make the app owe itself a repaint"
            );

            // The contrast: the canvas's entry point does all of that.
            store.pixels(&r).expect("held");
            assert_eq!(store.derived_len(), 1);
            assert!(store.wants_frame());
        }

        /// The neutral adjustment is one key, not two: `-0.0` and `0.0` differ in
        /// bits, so raw-bit keying would give one drawing two textures.
        #[test]
        fn a_neutral_adjustment_keys_the_same_however_its_zeroes_are_signed() {
            let plain = ImageRef::new(id("a"));
            let mut negative = ImageRef::new(id("a"));
            negative.adjust.exposure = -0.0;
            assert_ne!(
                negative.adjust.exposure.to_bits(),
                plain.adjust.exposure.to_bits(),
                "the fixture is in the state this test is about"
            );
            assert_eq!(ThumbKey::of(&plain, 16), ThumbKey::of(&negative, 16));

            // And the things that *do* change the drawing change the key.
            let mut adjusted = ImageRef::new(id("a"));
            adjusted.adjust.exposure = 0.5;
            assert_ne!(ThumbKey::of(&plain, 16), ThumbKey::of(&adjusted, 16));
            let mut cropped = ImageRef::new(id("a"));
            cropped.crop = mastik_core::kurbo::Rect::new(0.0, 0.0, 0.5, 1.0);
            assert_ne!(ThumbKey::of(&plain, 16), ThumbKey::of(&cropped, 16));
            let mut turned = ImageRef::new(id("a"));
            turned.orient.quarters = 1;
            assert_ne!(ThumbKey::of(&plain, 16), ThumbKey::of(&turned, 16));
            assert_ne!(ThumbKey::of(&plain, 16), ThumbKey::of(&plain, 32));

            // The framing mode is deliberately *not* in it: a thumbnail has no
            // box for Fill and Fit to disagree about.
            let mut fitted = ImageRef::new(id("a"));
            fitted.fit = mastik_core::ImageFit::Fit;
            assert_eq!(ThumbKey::of(&plain, 16), ThumbKey::of(&fitted, 16));
        }

        /// The reduced base is cut once per picture and shared by every thumbnail.
        #[test]
        fn every_thumbnail_of_one_picture_shares_one_reduced_base() {
            let mut store = ImageStore::interactive();
            store
                .insert(&id("a"), &png_square(512), ImageFormat::Png)
                .expect("the fixture decodes");
            let mut r = ImageRef::new(id("a"));
            for step in 0..5i16 {
                r.adjust.exposure = 0.1 * f32::from(step);
                store.thumbnail(&r, 16).expect("held");
            }
            let cache = store.derived.lock().unwrap();
            assert_eq!(cache.thumb_base.len(), 1, "one base for five thumbnails");
            let base = &cache.thumb_base[&(id("a"), 0)];
            assert!(
                base.width <= 2 * THUMB_BASE && base.width >= THUMB_BASE,
                "reduced by a whole factor towards the floor, not past it: {}",
                base.width
            );
        }

        /// The reduced base goes when its picture does, not when the last
        /// adjustment does: a thumbnail leaves no derived entry, so the `small`
        /// rule would recut the base every `prepare`.
        #[test]
        fn a_thumbnail_base_goes_when_its_picture_does_and_not_before() {
            let one = 8 * 8 * 4;
            let mut store = ImageStore::with_budget(one);
            store.prepare(&doc_with(&["a"], 8));
            store.thumbnail(&ImageRef::new(id("a")), 4).expect("held");
            assert_eq!(store.derived.lock().unwrap().thumb_base.len(), 1);

            // Surviving a `prepare` is the half that fails against the `small` rule.
            store.prepare(&doc_with(&["a"], 8));
            assert_eq!(
                store.derived.lock().unwrap().thumb_base.len(),
                1,
                "the base was thrown away while its picture was still on screen"
            );

            // "a" leaves the document and is pushed out by one that does not fit
            // beside it.
            store.prepare(&doc_with(&["b"], 8));
            store.prepare(&doc_with(&["b"], 8));
            assert!(store.get(&id("a")).is_none(), "the fixture evicted it");
            assert!(
                store.derived.lock().unwrap().thumb_base.is_empty(),
                "the base outlived the picture it was cut from"
            );
        }
    }

    /// A 2×2 GIF of one solid colour per frame, each shown for its delay in ms.
    fn gif(frames: &[([u8; 4], u32)]) -> Vec<u8> {
        use image::{Delay, Frame, RgbaImage};
        let mut out = Vec::new();
        {
            let mut enc = image::codecs::gif::GifEncoder::new(&mut out);
            for &(px, ms) in frames {
                let buffer = RgbaImage::from_pixel(2, 2, image::Rgba(px));
                let delay = Delay::from_numer_denom_ms(ms, 1);
                enc.encode_frame(Frame::from_parts(buffer, 0, 0, delay))
                    .unwrap();
            }
        }
        out
    }

    const RED: [u8; 4] = [255, 0, 0, 255];
    const GREEN: [u8; 4] = [0, 255, 0, 255];
    const BLUE: [u8; 4] = [0, 0, 255, 255];

    fn gif_doc(bytes: Vec<u8>) -> mastik_core::Document {
        let mut source = mastik_core::IdSource::new(3);
        let mut doc = mastik_core::Document::new(source.mint());
        let op = mastik_core::Operation::AddImage {
            id: id("g"),
            entry: mastik_core::ImageEntry {
                source: CoreSource::Embedded(bytes.into()),
                format: ImageFormat::Gif,
                width: 2,
                height: 2,
            },
        };
        doc.apply(&mastik_core::Transaction(vec![op])).unwrap();
        doc
    }

    fn first_pixel(px: &Pixels) -> [u8; 4] {
        let d = px.data.data.data();
        [d[0], d[1], d[2], d[3]]
    }

    /// Three frames of 100, 200 and 0 ms (read as 100, as a browser does).
    fn three() -> mastik_core::Document {
        gif_doc(gif(&[(RED, 100), (GREEN, 200), (BLUE, 0)]))
    }

    /// A GIF shows the frame its poster names with the clock stopped or while
    /// held, and the clock's frame, wrapped at its length, while it runs.
    ///
    /// flip: `decode_frames` dropping the floor on a zero delay → fails at
    /// "the length counts the floor"; `moment` ignoring `held` → fails at "held".
    #[test]
    fn a_gif_plays_on_the_clock_and_stops_at_its_poster() {
        let mut store = ImageStore::new().playing();
        store.prepare(&three());
        let m = store.motion(&id("g")).expect("the GIF moves").clone();
        assert_eq!(m.frame_count(), 3);
        assert!(
            (m.length() - 0.4).abs() < 1e-9,
            "the length counts the floor"
        );
        let at = |store: &ImageStore, poster: f64| {
            let r = ImageRef {
                poster,
                ..ImageRef::new(id("g"))
            };
            first_pixel(&store.pixels(&r).unwrap())
        };
        assert_eq!(
            at(&store, 0.0),
            RED,
            "the first frame is the default poster"
        );
        assert_eq!(at(&store, 0.15), GREEN, "a chosen poster");
        store.set_time(Some(0.35));
        assert_eq!(at(&store, 0.0), BLUE, "the clock wins over the poster");
        store.hold(Some(id("g")));
        assert_eq!(at(&store, 0.15), GREEN, "held at its poster while scrubbed");
        store.hold(None);
        store.set_time(Some(0.45));
        assert_eq!(at(&store, 0.0), RED, "wrapped at the length");
        store.set_time(None);
        assert_eq!(at(&store, 0.15), GREEN, "stopped again");
    }

    /// Only a moving picture the drawing asked for is waited on, and a frame
    /// change moves the generation only for one on show, and never the still one.
    ///
    /// flip: `begin_draw` not clearing → fails at "nothing on show";
    /// `set_time` not counting its move as a frame → fails at "no still change".
    #[test]
    fn only_a_gif_on_show_asks_for_frames() {
        let mut store = ImageStore::new();
        store.prepare(&three());
        store.set_time(Some(0.05));
        assert_eq!(store.next_frame_in(), None, "never drawn");
        let g0 = store.generation();
        store.set_time(Some(0.15));
        assert_eq!(store.generation(), g0, "off screen, no new drawing");
        store.pixels(&ImageRef::new(id("g"))).unwrap();
        let due = store.next_frame_in().expect("on show");
        assert!((due - 0.15).abs() < 1e-9, "green ends at 0.3: {due}");
        store.set_time(Some(0.2));
        assert_eq!(store.generation(), g0, "the same frame");
        let still = store.still_generation();
        store.set_time(Some(0.31));
        assert_eq!(store.generation(), g0 + 1, "a new frame on show");
        assert_eq!(
            store.still_generation(),
            still,
            "a frame is no still change"
        );
        store.set_time(None);
        assert_eq!(
            store.next_frame_in(),
            None,
            "a stopped clock asks for nothing"
        );
        store.set_time(Some(0.0));
        store.begin_draw();
        assert_eq!(store.next_frame_in(), None, "nothing on show");
    }

    /// Pixels adopted from an import carry one frame; the next `prepare` reads
    /// the rest from the bytes. A GIF of one frame stays a still.
    ///
    /// flip: `ensure` returning early for a held entry → fails at "adopted,
    /// then read whole".
    #[test]
    fn an_adopted_gif_reads_its_frames_and_a_one_frame_gif_is_still() {
        let doc = three();
        let bytes = doc.images().next().unwrap().1.bytes().unwrap().to_vec();
        let mut store = ImageStore::new().playing();
        store.adopt(&id("g"), decode(&bytes, ImageFormat::Gif).unwrap());
        assert!(store.motion(&id("g")).is_none());
        store.prepare(&doc);
        assert!(store.motion(&id("g")).is_some(), "adopted, then read whole");
        let mut still = ImageStore::new().playing();
        still.prepare(&gif_doc(gif(&[(RED, 100)])));
        assert!(still.motion(&id("g")).is_none(), "one frame");
    }

    /// A moving picture's thumbnail is its poster, whatever the clock says.
    ///
    /// flip: `thumbnail` reading `base.data` for a moving picture → fails at
    /// "the poster's frame".
    #[test]
    fn a_gif_thumbnail_is_its_poster() {
        let mut store = ImageStore::new();
        store.prepare(&three());
        store.set_time(Some(0.35));
        let r = ImageRef {
            poster: 0.15,
            ..ImageRef::new(id("g"))
        };
        let t = store.thumbnail(&r, 2).unwrap();
        assert_eq!(&t.data.data()[..4], &GREEN, "the poster's frame");
    }

    /// A store whose clock never runs (every export's) holds a moving GIF's
    /// first frame alone and decodes the rest only when a poster past it is
    /// drawn; its clock starting reads them all. A moving GIF takes no
    /// adjustment there either.
    ///
    /// flip: `ensure` decoding every frame whatever the store plays → fails at
    /// "one frame held"; `set_time` not reading the frames → fails at "the clock
    /// reads the frames".
    #[test]
    fn a_still_store_decodes_a_gifs_later_frames_only_when_drawn() {
        let one = 2 * 2 * 4;
        let mut store = ImageStore::new();
        store.prepare(&three());
        assert_eq!(store.bytes_held(), one, "one frame held");
        assert!(store.motion(&id("g")).is_none());
        let at = |store: &ImageStore, poster: f64| {
            let r = ImageRef {
                poster,
                ..ImageRef::new(id("g"))
            };
            first_pixel(&store.pixels(&r).unwrap())
        };
        let mut warm = ImageRef::new(id("g"));
        warm.adjust.exposure = 1.0;
        assert_eq!(
            first_pixel(&store.pixels(&warm).unwrap()),
            RED,
            "unadjusted"
        );
        assert_eq!(at(&store, 0.0), RED);
        assert_eq!(store.bytes_held(), one, "the first poster decodes nothing");
        assert_eq!(at(&store, 0.15), GREEN, "a later poster");
        assert_eq!(
            store.bytes_held(),
            one + 3 * (one + motion::FRAME_OVERHEAD as usize),
            "its frames, once drawn"
        );
        store.set_time(Some(0.35));
        assert!(
            store.motion(&id("g")).is_some(),
            "the clock reads the frames"
        );
        assert_eq!(at(&store, 0.0), BLUE, "the clock plays it");

        let mut store = ImageStore::new();
        store.prepare(&three());
        store.set_time(Some(0.35));
        assert_eq!(at(&store, 0.0), BLUE, "the clock plays it");
    }

    /// A GIF whose later frame reads whole but does not decode keeps the count
    /// and length its headers give, the last frame that decoded standing in
    /// for the rest, so the store plays what `gif_timing` (and every door
    /// asking it) says it plays.
    ///
    /// flip: `decode_frames` stopping at the bad frame → fails at "every
    /// frame the headers count".
    #[test]
    fn a_gif_frame_that_does_not_decode_holds_the_frame_before() {
        let mut bytes = gif(&[(RED, 100), (GREEN, 100), (BLUE, 100), (RED, 100)]);
        // The third frame's image data filled with codes its table never made.
        let mut descriptors = (0..bytes.len() - 2)
            .filter(|&p| bytes[p] == 0x21 && bytes[p + 1] == 0xF9)
            .map(|p| p + 8);
        let third = descriptors.nth(2).expect("four frames");
        assert_eq!(bytes[third], 0x2C, "fixture: an image descriptor");
        let packed = bytes[third + 9];
        let table = match packed & 0x80 {
            0 => 0,
            _ => 3 << ((packed & 0x07) + 1),
        };
        let block = third + 10 + table + 1;
        let len = usize::from(bytes[block]);
        for b in &mut bytes[block + 1..block + 1 + len] {
            *b = 0xFF;
        }
        let decoder = image::codecs::gif::GifDecoder::new(std::io::Cursor::new(&bytes)).unwrap();
        use image::AnimationDecoder;
        assert!(
            decoder.into_frames().any(|f| f.is_err()),
            "fixture: a frame that does not decode"
        );
        let (count, length) = gif_timing(&bytes).expect("its headers read whole");
        assert_eq!(count, 4);
        let m = decode_frames(&bytes, ImageFormat::Gif).expect("it moves");
        assert_eq!(m.frame_count(), count, "every frame the headers count");
        assert!((m.length() - length).abs() < 1e-9, "over the same length");
        assert_eq!(&m.frame(2).unwrap().data.data()[..4], &GREEN);
    }

    /// A GIF frame larger than the logical screen does not play, so its
    /// descriptor's size is never allocated.
    /// flip: `gif_headers` skipping its area check → fails at "a frame past
    /// the screen".
    #[test]
    fn a_gif_frame_larger_than_its_screen_does_not_play() {
        let mut bytes = gif(&[(RED, 100), (GREEN, 100)]);
        let second = (0..bytes.len() - 2)
            .filter(|&p| bytes[p] == 0x21 && bytes[p + 1] == 0xF9)
            .map(|p| p + 8)
            .nth(1)
            .expect("two frames");
        assert_eq!(bytes[second], 0x2C, "fixture: an image descriptor");
        assert!(gif_timing(&bytes).is_some(), "control: it plays");
        bytes[second + 5..second + 7].copy_from_slice(&8000u16.to_le_bytes());
        bytes[second + 7..second + 9].copy_from_slice(&8000u16.to_le_bytes());
        assert_eq!(gif_timing(&bytes), None, "a frame past the screen");
        assert!(decode_frames(&bytes, ImageFormat::Gif).is_none());
    }

    /// Every drawing reader agrees whether a GIF plays: a GIF whose last frame
    /// is cut short plays the frames before it, and one whose frames together
    /// pass the decode cap draws as a still to all of them, while `moves`
    /// still calls it moving so no door rewrites its frames away.
    ///
    /// flip: `decode_frames` reading past `gif_timing`'s count and refusing
    /// at the cut frame → fails at "the frames before the cut"; `moves`
    /// asking `gif_timing` → fails at "its frames kept". Its `break` on an
    /// undecodable frame is not reached here.
    #[test]
    fn every_reader_agrees_whether_a_gif_moves() {
        let whole = gif(&[(RED, 100), (GREEN, 100), (BLUE, 100)]);
        // The trailer and the last frame's final data blocks cut off.
        let cut = &whole[..whole.len() - 6];
        assert_eq!(gif_timing(cut).map(|t| t.0), Some(2), "two frames read");
        assert!(moves(cut, ImageFormat::Gif));
        let m = decode_frames(cut, ImageFormat::Gif);
        assert_eq!(
            m.map(|m| m.frame_count()),
            Some(2),
            "the frames before the cut"
        );

        // Two 1×1 frames on a 6000×6000 screen: 288 MB composited.
        let mut big = Vec::new();
        {
            let mut enc = gif::Encoder::new(&mut big, 6000, 6000, &[0, 0, 0, 255, 0, 0]).unwrap();
            for _ in 0..2 {
                let mut f = gif::Frame::from_indexed_pixels(1, 1, vec![1], None);
                f.delay = 10;
                enc.write_frame(&f).unwrap();
            }
        }
        assert_eq!(gif_timing(&big), None, "a still to draw");
        assert!(decode_frames(&big, ImageFormat::Gif).is_none());
        assert!(moves(&big, ImageFormat::Gif), "its frames kept");
        let one = gif(&[(RED, 100)]);
        assert!(!moves(&one, ImageFormat::Gif), "one frame is a still");
    }

    /// A GIF of more frames than any real one plays as its still, however
    /// little each frame weighs; and a frame's keeping counts toward what a
    /// moving picture holds.
    /// flip: `gif_timing` without the frame cap → fails at "past the cap".
    #[test]
    fn a_gif_of_too_many_frames_draws_as_a_still() {
        let tiny = |frames: usize| {
            let mut out = Vec::new();
            let mut enc = gif::Encoder::new(&mut out, 1, 1, &[0, 0, 0, 255, 0, 0]).unwrap();
            for i in 0..frames {
                let mut f = gif::Frame::from_indexed_pixels(1, 1, vec![(i % 2) as u8], None);
                f.delay = 10;
                enc.write_frame(&f).unwrap();
            }
            drop(enc);
            out
        };
        assert!(gif_timing(&tiny(100)).is_some(), "control: it plays");
        assert_eq!(gif_timing(&tiny(10_001)), None, "past the cap");
        let m = decode_frames(&tiny(100), ImageFormat::Gif).expect("it moves");
        assert!(
            m.bytes() >= 100 * 128,
            "each frame's keeping: {}",
            m.bytes()
        );
    }

    /// A video of one second at 10 fps whose frame `i` is solid grey `i * 20`.
    struct FakeFeed {
        wanted: Option<f64>,
    }

    fn grey(t: f64) -> ImageData {
        let i = crate::video::frame_index(t, 10.0, 1.0) as u8;
        filled(2, 2, [i * 20, i * 20, i * 20, 255])
    }

    impl crate::video::VideoFeed for FakeFeed {
        fn length(&self) -> f64 {
            1.0
        }
        fn fps(&self) -> f64 {
            10.0
        }
        /// Under its pace, as a variable-rate clip's mean is.
        fn rate(&self) -> f64 {
            8.0
        }
        fn size(&self) -> (u32, u32) {
            (2, 2)
        }
        fn want(&mut self, t: f64) {
            self.wanted = Some(t);
        }
        fn take(&mut self) -> Option<ImageData> {
            self.wanted.take().map(grey)
        }
        fn still(&mut self, t: f64) -> Option<ImageData> {
            Some(grey(t))
        }
    }

    struct FakeCodec;

    impl crate::video::VideoCodec for FakeCodec {
        fn open(&self, _: Arc<[u8]>) -> Option<Box<dyn crate::video::VideoFeed>> {
            Some(Box::new(FakeFeed { wanted: None }))
        }
    }

    fn video_doc() -> mastik_core::Document {
        let mut source = mastik_core::IdSource::new(3);
        let mut doc = mastik_core::Document::new(source.mint());
        let op = mastik_core::Operation::AddImage {
            id: id("v"),
            entry: mastik_core::ImageEntry {
                source: CoreSource::Embedded(vec![0u8; 8].into()),
                format: ImageFormat::Mp4,
                width: 2,
                height: 2,
            },
        };
        doc.apply(&mastik_core::Transaction(vec![op])).unwrap();
        doc
    }

    /// A video plays through the codec the store was lent: its poster with
    /// the clock stopped, the frame its feed hands over in a later `prepare`
    /// while it runs, each landing moving the generation; without a codec it
    /// is a missing picture.
    ///
    /// flip: `set_time` not asking the feed (`want`) → fails at "a frame
    /// landed"; `ImageStore::video` answering the pace → fails at "its own rate".
    #[test]
    fn a_video_plays_through_the_lent_codec() {
        let doc = video_doc();
        let mut bare = ImageStore::new();
        bare.prepare(&doc);
        assert!(bare.get(&id("v")).is_none(), "no codec, no picture");

        let mut store = ImageStore::new().with_video(Arc::new(FakeCodec));
        store.prepare(&doc);
        let info = store.video(&id("v")).expect("a video");
        assert_eq!(
            (info.fps, info.length),
            (8.0, 1.0),
            "its own rate, not the pace it is asked at"
        );
        let poster = ImageRef {
            poster: 0.35,
            ..ImageRef::new(id("v"))
        };
        assert_eq!(
            first_pixel(&store.pixels(&poster).unwrap())[0],
            60,
            "frame 3"
        );
        store.set_time(Some(0.0));
        store.pixels(&ImageRef::new(id("v"))).unwrap();
        let due = store.next_frame_in().expect("on show");
        assert!((due - 0.1).abs() < 1e-9, "{due}");
        store.set_time(Some(0.55));
        let g = store.generation();
        store.prepare(&doc);
        assert_eq!(store.generation(), g + 1, "a frame landed");
        let px = store.pixels(&ImageRef::new(id("v"))).unwrap();
        assert_eq!(first_pixel(&px)[0], 100, "the clock's frame landed");
    }

    /// A video coming on show with the clock already running stands at the
    /// frame it last showed until `catch_up_videos` brings it to the clock's,
    /// which answers whether it did, and nothing once it is caught up.
    ///
    /// flip: `catch_up_videos` skipping the feed's `take` → fails at "it was
    /// behind".
    #[test]
    fn a_video_coming_on_show_catches_up_to_the_clock() {
        let doc = video_doc();
        let mut store = ImageStore::new().with_video(Arc::new(FakeCodec));
        store.prepare(&doc);
        store.set_time(Some(0.55));
        let r = ImageRef::new(id("v"));
        assert_eq!(first_pixel(&store.pixels(&r).unwrap())[0], 0, "first frame");
        assert!(store.catch_up_videos(), "it was behind");
        assert_eq!(first_pixel(&store.pixels(&r).unwrap())[0], 100, "caught up");
        assert!(!store.catch_up_videos(), "nothing left to catch up");
    }

    /// How often a [`CountingFeed`]'s first frame and its stills were decoded.
    #[derive(Default)]
    struct Decodes {
        first: std::sync::atomic::AtomicUsize,
        stills: std::sync::atomic::AtomicUsize,
    }

    /// A `FakeFeed` counting what it decodes.
    struct CountingFeed(FakeFeed, Arc<Decodes>);

    impl crate::video::VideoFeed for CountingFeed {
        fn length(&self) -> f64 {
            self.0.length()
        }
        fn fps(&self) -> f64 {
            self.0.fps()
        }
        fn size(&self) -> (u32, u32) {
            self.0.size()
        }
        fn want(&mut self, t: f64) {
            self.0.want(t);
        }
        fn take(&mut self) -> Option<ImageData> {
            self.0.take()
        }
        fn still(&mut self, t: f64) -> Option<ImageData> {
            self.1
                .stills
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            self.0.still(t)
        }
        fn first(&mut self) -> Option<ImageData> {
            self.1
                .first
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            self.0.still(0.0)
        }
    }

    struct CountingCodec(Arc<Decodes>);

    impl crate::video::VideoCodec for CountingCodec {
        fn open(&self, _: Arc<[u8]>) -> Option<Box<dyn crate::video::VideoFeed>> {
            let feed = FakeFeed { wanted: None };
            Some(Box::new(CountingFeed(feed, Arc::clone(&self.0))))
        }
    }

    /// A video's first frame comes from the feed's `first`, once; a drawing
    /// showing more posters than `VIDEO_POSTERS` decodes each once, not again
    /// at every drawing; a scrub's frames give way to later ones.
    ///
    /// flip: `Posters::insert` pushing out a poster asked since the last
    /// `prepare` → fails at "kept while on show"; `ensure_video` asking
    /// `still(0.0)` → fails at "the first frame, once".
    #[test]
    fn a_videos_posters_decode_once_while_on_show() {
        use std::sync::atomic::Ordering::Relaxed;
        let doc = video_doc();
        let decodes = Arc::new(Decodes::default());
        let codec = CountingCodec(Arc::clone(&decodes));
        let mut store = ImageStore::new().with_video(Arc::new(codec));
        store.prepare(&doc);
        assert_eq!(decodes.first.load(Relaxed), 1, "the first frame, once");
        assert_eq!(decodes.stills.load(Relaxed), 0, "and not again as a still");
        let shown = VIDEO_POSTERS + 4;
        let draw = |store: &ImageStore, from: usize| {
            for i in from..from + shown {
                let r = ImageRef {
                    poster: 0.001 * (i + 1) as f64,
                    ..ImageRef::new(id("v"))
                };
                store.pixels(&r).unwrap();
            }
        };
        draw(&store, 0);
        assert_eq!(decodes.stills.load(Relaxed), shown);
        store.prepare(&doc);
        draw(&store, 0);
        assert_eq!(decodes.stills.load(Relaxed), shown, "kept while on show");
        // A scrub: each step a new moment, a drawing apart.
        for step in 0..VIDEO_POSTERS * 2 {
            store.prepare(&doc);
            draw(&store, 0);
            let r = ImageRef {
                poster: 0.5 + 0.001 * step as f64,
                ..ImageRef::new(id("v"))
            };
            store.pixels(&r).unwrap();
        }
        let kept = store.posters.lock().unwrap().frames.len();
        assert!(kept <= shown + 1, "a scrub's frames give way: {kept}");
    }

    /// Stopping the clock on a video on show moves the generation and shows
    /// its poster, and starting it again moves the generation back.
    ///
    /// flip: `set_time` reading only GIF frames for `moved` → fails at
    /// "paused, redrawn".
    #[test]
    fn pausing_a_video_on_show_redraws_it_at_its_poster() {
        let doc = video_doc();
        let mut store = ImageStore::new().with_video(Arc::new(FakeCodec));
        store.prepare(&doc);
        let r = ImageRef {
            poster: 0.25,
            ..ImageRef::new(id("v"))
        };
        store.set_time(Some(0.0));
        store.pixels(&r).unwrap();
        store.set_time(Some(0.55));
        store.prepare(&doc);
        assert_eq!(first_pixel(&store.pixels(&r).unwrap())[0], 100, "playing");
        let g = store.generation();
        store.set_time(None);
        assert_eq!(store.generation(), g + 1, "paused, redrawn");
        assert_eq!(first_pixel(&store.pixels(&r).unwrap())[0], 40, "the poster");
        store.set_time(None);
        assert_eq!(store.generation(), g + 1, "still paused, nothing new");
        store.set_time(Some(0.55));
        assert_eq!(store.generation(), g + 2, "resumed, redrawn");
    }

    /// A `FakeFeed` whose stills past 0.3 s do not decode.
    struct BrokenStills(FakeFeed);

    impl crate::video::VideoFeed for BrokenStills {
        fn length(&self) -> f64 {
            self.0.length()
        }
        fn fps(&self) -> f64 {
            self.0.fps()
        }
        fn size(&self) -> (u32, u32) {
            self.0.size()
        }
        fn want(&mut self, t: f64) {
            self.0.want(t);
        }
        fn take(&mut self) -> Option<ImageData> {
            self.0.take()
        }
        fn still(&mut self, t: f64) -> Option<ImageData> {
            (t < 0.3).then(|| grey(t))
        }
    }

    struct BrokenStillsCodec;

    impl crate::video::VideoCodec for BrokenStillsCodec {
        fn open(&self, _: Arc<[u8]>) -> Option<Box<dyn crate::video::VideoFeed>> {
            Some(Box::new(BrokenStills(FakeFeed { wanted: None })))
        }
    }

    /// A video whose poster does not decode thumbnails its first frame, never
    /// the frame last played, and keeps that apart from the first frame's own
    /// thumbnail.
    ///
    /// flip: `thumbnail` falling back to the entry's pixels for a video →
    /// fails at "the first frame, not the one played".
    #[test]
    fn an_undecodable_poster_thumbnails_the_first_frame() {
        let doc = video_doc();
        let mut store = ImageStore::new().with_video(Arc::new(BrokenStillsCodec));
        store.prepare(&doc);
        store.set_time(Some(0.0));
        store.pixels(&ImageRef::new(id("v"))).unwrap();
        store.set_time(Some(0.55));
        store.prepare(&doc);
        let played = first_pixel(&store.pixels(&ImageRef::new(id("v"))).unwrap());
        assert_eq!(played[0], 100, "fixture: frame 5 played");
        store.set_time(None);
        let broken = ImageRef {
            poster: 0.35,
            ..ImageRef::new(id("v"))
        };
        let thumb = store.thumbnail(&broken, 2).expect("held");
        assert_eq!(
            thumb.data.data()[0],
            0,
            "the first frame, not the one played"
        );
        let first = store.thumbnail(&ImageRef::new(id("v")), 2).expect("held");
        assert_eq!(first.data.data()[0], 0, "the first frame's own");
    }

    /// A `FakeCodec` with a waker, whose open waits for `gate` to open.
    struct GatedCodec {
        gate: Arc<(Mutex<bool>, std::sync::Condvar)>,
        woken: Mutex<std::sync::mpsc::Sender<()>>,
    }

    impl crate::video::VideoCodec for GatedCodec {
        fn open(&self, bytes: Arc<[u8]>) -> Option<Box<dyn crate::video::VideoFeed>> {
            let (open, cv) = &*self.gate;
            let mut g = open.lock().unwrap();
            while !*g {
                g = cv.wait(g).unwrap();
            }
            FakeCodec.open(bytes)
        }
        fn waker(&self) -> Option<crate::video::Waker> {
            let tx = self.woken.lock().unwrap().clone();
            Some(Arc::new(move || {
                let _ = tx.send(());
            }))
        }
    }

    /// Through a codec with a waker, `prepare` returns while the video is
    /// still opening, and the open lands in the `prepare` after the wake,
    /// moving the generation; one the document dropped meanwhile is let go.
    ///
    /// flip: `ensure_video` ignoring the waker → the first `prepare` never
    /// returns (the gate is shut); `land_opened` keeping an open the document
    /// dropped → fails at "let go".
    #[test]
    fn a_video_opens_off_the_frame_through_a_waking_codec() {
        let doc = video_doc();
        let gated = || {
            let gate = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
            let (tx, rx) = std::sync::mpsc::channel();
            let codec = GatedCodec {
                gate: Arc::clone(&gate),
                woken: Mutex::new(tx),
            };
            let release = move || {
                *gate.0.lock().unwrap() = true;
                gate.1.notify_all();
            };
            (codec, release, rx)
        };
        let wait = |rx: &std::sync::mpsc::Receiver<()>| {
            rx.recv_timeout(std::time::Duration::from_secs(10))
                .expect("woken")
        };

        let (codec, release, rx) = gated();
        let mut store = ImageStore::new().with_video(Arc::new(codec));
        store.prepare(&doc);
        assert!(store.video(&id("v")).is_none(), "still opening");
        assert!(store.failure(&id("v")).is_none(), "and not refused");
        store.prepare(&doc);
        release();
        wait(&rx);
        let g = store.generation();
        store.prepare(&doc);
        assert!(store.video(&id("v")).is_some(), "landed");
        assert!(store.generation() > g, "and drawn again");
        assert_eq!(
            first_pixel(&store.pixels(&ImageRef::new(id("v"))).unwrap())[0],
            0
        );

        let (codec, release, rx) = gated();
        let mut store = ImageStore::new().with_video(Arc::new(codec));
        store.prepare(&doc);
        assert_eq!(store.opening.len(), 1);
        store.prepare(&mastik_core::Document::new(
            mastik_core::IdSource::new(4).mint(),
        ));
        assert!(store.opening.is_empty(), "let go");
        release();
        wait(&rx);
    }

    /// `FakeCodec` with a waker that reports on a channel.
    struct WakingCodec(Mutex<std::sync::mpsc::Sender<()>>);

    impl crate::video::VideoCodec for WakingCodec {
        fn open(&self, bytes: Arc<[u8]>) -> Option<Box<dyn crate::video::VideoFeed>> {
            FakeCodec.open(bytes)
        }
        fn waker(&self) -> Option<crate::video::Waker> {
            let tx = self.0.lock().unwrap().clone();
            Some(Arc::new(move || {
                let _ = tx.send(());
            }))
        }
    }

    /// Through a codec with a waker, `prepare` leaves a missing still decoding
    /// off the frame, not refused, and a later `prepare` holds it; more stills
    /// than decoders queue, pending, and `settle_opens` finishes them all.
    /// Without a waker `prepare` decodes on the call.
    ///
    /// A started worker may land within the same `prepare`, so only the queued
    /// stills are sure to be pending.
    /// flip: `ensure` never calling `decode_off_frame` → fails at "queue".
    #[test]
    fn a_still_decodes_off_the_frame_through_a_waking_codec() {
        let stills = ["a", "b", "c", "d", "e"];
        let doc = doc_with(&stills, 8);
        let (tx, rx) = std::sync::mpsc::channel();
        let mut store = ImageStore::new().with_video(Arc::new(WakingCodec(Mutex::new(tx))));
        store.prepare(&doc);
        let pending = stills.iter().filter(|s| store.pending(&id(s))).count();
        assert!(
            pending >= stills.len() - DECODERS,
            "the stills past the decoders queue: {pending} pending"
        );
        for s in stills {
            assert!(
                !(store.pending(&id(s)) && store.get(&id(s)).is_some()),
                "{s} pending or held, never both"
            );
            assert!(store.failure(&id(s)).is_none(), "{s} not refused");
        }
        rx.recv_timeout(std::time::Duration::from_secs(10))
            .expect("woken");
        store.settle_opens();
        for s in stills {
            assert!(store.get(&id(s)).is_some(), "{s} held once settled");
            assert!(!store.pending(&id(s)), "{s} no longer pending");
        }

        let mut plain = ImageStore::new();
        plain.prepare(&doc);
        assert!(
            plain.get(&id("a")).is_some(),
            "no waker: decoded on the call"
        );
    }

    /// A tab switch while stills decode keeps the decodes already started, so
    /// no more than `DECODERS` run, and what they decode is held for the tab
    /// that asked rather than decoded again when it comes back.
    ///
    /// flip: `land_decoded` dropping a started decode the document stopped
    /// carrying → fails at "still owned".
    #[test]
    fn a_tab_switch_keeps_the_decodes_already_started() {
        let a = doc_with(&["a1", "a2", "a3", "a4"], 8);
        let b = doc_with(&["b1", "b2", "b3", "b4"], 8);
        let (tx, rx) = std::sync::mpsc::channel();
        let mut store = ImageStore::new().with_video(Arc::new(WakingCodec(Mutex::new(tx))));
        let started = ImageStore::decoders_running;
        store.prepare(&a);
        // A started worker may already have landed within that `prepare`.
        let held = ["a1", "a2", "a3", "a4"]
            .iter()
            .filter(|s| store.get(&id(s)).is_some())
            .count();
        assert_eq!(
            started(&store) + held,
            DECODERS,
            "fixture: A's first three start"
        );
        store.prepare(&b);
        assert!(started(&store) <= DECODERS, "B's wait their turn");
        // Pending, or held already if its worker finished before B's prepare.
        for s in ["a1", "a2", "a3"] {
            assert!(
                store.pending(&id(s)) || store.get(&id(s)).is_some(),
                "{s} still owned"
            );
        }
        for _ in 0..DECODERS {
            rx.recv_timeout(std::time::Duration::from_secs(10))
                .expect("woken");
        }
        store.prepare(&b);
        assert!(started(&store) <= DECODERS, "then B's start");
        for s in ["a1", "a2", "a3"] {
            assert!(store.get(&id(s)).is_some(), "{s} held for its tab");
        }
        store.settle_opens();
        for s in ["b1", "b2", "b3", "b4"] {
            assert!(store.get(&id(s)).is_some(), "{s} held once settled");
        }
    }

    /// A video is counted at the frames it holds, and the store keeps no more
    /// than `STALE_VIDEOS` videos the document dropped, each holding a decoder
    /// and its thread, however far under budget it is; one another open
    /// document carries is not counted.
    ///
    /// flip: `evict_stale` without its stale-video cap → fails at "stale videos
    /// let go"; counting the videos `keep_behind` names → fails at "held behind
    /// its tab".
    #[test]
    fn a_store_lets_go_of_videos_the_document_dropped_past_a_few() {
        let videos = |n: usize| {
            let mut source = mastik_core::IdSource::new(3);
            let mut doc = mastik_core::Document::new(source.mint());
            let op = mastik_core::Operation::AddImage {
                id: id(&format!("v{n}")),
                entry: mastik_core::ImageEntry {
                    source: CoreSource::Embedded(vec![0u8; 8].into()),
                    format: ImageFormat::Mp4,
                    width: 2,
                    height: 2,
                },
            };
            doc.apply(&mastik_core::Transaction(vec![op])).unwrap();
            doc
        };
        let mut store = ImageStore::new().with_video(Arc::new(FakeCodec));
        store.prepare(&videos(0));
        assert_eq!(store.bytes_held(), VIDEO_FRAMES_HELD * 2 * 2 * 4);
        for n in 1..6 {
            store.prepare(&videos(n));
        }
        assert!(
            store.bytes_held() < store.budget,
            "fixture: far under budget"
        );
        let held = store.entries.values().filter(|e| e.video.is_some()).count();
        assert_eq!(held, STALE_VIDEOS + 1, "stale videos let go");
        assert!(store.video(&id("v5")).is_some(), "the one on show stays");
        assert!(store.video(&id("v4")).is_some(), "the newest stale stays");
        assert!(store.video(&id("v0")).is_none(), "the oldest goes first");

        // Videos another open document carries are not counted: a tab
        // switched away from and back finds every one still held.
        let behind: Vec<ImageId> = (0..6).map(|n| id(&format!("b{n}"))).collect();
        let mut tab = mastik_core::Document::new(mastik_core::IdSource::new(5).mint());
        let ops = (behind.iter())
            .map(|b| mastik_core::Operation::AddImage {
                id: b.clone(),
                entry: mastik_core::ImageEntry {
                    source: CoreSource::Embedded(vec![0u8; 8].into()),
                    format: ImageFormat::Mp4,
                    width: 2,
                    height: 2,
                },
            })
            .collect();
        tab.apply(&mastik_core::Transaction(ops)).unwrap();
        store.prepare(&tab);
        store.keep_behind(behind.clone());
        store.prepare(&videos(5));
        store.prepare(&videos(5));
        for b in &behind {
            assert!(store.video(b).is_some(), "{b:?} held behind its tab");
        }
    }
}
