//! Moving pictures: a GIF's frames and timing, and the one clock every moving
//! picture reads.

use super::*;

/// The frames of a moving picture, composited at its size, and when each
/// starts.
pub struct Motion {
    pub(super) frames: Vec<ImageData>,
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

    /// What the frames hold: their pixels and each frame's own keeping.
    pub(super) fn bytes(&self) -> usize {
        (self.frames.iter())
            .map(|f| f.data.data().len() + FRAME_OVERHEAD as usize)
            .sum()
    }
}

/// What a decoded frame holds besides its pixels (its buffer's two heap blocks
/// and its start), counted against the budget so a GIF of millions of 1×1
/// frames weighs what it holds.
pub(super) const FRAME_OVERHEAD: u64 = 128;

/// The most frames a GIF plays: at the fastest delay browsers honour, over a
/// quarter of an hour. One past it draws as its still.
const MAX_GIF_FRAMES: u64 = 10_000;

/// The shortest a GIF frame shows, in seconds: a delay of 10 ms or less reads
/// as 100 ms, as browsers draw it, so a GIF written with no delay plays here at
/// the speed it plays on the web.
const GIF_FLOOR_DELAY: f64 = 0.1;

impl ImageStore {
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
    pub(super) fn frame_of(&self, r: &ImageRef, m: &Motion) -> usize {
        m.index_at(self.moment(&r.id, r.poster))
    }

    /// The moment `id` shows: the clock's, or `poster` when the clock is
    /// stopped or `id` is held.
    pub(super) fn moment(&self, id: &ImageId, poster: f64) -> f64 {
        match (self.time, self.held.as_ref() == Some(id)) {
            (Some(t), false) => t,
            _ => poster,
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

    /// `entry` drawn from `motion`'s frames, its first frame shared rather than
    /// held twice.
    pub(super) fn read_motion(entry: &mut Entry, motion: Arc<Motion>) {
        entry.bytes = motion.bytes();
        entry.data = motion.frames[0].clone();
        entry.motion = Some(motion);
        entry.later = None;
    }
}

/// A GIF's frame count, length in seconds and size, read from its frame
/// headers without decoding pixels: frames counted up to the first that does
/// not read whole, a delay of 10 ms or less read as [`GIF_FLOOR_DELAY`].
/// `None` for bytes that are no GIF. The size is `(0, 0)` when a frame is larger
/// in area than the logical screen: the decoder allocates each frame at its own
/// descriptor's size, so a 16×16 GIF with an 8000×8000 frame would otherwise
/// pass every screen-sized bound.
fn gif_headers(bytes: &[u8]) -> Option<(u64, f64, (u32, u32))> {
    if !bytes.starts_with(b"GIF8") {
        return None;
    }
    let mut options = gif::DecodeOptions::new();
    options.skip_frame_decoding(true);
    let mut decoder = options.read_info(std::io::Cursor::new(bytes)).ok()?;
    let mut size = (u32::from(decoder.width()), u32::from(decoder.height()));
    let (mut frames, mut length) = (0u64, 0.0);
    while let Ok(Some(frame)) = decoder.read_next_frame() {
        let area = u64::from(frame.width) * u64::from(frame.height);
        if area > u64::from(size.0) * u64::from(size.1) {
            size = (0, 0);
        }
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
/// play?", which every drawing reader shares: more than one frame and no more
/// than [`MAX_GIF_FRAMES`] ([`gif_headers`]), a size within [`MAX_EDGE`], and
/// all of them composited at that size, each with its keeping, within
/// [`MAX_DECODED_BYTES`].
pub fn gif_timing(bytes: &[u8]) -> Option<(usize, f64)> {
    let (frames, length, (w, h)) = gif_headers(bytes)?;
    if w == 0 || h == 0 || w > MAX_EDGE || h > MAX_EDGE {
        return None;
    }
    let held = frames * (u64::from(w) * u64::from(h) * 4 + FRAME_OVERHEAD);
    (frames > 1 && frames <= MAX_GIF_FRAMES && held <= MAX_DECODED_BYTES)
        .then_some((frames as usize, length))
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
        held += u64::from(width) * u64::from(height) * 4 + FRAME_OVERHEAD;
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
