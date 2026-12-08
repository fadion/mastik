//! The decode cache's video codec ([`mastik_render::video::VideoCodec`]) over
//! [`crate::media::clip::Clip`]. [`Codec::blocking`] decodes where it is asked, as an
//! export wants; [`Codec::threaded`] gives each video a decoder thread of its
//! own, so the canvas never waits on a frame and is woken when one is ready.

use crate::media::clip::Clip;
use mastik_core::peniko::{Blob, ImageAlphaType, ImageData, ImageFormat};
use mastik_render::video::{VideoCodec, VideoFeed};
use std::sync::{Arc, Condvar, Mutex};

/// The decode cache an export draws through: full resolution, as
/// `ImageStore::new` is, and lent a blocking codec, so a video draws as its
/// poster rather than as a missing picture.
pub fn store() -> mastik_render::ImageStore {
    mastik_render::ImageStore::new().with_video(Codec::blocking().shared())
}

/// Opens a video for the decode cache.
pub struct Codec {
    /// Called from a decoder thread when a frame is ready; `None` decodes on
    /// the asking thread instead.
    wake: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl Codec {
    /// A codec that decodes each frame when it is taken.
    pub fn blocking() -> Self {
        Self { wake: None }
    }

    /// A codec whose videos decode on threads of their own, calling `wake`
    /// whenever a frame is ready to take.
    pub fn threaded(wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            wake: Some(Arc::new(wake)),
        }
    }

    /// The codec as the decode cache holds one.
    pub fn shared(self) -> mastik_render::video::SharedCodec {
        Arc::new(self)
    }
}

impl VideoCodec for Codec {
    /// Opening decodes the first frame to learn the size; it is kept for the
    /// store's first ask, so the opening thread decodes it only once.
    fn open(&self, bytes: Arc<[u8]>) -> Option<Box<dyn VideoFeed>> {
        let mut clip = Clip::open(Arc::clone(&bytes)).ok()?;
        let info = Info {
            length: clip.duration_s(),
            fps: clip.pace(),
            rate: clip.fps(),
            size: (clip.width(), clip.height()),
        };
        let first = frame(&mut clip, 0.0, info.size);
        Some(match &self.wake {
            None => Box::new(Blocking {
                clip,
                info,
                wanted: None,
                first,
            }),
            Some(wake) => Box::new(Threaded::start(clip, info, bytes, first, Arc::clone(wake))?),
        })
    }

    fn waker(&self) -> Option<mastik_render::video::Waker> {
        self.wake.clone()
    }
}

#[derive(Clone, Copy)]
struct Info {
    length: f64,
    /// [`Clip::pace`], so the store asks often enough for a variable-rate
    /// clip's bursts.
    fps: f64,
    /// [`Clip::fps`], the clip's own rate.
    rate: f64,
    size: (u32, u32),
}

/// RGBA8 of `size` as the cache's pixels.
fn image(rgba: Vec<u8>, (width, height): (u32, u32)) -> ImageData {
    ImageData {
        data: Blob::new(Arc::new(rgba)),
        format: ImageFormat::Rgba8,
        alpha_type: ImageAlphaType::Alpha,
        width,
        height,
    }
}

fn frame(clip: &mut Clip, t: f64, size: (u32, u32)) -> Option<ImageData> {
    clip.frame_at(t).ok().map(|rgba| image(rgba.to_vec(), size))
}

/// Decodes on the thread that takes.
struct Blocking {
    clip: Clip,
    info: Info,
    wanted: Option<f64>,
    /// The first frame, decoded to open, until it is asked for.
    first: Option<ImageData>,
}

impl VideoFeed for Blocking {
    fn length(&self) -> f64 {
        self.info.length
    }

    fn fps(&self) -> f64 {
        self.info.fps
    }

    fn rate(&self) -> f64 {
        self.info.rate
    }

    fn size(&self) -> (u32, u32) {
        self.info.size
    }

    fn want(&mut self, t: f64) {
        self.wanted = Some(t);
    }

    fn take(&mut self) -> Option<ImageData> {
        let t = self.wanted.take()?;
        frame(&mut self.clip, t, self.info.size)
    }

    fn still(&mut self, t: f64) -> Option<ImageData> {
        frame(&mut self.clip, t, self.info.size)
    }

    fn first(&mut self) -> Option<ImageData> {
        self.first.take().or_else(|| self.still(0.0))
    }
}

/// What the asking side and a decoder thread share.
#[derive(Default)]
struct Shared {
    wanted: Option<f64>,
    ready: Option<ImageData>,
    quit: bool,
}

/// Decodes on a thread of its own, the newest ask winning over any older one
/// it has not reached.
struct Threaded {
    shared: Arc<(Mutex<Shared>, Condvar)>,
    info: Info,
    /// The bytes again, for a poster: a second decoder, so a still never
    /// moves the playing one off its place. Opened at the first poster past
    /// the first frame and kept, so a scrub decodes on from its last frame.
    bytes: Arc<[u8]>,
    posters: Option<Clip>,
    /// The first frame, decoded to open, until it is asked for.
    first: Option<ImageData>,
}

impl Threaded {
    fn start(
        mut clip: Clip,
        info: Info,
        bytes: Arc<[u8]>,
        first: Option<ImageData>,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) -> Option<Self> {
        let shared = Arc::new((Mutex::new(Shared::default()), Condvar::new()));
        let theirs = Arc::clone(&shared);
        std::thread::Builder::new()
            .name("mastik-video".into())
            .spawn(move || {
                let (lock, ready) = &*theirs;
                // The frame last handed over, by the clip's own times: an
                // even grid would merge a variable-rate clip's close frames.
                let mut last: Option<usize> = None;
                loop {
                    let t = {
                        let mut s = lock.lock().unwrap_or_else(|e| e.into_inner());
                        while s.wanted.is_none() && !s.quit {
                            s = ready.wait(s).unwrap_or_else(|e| e.into_inner());
                        }
                        if s.quit {
                            return;
                        }
                        s.wanted.take().unwrap_or_default()
                    };
                    let at = clip.frame_of(t);
                    if last == Some(at) {
                        continue;
                    }
                    let Some(f) = frame(&mut clip, t, info.size) else {
                        continue;
                    };
                    last = Some(at);
                    lock.lock().unwrap_or_else(|e| e.into_inner()).ready = Some(f);
                    wake();
                }
            })
            .ok()?;
        Some(Self {
            shared,
            info,
            bytes,
            posters: None,
            first,
        })
    }
}

impl Drop for Threaded {
    fn drop(&mut self) {
        let (lock, ready) = &*self.shared;
        lock.lock().unwrap_or_else(|e| e.into_inner()).quit = true;
        ready.notify_all();
    }
}

impl VideoFeed for Threaded {
    fn length(&self) -> f64 {
        self.info.length
    }

    fn fps(&self) -> f64 {
        self.info.fps
    }

    fn rate(&self) -> f64 {
        self.info.rate
    }

    fn size(&self) -> (u32, u32) {
        self.info.size
    }

    fn want(&mut self, t: f64) {
        let (lock, ready) = &*self.shared;
        lock.lock().unwrap_or_else(|e| e.into_inner()).wanted = Some(t);
        ready.notify_all();
    }

    fn take(&mut self) -> Option<ImageData> {
        let (lock, _) = &*self.shared;
        lock.lock().unwrap_or_else(|e| e.into_inner()).ready.take()
    }

    fn still(&mut self, t: f64) -> Option<ImageData> {
        let clip = match &mut self.posters {
            Some(c) => c,
            None => self
                .posters
                .insert(Clip::open(Arc::clone(&self.bytes)).ok()?),
        };
        frame(clip, t, self.info.size)
    }

    fn first(&mut self) -> Option<ImageData> {
        self.first.take().or_else(|| self.still(0.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A threaded feed hands over the frame asked for and wakes its caller;
    /// a blocking one decodes when taken; both give a poster on demand, and
    /// the frame they decoded to open as their first.
    ///
    /// flip: `Threaded::start` never calling `wake` → fails at "woken".
    #[test]
    fn both_feeds_give_the_frame_asked_for() {
        let bytes: Arc<[u8]> = crate::media::clip::tests::fixture((64, 48), 30, 30, 10).into();
        let mut blocking = Codec::blocking().open(Arc::clone(&bytes)).expect("opens");
        let zero = blocking.still(0.0).expect("frame 0");
        assert_eq!(
            blocking.first().expect("first").data.data(),
            zero.data.data()
        );
        assert!(
            (blocking.length() - 1.0).abs() < 0.05,
            "{}",
            blocking.length()
        );
        blocking.want(0.5);
        let f = blocking.take().expect("decoded when taken");
        assert_eq!(f.width, blocking.size().0);
        assert!(blocking.take().is_none(), "one frame an ask");

        let (tx, rx) = std::sync::mpsc::channel();
        let tx = Mutex::new(tx);
        let codec = Codec::threaded(move || {
            let _ = tx.lock().unwrap().send(());
        });
        let mut threaded = codec.open(Arc::clone(&bytes)).expect("opens");
        let first = threaded.first().expect("the frame decoded to open");
        assert_eq!(first.data.data(), zero.data.data());
        threaded.want(0.5);
        rx.recv_timeout(std::time::Duration::from_secs(10))
            .expect("woken");
        let g = threaded.take().expect("ready");
        assert_eq!(g.data.data(), f.data.data(), "the same frame either way");
        let poster = threaded.still(0.5).expect("a poster");
        assert_eq!(
            poster.data.data(),
            f.data.data(),
            "the poster is that frame"
        );
    }

    /// A threaded feed of a variable-rate clip, its last frames 2 ms apart,
    /// is paced faster than its mean and hands over each frame asked for at
    /// its own start, however close the frames sit.
    ///
    /// It names its own rate, the mean, apart from that pace.
    ///
    /// flip: `Codec::open` pacing by `Clip::fps` → fails at "paced"; the
    /// decoder thread skipping by `frame_index` on the paced grid → fails at
    /// "frame 2 handed over"; `Info::rate` from `Clip::pace` → fails at "its
    /// own rate".
    #[test]
    fn a_threaded_feed_hands_over_each_frame_of_a_burst() {
        let starts = [0, 300, 302, 304];
        let bytes: Arc<[u8]> =
            crate::media::clip::tests::timed_fixture((64, 48), 600, &starts, 600).into();
        let (tx, rx) = std::sync::mpsc::channel();
        let tx = Mutex::new(tx);
        let codec = Codec::threaded(move || {
            let _ = tx.lock().unwrap().send(());
        });
        let mut feed = codec.open(bytes).expect("opens");
        assert!(
            (feed.fps() - crate::media::clip::MAX_PACE).abs() < 1e-9,
            "paced"
        );
        assert!(
            (feed.rate() - 4.0).abs() < 1e-9,
            "its own rate, four frames in a second: {}",
            feed.rate()
        );
        for (k, &start) in starts.iter().enumerate().skip(1) {
            feed.want(start as f64 / 600.0);
            rx.recv_timeout(std::time::Duration::from_secs(5))
                .unwrap_or_else(|_| panic!("frame {k} handed over"));
            let f = feed.take().expect("ready");
            let shown = crate::media::clip::tests::which(f.data.data(), (f.width, f.height));
            assert_eq!(shown, k, "frame {k}");
        }
    }
}
