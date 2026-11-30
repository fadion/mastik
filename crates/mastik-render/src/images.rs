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
fn fits_by_shelf(sizes: &[(u32, u32)], side: u32) -> bool {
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
fn mesh_count(doc: &Document) -> usize {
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

/// The most RGBA a single picture may expand to (§15 D449).
///
/// No other cap is in decoded RGBA bytes of a live image: `image`'s `max_alloc`
/// bounds the decoder's own buffer (`into_rgba8` quadruples grayscale, and its
/// allocation failure aborts), [`MAX_EDGE`] counts edge pixels, and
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

/// Adjusted pixels held before the least recently asked-for are dropped.
///
/// A separate ceiling from [`DECODED_BYTES`]: every one of these is recomputable
/// from a decode, so this is a working-set bound and eviction costs a recompute.
pub const ADJUSTED_BYTES: usize = 256 * 1024 * 1024;

/// The shortest a scrub preview's long edge is allowed to get — a **floor**, not
/// a ceiling (see [`reduced`]).
///
/// The reduction is by a whole factor, so a preview's long edge lands between this
/// and twice it, and a picture under twice this is not reduced at all.
pub const PREVIEW_EDGE: u32 = 1024;

/// The long edge a picture is reduced to **once**, before any thumbnail is cut
/// out of it.
///
/// [`reduced`] reads every source pixel, so doing it per thumbnail would run a
/// full box filter each frame of a scrub (a new [`ThumbKey`] per frame). 128
/// leaves headroom over a row's twenty points at 300% scaling and centre-cropped
/// 16:9. At 64 KB a picture it rides on the decode cache's eviction.
pub const THUMB_BASE: u32 = 128;

/// How many consecutive frames an adjustment has to stand still before its
/// full-resolution buffer is built.
///
/// Two, not one: the same adjustment asked twice running is what a released
/// slider looks like; one frame would spend a full pass on every scrubbed value.
const SETTLED_FRAMES: u64 = 2;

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

/// A video the store plays through the codec it was lent.
struct Video {
    /// Behind a lock because a poster is asked for where pixels are read, by a
    /// scene walk that holds the store immutably.
    feed: Mutex<Box<dyn crate::video::VideoFeed>>,
    /// The rate frames are asked at, and the clip's own rate, which the chrome
    /// reads (`VideoFeed::fps`, `VideoFeed::rate`).
    fps: f64,
    rate: f64,
    length: f64,
    /// Its first frame, the default poster.
    first: ImageData,
    /// The frame index last asked of the feed, and the one `Entry::data`
    /// shows: exact through a blocking feed, which hands over what was asked.
    wanted: Option<u64>,
    at: u64,
}

/// A video's feed and first frame as a codec opened it: `None` when the bytes
/// did not open, the frame `None` when the store already held one.
type Opened = Option<(Box<dyn crate::video::VideoFeed>, Option<ImageData>)>;

/// A video being opened on a worker; the worker fills `done`, then wakes.
struct Opening {
    done: Arc<Mutex<Option<Opened>>>,
    /// Until [`ImageStore::settle_opens`] waits on it.
    worker: Option<std::thread::JoinHandle<()>>,
    /// `prepare`'s clock when the document last carried it.
    touched: u64,
}

/// A video's rate and length, as the chrome reads them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VideoInfo {
    /// Its own frame rate, frames over length; not the rate a player asks at.
    pub fps: f64,
    /// One loop, in seconds.
    pub length: f64,
}

/// The frames of a moving picture, composited at its size, and when each
/// starts.
pub struct Motion {
    frames: Vec<ImageData>,
    /// Each frame's start in seconds from the first; `starts[0]` is `0.0`.
    starts: Vec<f64>,
    /// One loop, in seconds; more than the last start.
    length: f64,
}

impl Motion {
    pub fn frame_count(&self) -> usize {
        self.frames.len()
    }

    /// One loop, in seconds.
    pub fn length(&self) -> f64 {
        self.length
    }

    /// When frame `i` starts, in seconds from the first.
    pub fn start(&self, i: usize) -> f64 {
        self.starts.get(i).copied().unwrap_or(0.0)
    }

    pub fn frame(&self, i: usize) -> Option<&ImageData> {
        self.frames.get(i)
    }

    /// The frame showing `t` seconds in, wrapped at the length.
    pub fn index_at(&self, t: f64) -> usize {
        let t = self.wrap(t);
        self.starts.partition_point(|&s| s <= t).saturating_sub(1)
    }

    /// Seconds from `t` until the frame changes.
    fn due_after(&self, t: f64) -> f64 {
        let t = self.wrap(t);
        let next = self.starts.get(self.index_at(t) + 1).copied();
        next.unwrap_or(self.length) - t
    }

    fn wrap(&self, t: f64) -> f64 {
        match t.is_finite() && self.length > 0.0 {
            true => t.rem_euclid(self.length),
            false => 0.0,
        }
    }

    fn bytes(&self) -> usize {
        self.frames.iter().map(|f| f.data.data().len()).sum()
    }
}

/// The most videos' poster frames kept at once, beyond each one's first frame.
const VIDEO_POSTERS: usize = 16;

/// The frames a held video is counted at against the budget: its first, the
/// one playing, and the buffer its feed's decoder writes into.
const VIDEO_FRAMES_HELD: usize = 3;

/// The most videos the document no longer carries that a store keeps, however
/// far under budget: each holds a decoder and its thread, which the budget's
/// bytes do not weigh.
const STALE_VIDEOS: usize = 2;

/// The shortest a GIF frame shows, in seconds: a delay of 10 ms or less reads
/// as 100 ms, as browsers draw it, so a GIF written with no delay plays here at
/// the speed it plays on the web.
const GIF_FLOOR_DELAY: f64 = 0.1;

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

/// One picture with one set of adjustments applied to it.
struct Derived {
    data: ImageData,
    /// Kept so a promotion can redo the work at full resolution without
    /// rebuilding an [`ImageAdjust`] out of the key's bit patterns.
    pipeline: AdjustPipeline,
    to_source: Affine,
    /// Whether `data` is the picture at its own size rather than a preview.
    full: bool,
    bytes: usize,
    /// The clock of the most recent frame that asked for this, and of the frame
    /// that asked before it (see [`SETTLED_FRAMES`]).
    ///
    /// `None` rather than zero for "no frame before": a sentinel 0 collides with
    /// clock 0.
    asked: u64,
    asked_before: Option<u64>,
}

impl Derived {
    fn note_ask(&mut self, clock: u64) {
        if self.asked != clock {
            self.asked_before = Some(self.asked);
            self.asked = clock;
        }
    }

    fn pixels(&self) -> Pixels {
        Pixels {
            data: self.data.clone(),
            to_source: self.to_source,
        }
    }
}

/// A full-resolution buffer being built off the frame, for the derived entry
/// `key`: a full pass over a large photograph takes a sixth of a second or more,
/// which on the frame's thread is that long a freeze.
struct Promotion {
    key: (ImageId, AdjustKey),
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
struct AdjustKey([u32; ImageAdjust::KEY_LEN]);

impl AdjustKey {
    fn of(a: &ImageAdjust) -> Self {
        Self(a.key_bits())
    }
}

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

#[derive(Default)]
struct Adjusted {
    entries: FxHashMap<(ImageId, AdjustKey), Derived>,
    /// One reduced copy per picture, shared by every adjustment of it.
    small: FxHashMap<ImageId, (ImageData, Affine)>,
    /// One picture reduced to [`THUMB_BASE`], shared by every thumbnail of it.
    /// Keyed by picture and frame (`0` for a still), so a scrub's new
    /// [`ThumbKey`] each frame never recomputes it.
    thumb_base: FxHashMap<(ImageId, usize), ImageData>,
    /// One picture reduced to the atlas budget's factor (§15 D745).
    ///
    /// Keyed by the *blob's* id, not the picture's: the buffer
    /// [`ImageStore::pixels`] returns may be the decode, a preview or an adjusted
    /// copy (vello keys its atlas the same way). [`ImageStore::prepare`] drops
    /// entries at any factor but the current one.
    atlas: FxHashMap<(u64, u32), (ImageData, Affine)>,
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
    /// Videos' poster frames, by picture and poster, decoded once each.
    posters: Mutex<Posters>,
    /// Pictures another open document carries ([`Self::keep_behind`]): a
    /// video among them is not counted against [`STALE_VIDEOS`].
    behind: rustc_hash::FxHashSet<ImageId>,
}

/// Videos' poster frames past their first. Past [`VIDEO_POSTERS`], a new one
/// pushes out the one least lately asked for, never one asked since the last
/// `prepare`: a drawing showing more posters than the cap keeps them all,
/// rather than decoding each again every drawing.
#[derive(Default)]
struct Posters {
    /// Each frame by picture and poster, and the `prepare` clock and the ask
    /// it was last asked at.
    frames: FxHashMap<(ImageId, u64), (ImageData, u64, u64)>,
    asks: u64,
}

impl Posters {
    fn get(&mut self, key: &(ImageId, u64), clock: u64) -> Option<ImageData> {
        self.asks += 1;
        let (frame, at, asked) = self.frames.get_mut(key)?;
        (*at, *asked) = (clock, self.asks);
        Some(frame.clone())
    }

    fn insert(&mut self, key: (ImageId, u64), frame: ImageData, clock: u64) {
        if self.frames.len() >= VIDEO_POSTERS {
            let oldest = (self.frames.iter())
                .filter(|(_, (_, at, _))| *at < clock)
                .min_by_key(|(_, (_, _, asked))| *asked)
                .map(|(k, _)| k.clone());
            if let Some(k) = oldest {
                self.frames.remove(&k);
            }
        }
        self.asks += 1;
        self.frames.insert(key, (frame, clock, self.asks));
    }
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

    /// Whether a derived buffer for `r` is held, without building one as
    /// `Self::pixels` would.
    #[cfg(test)]
    fn holds_derived(&self, r: &ImageRef) -> bool {
        let key = (r.id.clone(), AdjustKey::of(&r.adjust));
        let cache = self.derived.lock().unwrap_or_else(|e| e.into_inner());
        cache.entries.contains_key(&key)
    }

    /// Shrink the derived-buffer budget, for a test that would otherwise have to
    /// build 256 MB of pixels to reach it.
    #[cfg(test)]
    fn set_derived_budget(&mut self, bytes: usize) {
        self.derived_budget = bytes;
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

    /// Lend the store a video codec, so a video in the document plays.
    pub fn with_video(mut self, codec: crate::video::SharedCodec) -> Self {
        self.codec = Some(codec);
        self
    }

    /// [`Self::with_video`] on a store already made, or the codec taken back.
    /// Forgets the refusals recorded meanwhile, since a video refused for want
    /// of a codec may now play.
    pub fn set_video(&mut self, codec: Option<crate::video::SharedCodec>) {
        self.codec = codec;
        self.failed.clear();
        self.opening.clear();
    }

    /// The codec this store was lent, for a second store to share.
    pub fn video_codec(&self) -> Option<crate::video::SharedCodec> {
        self.codec.clone()
    }

    /// A video's rate and length, when `id` is one the store plays.
    pub fn video(&self, id: &ImageId) -> Option<VideoInfo> {
        let v = self.entries.get(id)?.video.as_ref()?;
        Some(VideoInfo {
            fps: v.rate,
            length: v.length,
        })
    }

    /// Open `id`'s video if it is not held yet, or open the feed behind pixels
    /// adopted from an import. Through a codec with a waker the open (a sample
    /// index and a keyframe decode) runs on a worker and lands in a later
    /// `prepare`; adopted pixels draw meanwhile, else the picture is missing.
    fn ensure_video(&mut self, id: &ImageId, bytes: &Arc<[u8]>) {
        let clock = self.clock;
        let held = match self.entries.get_mut(id) {
            Some(e) if e.frames_read => {
                e.touched = clock;
                return;
            }
            Some(e) => {
                e.touched = clock;
                true
            }
            None if self.failed.contains_key(id) => return,
            None => false,
        };
        if let Some(o) = self.opening.get_mut(id) {
            o.touched = clock;
            return;
        }
        let Some(codec) = self.codec.clone() else {
            return self.install_video(id, None);
        };
        let open = {
            let bytes = Arc::clone(bytes);
            move || {
                let mut feed = codec.open(bytes)?;
                let first = (!held).then(|| feed.first()).flatten();
                Some((feed, first))
            }
        };
        let Some(wake) = self.codec.as_ref().and_then(|c| c.waker()) else {
            return self.install_video(id, open());
        };
        let done: Arc<Mutex<Option<Opened>>> = Arc::default();
        let theirs = Arc::clone(&done);
        let open = Arc::new(Mutex::new(Some(open)));
        let worker = std::thread::Builder::new()
            .name("mastik-video-open".into())
            .spawn({
                let open = Arc::clone(&open);
                move || {
                    let open = open.lock().unwrap_or_else(|e| e.into_inner()).take();
                    let opened = open.and_then(|f| f());
                    *theirs.lock().unwrap_or_else(|e| e.into_inner()) = Some(opened);
                    wake();
                }
            });
        let Ok(worker) = worker else {
            // A machine that will not start a thread opens on the frame.
            let open = open.lock().unwrap_or_else(|e| e.into_inner()).take();
            return self.install_video(id, open.and_then(|f| f()));
        };
        self.opening.insert(
            id.clone(),
            Opening {
                done,
                worker: Some(worker),
                touched: clock,
            },
        );
    }

    /// Wait for every video opening off the frame and install it, for a caller
    /// that must draw it now, as a test does.
    pub fn settle_opens(&mut self) {
        for worker in self.opening.values_mut().filter_map(|o| o.worker.take()) {
            let _ = worker.join();
        }
        self.land_opened();
    }

    /// Install the videos whose open has landed, and let go of those the
    /// document stopped carrying meanwhile.
    fn land_opened(&mut self) {
        let clock = self.clock;
        let mut landed = Vec::new();
        self.opening.retain(|id, o| {
            let done = o.done.lock().unwrap_or_else(|e| e.into_inner()).take();
            match done {
                Some(opened) => {
                    if o.touched == clock {
                        landed.push((id.clone(), opened));
                    }
                    false
                }
                None => o.touched == clock,
            }
        });
        for (id, opened) in landed {
            self.install_video(&id, opened);
        }
    }

    /// Hold a video `ensure_video` opened, or record that it did not open.
    fn install_video(&mut self, id: &ImageId, opened: Opened) {
        let clock = self.clock;
        let held = self.entries.get_mut(id).map(|e| {
            e.frames_read = true;
            e.data.clone()
        });
        let Some((feed, first)) = opened else {
            if held.is_none() {
                self.failed.insert(id.clone(), DecodeError::Corrupt);
            }
            return;
        };
        let Some(first) = held.or(first) else {
            self.failed.insert(id.clone(), DecodeError::Corrupt);
            return;
        };
        let video = Video {
            fps: feed.fps(),
            rate: feed.rate(),
            length: feed.length(),
            feed: Mutex::new(feed),
            first: first.clone(),
            wanted: None,
            at: 0,
        };
        self.entries.insert(
            id.clone(),
            Entry {
                bytes: VIDEO_FRAMES_HELD * first.data.data().len(),
                data: first,
                touched: clock,
                motion: None,
                frames_read: true,
                later: None,
                video: Some(video),
            },
        );
        self.generation += 1;
    }

    /// Take the frames videos' feeds have ready, each moving `generation`.
    fn take_video_frames(&mut self) {
        for e in self.entries.values_mut() {
            let Some(v) = &mut e.video else { continue };
            let feed = v.feed.get_mut().unwrap_or_else(|e| e.into_inner());
            if let Some(frame) = feed.take() {
                e.data = frame;
                v.at = v.wanted.take().unwrap_or(v.at);
                self.generation += 1;
                self.frame_moves += 1;
            }
        }
    }

    /// Bring each video the last drawing showed up to the clock's frame now,
    /// answering whether any frame changed. A video that came on show in that
    /// drawing stood at the frame it last showed; a caller drawing through a
    /// blocking codec (a take's video) draws again when this answers true.
    pub fn catch_up_videos(&mut self) -> bool {
        let Some(t) = self.time else { return false };
        let shown: Vec<ImageId> = {
            let shown = self.shown_moving.lock().unwrap_or_else(|e| e.into_inner());
            shown.keys().map(|(id, _)| id.clone()).collect()
        };
        let mut changed = false;
        for id in shown {
            if self.held.as_ref() == Some(&id) {
                continue;
            }
            let Some(e) = self.entries.get_mut(&id) else {
                continue;
            };
            let Some(v) = &mut e.video else { continue };
            let i = crate::video::frame_index(t, v.fps, v.length);
            if v.at == i {
                continue;
            }
            let feed = v.feed.get_mut().unwrap_or_else(|e| e.into_inner());
            feed.want(t);
            if let Some(frame) = feed.take() {
                e.data = frame;
                v.at = i;
                v.wanted = None;
                self.generation += 1;
                self.frame_moves += 1;
                changed = true;
            }
        }
        changed
    }

    /// A video's frame at `poster`, decoded once and kept.
    fn video_poster(&self, id: &ImageId, v: &Video, poster: f64) -> Option<ImageData> {
        if poster == 0.0 {
            return Some(v.first.clone());
        }
        let key = (id.clone(), poster.to_bits());
        if let Some(f) = self
            .posters
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&key, self.clock)
        {
            return Some(f);
        }
        let frame = v
            .feed
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .still(poster)?;
        // A scrub asks a new moment every step: the frames it passed go before
        // the posters a document shows, which are asked every drawing.
        let mut posters = self.posters.lock().unwrap_or_else(|e| e.into_inner());
        posters.insert(key, frame.clone(), self.clock);
        Some(frame)
    }

    /// Hold `id`'s moving picture at its poster whatever the clock says, or
    /// release it with `None`.
    pub fn hold(&mut self, id: Option<ImageId>) {
        if self.held != id {
            self.held = id;
            self.generation += 1;
        }
    }

    /// Put every moving picture at `time` seconds on the one clock, or at its
    /// poster with `None`. Moves [`Self::generation`] when a moving picture the
    /// last drawing showed would now show another frame.
    pub fn set_time(&mut self, time: Option<f64>) {
        let was_running = self.time.is_some();
        self.time = time.filter(|t| t.is_finite());
        if self.time.is_some() && !self.plays {
            self.plays = true;
            for e in self.entries.values_mut() {
                let Some(later) = e.later.take() else {
                    continue;
                };
                let decode = || decode_frames(&later.bytes, ImageFormat::Gif).map(Arc::new);
                if let Some(m) = later.frames.into_inner().unwrap_or_else(decode) {
                    Self::read_motion(e, m);
                    self.generation += 1;
                }
            }
        }
        // A video on show swaps between its feed's frame and its poster when the
        // clock starts or stops.
        let toggled = was_running != self.time.is_some();
        let moved = {
            let shown = self.shown_moving.lock().unwrap_or_else(|e| e.into_inner());
            shown.iter().any(|((id, poster), &was)| {
                let Some(e) = self.entries.get(id) else {
                    return false;
                };
                match &e.motion {
                    Some(m) => m.index_at(self.moment(id, f64::from_bits(*poster))) != was,
                    None => toggled && e.video.is_some(),
                }
            })
        };
        if moved {
            self.generation += 1;
            self.frame_moves += 1;
        }
        // A video on show is asked for the clock's frame; it lands in a later
        // `prepare`, when its feed has it.
        let Some(t) = self.time else { return };
        let shown: Vec<ImageId> = {
            let shown = self.shown_moving.lock().unwrap_or_else(|e| e.into_inner());
            shown.keys().map(|(id, _)| id.clone()).collect()
        };
        for id in shown {
            if self.held.as_ref() == Some(&id) {
                continue;
            }
            if let Some(v) = self.entries.get_mut(&id).and_then(|e| e.video.as_mut()) {
                v.feed.get_mut().unwrap_or_else(|e| e.into_inner()).want(t);
                v.wanted = Some(crate::video::frame_index(t, v.fps, v.length));
            }
        }
    }

    /// Forget which moving pictures are on show, before a drawing of the whole
    /// view; a drawing of part of it (a pan, a patch) adds to what is kept.
    pub fn begin_draw(&self) {
        let mut shown = self.shown_moving.lock().unwrap_or_else(|e| e.into_inner());
        shown.clear();
    }

    /// Seconds until a moving picture on show changes frame, `None` when none
    /// is on show or the clock is stopped: when the caller owes a repaint.
    pub fn next_frame_in(&self) -> Option<f64> {
        let t = self.time?;
        let shown = self.shown_moving.lock().unwrap_or_else(|e| e.into_inner());
        shown
            .keys()
            .filter(|(id, _)| self.held.as_ref() != Some(id))
            .filter_map(|(id, _)| {
                let e = self.entries.get(id)?;
                match (&e.motion, &e.video) {
                    (Some(m), _) => Some(m.due_after(t)),
                    (None, Some(v)) => Some(crate::video::due_after(t, v.fps, v.length)),
                    (None, None) => None,
                }
            })
            .min_by(f64::total_cmp)
    }

    /// The frames of `id`, when it moves.
    pub fn motion(&self, id: &ImageId) -> Option<&Arc<Motion>> {
        self.entries.get(id)?.motion.as_ref()
    }

    /// The frame `r` shows now: the clock's, or its poster's when stopped.
    fn frame_of(&self, r: &ImageRef, m: &Motion) -> usize {
        m.index_at(self.moment(&r.id, r.poster))
    }

    /// The moment `id` shows: the clock's, or `poster` when the clock is
    /// stopped or `id` is held.
    fn moment(&self, id: &ImageId, poster: f64) -> f64 {
        match (self.time, self.held.as_ref() == Some(id)) {
            (Some(t), false) => t,
            _ => poster,
        }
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

    /// Start building the full-resolution answer for an adjustment that has
    /// stood still, on a worker; [`Self::land_promotion`] swaps it in for the
    /// preview on a later frame, which goes on drawing the preview meanwhile.
    ///
    /// Runs off the two previous frames' asks (see [`SETTLED_FRAMES`]). The
    /// pipeline comes from the entry, since the previewed value may be an override
    /// the document never saw. One at a time; one whose value the last frame did
    /// not draw (the slider moved on) is let go, its thread left to finish unheard.
    /// The pick is sorted so the order is not a hash order.
    fn promote_settled(&mut self) {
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
    fn land_promotion(&mut self, block: bool) {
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
    fn settle_promotion(&mut self) {
        self.land_promotion(true);
    }

    /// Drop derived buffers nothing is looking at.
    ///
    /// A **preview** is one position of a slider nobody returns to, so it goes as
    /// soon as it is stale. A **full** buffer cost real work, so it goes only under
    /// the budget (§15 D160). The budget is enforced by [`trim_derived`], which
    /// [`Self::pixels`] also calls: paths that `prepare` once never reach this.
    fn evict_derived(&mut self) {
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

    /// How many reduced copies the atlas cache holds.
    #[cfg(test)]
    fn atlas_len(&self) -> usize {
        let cache = self.derived.lock().unwrap_or_else(|e| e.into_inner());
        cache.atlas.len()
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
                    let small = reduced(&base.data, PREVIEW_EDGE)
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
        // A moving picture's thumbnail is its poster, never the frame playing.
        let poster = (base.video.as_ref()).and_then(|v| self.video_poster(&r.id, v, r.poster));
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

    /// Hold a moving GIF's frames, decoded by [`decode_frames`] elsewhere (an
    /// import's worker), under `id`, so no `prepare` decodes them on the frame.
    /// Over pixels adopted without their frames, the frames replace them.
    pub fn adopt_motion(&mut self, id: &ImageId, motion: Arc<Motion>) {
        self.failed.remove(id);
        let clock = self.clock;
        if let Some(entry) = self.entries.get_mut(id) {
            entry.touched = clock;
            if !entry.frames_read {
                entry.frames_read = true;
                entry.bytes = motion.bytes();
                entry.data = motion.frames[0].clone();
                entry.motion = Some(motion);
                self.generation += 1;
            }
            return;
        }
        self.entries.insert(
            id.clone(),
            Entry {
                data: motion.frames[0].clone(),
                bytes: motion.bytes(),
                touched: clock,
                motion: Some(motion),
                frames_read: true,
                later: None,
                video: None,
            },
        );
        self.generation += 1;
    }

    /// Hold `data`, decoded by [`decode`] elsewhere, under `id` unless it is held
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

    /// `entry` drawn from `motion`'s frames, its first frame shared rather than
    /// held twice.
    fn read_motion(entry: &mut Entry, motion: Arc<Motion>) {
        entry.bytes = motion.bytes();
        entry.data = motion.frames[0].clone();
        entry.motion = Some(motion);
        entry.later = None;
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

/// Whether these bytes carry the signature of one of the four formats v1 accepts.
///
/// Bytes `image` cannot place at all are accepted and left to the hinted decoder.
/// Split out of [`fn@decode`] so it can be asserted directly: the end-to-end BMP
/// test only discriminates under `cargo test --workspace` (§15 D600).
fn signature_is_accepted(bytes: &[u8]) -> bool {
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
    let (decoded, icc) = read(bytes, None)
        .or_else(|_| read(bytes, Some(hinted)))
        .map_err(|_| DecodeError::Corrupt)?;
    let (width, height) = (decoded.width(), decoded.height());
    if width > MAX_EDGE || height > MAX_EDGE {
        return Err(DecodeError::TooLarge { width, height });
    }
    if width == 0 || height == 0 {
        return Err(DecodeError::Corrupt);
    }
    // Before the expansion: `into_rgba8` is where the memory is spent and where
    // an allocation failure would abort the process (§15 D449).
    let bytes = u64::from(width) * u64::from(height) * 4;
    if bytes > MAX_DECODED_BYTES {
        return Err(DecodeError::TooMuchPixelData {
            width,
            height,
            bytes,
        });
    }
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

/// A GIF's frame count, length in seconds and size, read from its frame
/// headers without decoding pixels: frames counted up to the first that does
/// not read whole, a delay of 10 ms or less read as [`GIF_FLOOR_DELAY`].
/// `None` for bytes that are no GIF.
fn gif_headers(bytes: &[u8]) -> Option<(u64, f64, (u32, u32))> {
    if !bytes.starts_with(b"GIF8") {
        return None;
    }
    let mut options = gif::DecodeOptions::new();
    options.skip_frame_decoding(true);
    let mut decoder = options.read_info(std::io::Cursor::new(bytes)).ok()?;
    let size = (u32::from(decoder.width()), u32::from(decoder.height()));
    let (mut frames, mut length) = (0u64, 0.0);
    while let Ok(Some(frame)) = decoder.read_next_frame() {
        frames += 1;
        length += match frame.delay {
            0 | 1 => GIF_FLOOR_DELAY,
            d => f64::from(d) / 100.0,
        };
    }
    Some((frames, length, size))
}

/// A GIF's frame count and length in seconds when it plays; `None` for one
/// that draws as a still of its first frame. The one answer to "does this GIF
/// play?", which every drawing reader shares: more than one frame
/// ([`gif_headers`]), a size within [`MAX_EDGE`], and all of them composited
/// at that size within [`MAX_DECODED_BYTES`].
pub fn gif_timing(bytes: &[u8]) -> Option<(usize, f64)> {
    let (frames, length, (w, h)) = gif_headers(bytes)?;
    if w == 0 || h == 0 || w > MAX_EDGE || h > MAX_EDGE {
        return None;
    }
    let held = frames * u64::from(w) * u64::from(h) * 4;
    (frames > 1 && held <= MAX_DECODED_BYTES).then_some((frames as usize, length))
}

/// Whether `bytes` are a GIF of more than one frame, whether or not it plays
/// ([`gif_timing`]): the question for a door that must not rewrite a moving
/// picture's bytes, since a GIF too large to play still holds its frames.
pub fn moves(bytes: &[u8], format: ImageFormat) -> bool {
    format == ImageFormat::Gif && gif_headers(bytes).is_some_and(|(frames, ..)| frames > 1)
}
/// Every frame of a GIF that moves ([`gif_timing`]), composited at its size,
/// or `None` for a picture that does not, which shows its first frame as a
/// still. The frames are the count and length [`gif_timing`] gave.
pub fn decode_frames(bytes: &[u8], format: ImageFormat) -> Option<Motion> {
    use image::AnimationDecoder;
    if format != ImageFormat::Gif {
        return None;
    }
    let (count, length) = gif_timing(bytes)?;
    let decoder = image::codecs::gif::GifDecoder::new(std::io::Cursor::new(bytes)).ok()?;
    let (mut frames, mut starts, mut at) = (Vec::new(), Vec::new(), 0.0);
    let mut held = 0u64;
    for frame in decoder.into_frames().take(count) {
        // A frame whose blocks read whole but whose pixels do not decode ends
        // the decoding there; the last frame that did stands for the rest.
        let Ok(frame) = frame else { break };
        let (numer, denom) = frame.delay().numer_denom_ms();
        let ms = f64::from(numer) / f64::from(denom.max(1));
        let delay = match ms <= 10.0 {
            true => GIF_FLOOR_DELAY,
            false => ms / 1000.0,
        };
        let buffer = frame.into_buffer();
        let (width, height) = buffer.dimensions();
        if width == 0 || height == 0 || width > MAX_EDGE || height > MAX_EDGE {
            return None;
        }
        held += u64::from(width) * u64::from(height) * 4;
        if held > MAX_DECODED_BYTES {
            return None;
        }
        starts.push(at);
        at += delay;
        frames.push(ImageData {
            data: Blob::new(Arc::new(buffer.into_raw())),
            format: PenikoFormat::Rgba8,
            alpha_type: ImageAlphaType::Alpha,
            width,
            height,
        });
    }
    let last = frames.last()?.clone();
    let missing = count.saturating_sub(frames.len());
    if missing > 0 {
        // The headers give only the whole length, which the frames left share.
        let each = (length - at).max(0.0) / missing as f64;
        for _ in 0..missing {
            starts.push(at);
            at += each;
            frames.push(last.clone());
        }
    }
    (frames.len() > 1).then_some(Motion {
        frames,
        starts,
        length: at,
    })
}

/// `bytes` decoded as `format`, or as their signature says when `None`, with the
/// ICC profile they carry. `load_from_memory`'s two steps, keeping the profile.
fn read(
    bytes: &[u8],
    format: Option<image::ImageFormat>,
) -> image::ImageResult<(image::DynamicImage, Option<Vec<u8>>)> {
    use image::ImageDecoder;
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes));
    match format {
        Some(f) => reader.set_format(f),
        None => reader = reader.with_guessed_format()?,
    }
    let mut decoder = reader.into_decoder()?;
    // A profile that cannot be read is no profile: the pixels are taken as sRGB.
    let icc = decoder.icc_profile().ok().flatten();
    Ok((image::DynamicImage::from_decoder(decoder)?, icc))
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
/// of the pipeline or produced by [`mastik_core::transfer`]. It exists because one
/// `apply` per pixel is too slow for a scrub, which rebuilds the buffer every
/// frame; the tables and the dev profile's `opt-level` are separate fixes.
struct AdjustLut {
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
    fn build(p: &AdjustPipeline) -> Self {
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
            (mastik_core::transfer(c, x) * 255.0 + 0.5) as u8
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
    fn apply(&self, rgb: [u8; 3]) -> [u8; 3] {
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
fn trim_derived(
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
fn adjusted_data(src: &ImageData, pipeline: &AdjustPipeline) -> ImageData {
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
const HISTOGRAM_READS: u64 = 1 << 16;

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
fn reduced(src: &ImageData, edge: u32) -> Option<(ImageData, Affine)> {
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
fn reduced_by(src: &ImageData, f: u32) -> Option<(ImageData, Affine)> {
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
                        fills: mastik_core::keyed_by_position([Fill {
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

        /// `PREVIEW_EDGE` is a floor: a picture merely over it is not reduced, and
        /// one that is reduced never drops below it. flip: round the factor up in
        /// `reduced` → the first loop fails, as every size reduces.
        #[test]
        fn a_picture_just_over_the_floor_keeps_all_of_itself() {
            let probe = |n: u32| {
                let mut store = ImageStore::interactive();
                store
                    .insert(&id("a"), &png_square(n), ImageFormat::Png)
                    .expect("the fixture decodes");
                store
                    .pixels(&reference("a", |a| a.exposure = 0.5))
                    .expect("held")
                    .data
                    .width
            };
            for n in [PREVIEW_EDGE + 1, PREVIEW_EDGE * 2 - 1] {
                assert_eq!(
                    probe(n),
                    n,
                    "a {n}-pixel picture is under twice the floor and must be left alone"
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
        assert_eq!(store.bytes_held(), one + 3 * one, "its frames, once drawn");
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

    /// A [`FakeFeed`] counting what it decodes.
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
