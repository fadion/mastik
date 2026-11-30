//! How the decode cache plays a video without knowing a codec: whoever has a
//! decoder (the app, an export) lends the store a [`VideoCodec`], and the store
//! asks each video's [`VideoFeed`] for frames by time. `mastik-render` builds for
//! the web player too, which plays video through the browser, so the codec stays
//! outside it.

use peniko::ImageData;
use std::sync::Arc;

/// Opens a video's bytes for playing.
pub trait VideoCodec: Send + Sync {
    /// A feed for `bytes`, or `None` when they do not read as a video.
    fn open(&self, bytes: Arc<[u8]>) -> Option<Box<dyn VideoFeed>>;
    /// What to call when work done off the asking thread is ready, for a codec
    /// whose feeds decode there; the store then opens its videos off the frame
    /// too. `None`, the default, opens where asked, as an export wants.
    fn waker(&self) -> Option<Waker> {
        None
    }
}

/// Called from a worker when what it made is ready to take.
pub type Waker = Arc<dyn Fn() + Send + Sync>;

/// One video being played: asked for a moment, it decodes that frame where it
/// likes and hands it over when it is ready.
pub trait VideoFeed: Send {
    /// One loop, in seconds.
    fn length(&self) -> f64;
    /// Frames a second the store asks at: for a variable-rate clip, the rate
    /// of its closest frames rather than its mean, so a burst is not skipped.
    fn fps(&self) -> f64;
    /// The clip's own frame rate, its frames over its length, as the chrome
    /// names it: [`Self::fps`] for a clip whose frames are evenly spaced.
    fn rate(&self) -> f64 {
        self.fps()
    }
    /// The pixel size of every frame.
    fn size(&self) -> (u32, u32);
    /// Ask for the frame showing `t` seconds in, wrapped at the length, without
    /// waiting for it.
    fn want(&mut self, t: f64);
    /// The newest frame decoded since the last call.
    fn take(&mut self) -> Option<ImageData>;
    /// The frame showing `t` seconds in, waiting for it: a poster.
    fn still(&mut self, t: f64) -> Option<ImageData>;
    /// The first frame, the default poster, asked once as the store opens
    /// the feed: a feed that decoded it to open hands that over.
    fn first(&mut self) -> Option<ImageData> {
        self.still(0.0)
    }
}

/// How far under a frame's start, in frames, a moment still counts as that
/// frame: a moment computed as `i / fps` rounds a hair either side of it.
const FRAME_TOLERANCE: f64 = 1e-6;

/// A video's frame index at `t` seconds, at `fps`, wrapped at `length`.
pub fn frame_index(t: f64, fps: f64, length: f64) -> u64 {
    if !(t.is_finite() && fps > 0.0 && length > 0.0) {
        return 0;
    }
    // Wrapped in frames after the tolerance, so a moment a hair under the
    // loop's end is the next loop's first frame.
    (t * fps + FRAME_TOLERANCE).rem_euclid(length * fps).floor() as u64
}

/// Seconds from `t` until the frame changes, at `fps`, wrapped at `length`.
pub fn due_after(t: f64, fps: f64, length: f64) -> f64 {
    if !(t.is_finite() && fps > 0.0 && length > 0.0) {
        return f64::INFINITY;
    }
    let local = t.rem_euclid(length);
    let next = (frame_index(t, fps, length) as f64 + 1.0) / fps;
    (next.min(length) - local).max(0.0)
}

/// A codec shared by every store that plays video.
pub type SharedCodec = Arc<dyn VideoCodec>;

/// The picture an exported prototype carries beside `video`: a PNG of its first
/// frame, which the page's player draws until the browser has decoded a frame,
/// and for good where it cannot. The export names it and the player reads it.
pub fn still_id(video: &mastik_core::ImageId) -> mastik_core::ImageId {
    mastik_core::ImageId(format!("{}-still", video.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Frames count from zero at the rate and wrap at the length; the next
    /// change is the next frame's start, or the loop's end.
    #[test]
    fn frames_follow_the_rate_and_wrap() {
        assert_eq!(frame_index(0.0, 30.0, 2.0), 0);
        assert_eq!(frame_index(0.5, 30.0, 2.0), 15);
        assert_eq!(frame_index(2.5, 30.0, 2.0), 15, "wrapped");
        assert!((due_after(0.5, 30.0, 2.0) - 1.0 / 30.0).abs() < 1e-9);
        assert!(
            (due_after(1.99, 30.0, 2.0) - 0.01).abs() < 1e-9,
            "the loop's end"
        );
    }

    /// A moment computed as a take computes it, frame `i` at `i * (1000 / 30)`
    /// ms, finds frame `i` however the float rounds, across the wrap of a 5 s
    /// loop, and the next change is never behind it.
    ///
    /// flip: `frame_index` flooring with no tolerance → fails at the first
    /// frame whose moment lands a hair under its start.
    #[test]
    fn a_frames_own_moment_finds_that_frame() {
        for i in 0..600u64 {
            let t = i as f64 * (1000.0 / 30.0) / 1000.0;
            assert_eq!(frame_index(t, 30.0, 5.0), i % 150, "frame {i}");
            let due = due_after(t, 30.0, 5.0);
            assert!(due > 1.0 / 31.0 && due <= 1.0 / 30.0 + 1e-9, "{i}: {due}");
        }
    }
}
