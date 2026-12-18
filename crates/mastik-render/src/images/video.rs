//! Videos: played through the codec a store is lent, opened off the frame
//! where the codec can wake it, and their poster frames kept.

use super::*;

/// A video the store plays through the codec it was lent.
pub(super) struct Video {
    /// Behind a lock because a poster is asked for where pixels are read, by a
    /// scene walk that holds the store immutably.
    pub(super) feed: Mutex<Box<dyn crate::video::VideoFeed>>,
    /// The rate frames are asked at, and the clip's own rate, which the chrome
    /// reads (`VideoFeed::fps`, `VideoFeed::rate`).
    pub(super) fps: f64,
    rate: f64,
    pub(super) length: f64,
    /// Its first frame, the default poster.
    pub(super) first: ImageData,
    /// The frame index last asked of the feed, and the one `Entry::data`
    /// shows: exact through a blocking feed, which hands over what was asked.
    pub(super) wanted: Option<u64>,
    at: u64,
}

/// A video's feed and first frame as a codec opened it: `None` when the bytes
/// did not open, the frame `None` when the store already held one.
type Opened = Option<(Box<dyn crate::video::VideoFeed>, Option<ImageData>)>;

/// A video being opened on a worker; the worker fills `done`, then wakes.
pub(super) struct Opening {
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

/// The most videos' poster frames kept at once, beyond each one's first frame.
pub(super) const VIDEO_POSTERS: usize = 16;

/// The frames a held video is counted at against the budget: its first, the
/// one playing, and the buffer its feed's decoder writes into.
pub(super) const VIDEO_FRAMES_HELD: usize = 3;

/// The most videos the document no longer carries that a store keeps, however
/// far under budget: each holds a decoder and its thread, which the budget's
/// bytes do not weigh.
pub(super) const STALE_VIDEOS: usize = 2;

/// Videos' poster frames past their first. Past [`VIDEO_POSTERS`], a new one
/// pushes out the one least lately asked for, never one asked since the last
/// `prepare`: a drawing showing more posters than the cap keeps them all,
/// rather than decoding each again every drawing.
#[derive(Default)]
pub(super) struct Posters {
    /// Each frame by picture and poster, and the `prepare` clock and the ask
    /// it was last asked at.
    pub(super) frames: FxHashMap<(ImageId, u64), (ImageData, u64, u64)>,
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
    pub(super) fn ensure_video(&mut self, id: &ImageId, bytes: &Arc<[u8]>) {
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

    /// Wait for every video opening and every still decoding off the frame and
    /// hold it, for a caller that must draw it now, as a test does.
    pub fn settle_opens(&mut self) {
        for worker in self.opening.values_mut().filter_map(|o| o.worker.take()) {
            let _ = worker.join();
        }
        self.land_opened();
        self.settle_decodes();
    }

    /// Install the videos whose open has landed, and let go of those the
    /// document stopped carrying meanwhile.
    pub(super) fn land_opened(&mut self) {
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
    pub(super) fn take_video_frames(&mut self) {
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
    pub(super) fn video_poster(&self, id: &ImageId, v: &Video, poster: f64) -> Option<ImageData> {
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
}
