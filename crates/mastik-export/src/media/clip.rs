//! A video clip for a picture fill: a muted, looping H.264 MP4. [`prepare`]
//! brings an imported file within [`Preset::DESIGN`], re-encoding it only when
//! it is outside; [`Clip`] decodes one for playback a frame at a time, holding
//! one picture rather than the whole clip.
//!
//! Decoding goes through the same OpenH264 build the prototype video writer
//! encodes with; the container is read by the `mp4` crate. Audio is ignored.

use mp4::Mp4Reader;
use openh264::decoder::{DecodeOptions, DecodedYUV, Decoder, DecoderConfig, Flush};
use openh264::encoder::{BitRate, EncoderConfig, FrameRate, RateControlMode, UsageType};
use openh264::formats::{RgbaSliceU8, YUVBuffer, YUVSource};
use std::borrow::Cow;
use std::io::Cursor;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// The largest source file taken, in bytes.
pub const MAX_SOURCE_BYTES: u64 = 1 << 30;
/// The longest clip taken, in seconds.
pub const MAX_SECONDS: f64 = 30.0;

/// A moving picture's frame count and length in seconds, read without
/// decoding its pixels: a GIF's frame headers, by the canvas's own answer to
/// whether it moves (`images::gif_timing`), or a video's index. `None` for a
/// still.
pub fn timing(bytes: &[u8], format: mastik_core::ImageFormat) -> Option<(usize, f64)> {
    if format.is_video() {
        let p = probe(bytes).ok()?;
        return Some((p.frames, p.duration_s));
    }
    if format != mastik_core::ImageFormat::Gif {
        return None;
    }
    mastik_render::images::gif_timing(bytes)
}

/// An MP4 of one solid colour per frame (`colours`, RGB), `size` pixels at
/// `fps`, an IDR every second: a clip made without a camera, for a test
/// outside this crate. `None` when the encoder refuses the size.
pub fn solid(size: (u32, u32), fps: u32, colours: &[[u8; 3]]) -> Option<Vec<u8>> {
    let config = EncoderConfig::new()
        .usage_type(UsageType::CameraVideoRealTime)
        .rate_control_mode(RateControlMode::Bitrate)
        .max_frame_rate(FrameRate::from_hz(fps as f32))
        .skip_frames(false)
        .bitrate(BitRate::from_bps(500_000));
    let mut w = crate::media::h264::Writer::new(size, config).ok()?;
    let (sw, sh) = w.size();
    for (i, [r, g, b]) in colours.iter().enumerate() {
        let rgba = [*r, *g, *b, 255].repeat((sw * sh) as usize);
        let rgba = RgbaSliceU8::new(&rgba, (sw as usize, sh as usize));
        let key = i % fps.max(1) as usize == 0;
        w.push(&YUVBuffer::from_rgb_source(rgba), i as u64, key)
            .ok()?;
    }
    let out = w.finish(Cursor::new(Vec::new()), fps, colours.len() as u64);
    Some(out.ok()?.into_inner())
}

/// What a prepared clip keeps to, and what a source must already keep to for
/// its own bytes to be used.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Preset {
    /// The longest side in pixels; a larger source is scaled down to it.
    pub max_side: u32,
    /// The most frames a second; a faster source loses frames, never gains.
    pub max_fps: u32,
    /// The bit rate a re-encoded 1920 × 1080 clip is coded at; a smaller one
    /// is given its share by area.
    pub bitrate: u32,
    /// The highest bit rate a source keeps without a re-encode.
    pub max_bitrate: u64,
    /// Seconds between IDR pictures in a re-encoded clip.
    pub key_interval: f64,
    /// The longest a source runs between sync samples and is still kept.
    pub max_key_gap: f64,
    /// The largest source taken, in bytes.
    pub max_bytes: u64,
    /// The longest source taken, in seconds.
    pub max_seconds: f64,
}

impl Preset {
    /// A picture fill's clip: 1080p at 30 fps around 3.5 Mbps. One IDR a
    /// second keeps a seek or the loop's wrap in a re-encoded clip to at most
    /// a second of decoding; a kept source may run two between sync samples.
    pub const DESIGN: Preset = Preset {
        max_side: 1920,
        max_fps: 30,
        bitrate: 3_500_000,
        max_bitrate: 8_000_000,
        key_interval: 1.0,
        max_key_gap: 2.0,
        max_bytes: MAX_SOURCE_BYTES,
        max_seconds: MAX_SECONDS,
    };
}

/// Why a clip was not taken.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum ClipError {
    #[error("the file is not an H.264 MP4")]
    NotH264Mp4,
    #[error("the file is too large ({bytes} bytes)")]
    TooLarge { bytes: u64 },
    #[error("the clip is too long ({seconds:.1} s)")]
    TooLong { seconds: f64 },
    #[error("the video does not decode: {0}")]
    Decode(String),
    #[error("stopped")]
    Cancelled,
}

/// What a source holds, read from its container without decoding it.
#[derive(Clone, Debug, PartialEq)]
pub struct Probe {
    /// The video track's size as it shows, its header's turn applied.
    pub width: u32,
    pub height: u32,
    /// Frames over duration.
    pub fps: f64,
    pub frames: usize,
    pub duration_s: f64,
    /// Whether the file has an audio track, which a clip never keeps.
    pub audio: bool,
    /// The video track's bits a second.
    pub bitrate: u64,
    /// Whether frames are stored out of display order (B-frames).
    pub reordered: bool,
    /// The longest run between sync samples, in seconds.
    pub key_gap: f64,
}

/// A clip ready to be stored: an H.264 MP4 within the preset.
#[derive(Clone, PartialEq)]
pub struct Prepared {
    pub bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub frames: usize,
    pub duration_s: f64,
    /// False when `bytes` are the source's own.
    pub reencoded: bool,
}

/// The bytes by their length: a clip's run to megabytes.
impl std::fmt::Debug for Prepared {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Prepared")
            .field("bytes", &self.bytes.len())
            .field("width", &self.width)
            .field("height", &self.height)
            .field("fps", &self.fps)
            .field("frames", &self.frames)
            .field("duration_s", &self.duration_s)
            .field("reencoded", &self.reencoded)
            .finish()
    }
}

/// [`Preset::probe`] under [`Preset::DESIGN`].
pub fn probe(bytes: &[u8]) -> Result<Probe, ClipError> {
    Preset::DESIGN.probe(bytes)
}

/// [`Preset::prepare`] under [`Preset::DESIGN`].
pub fn prepare(
    bytes: &[u8],
    progress: &dyn Fn(f32),
    cancel: &AtomicBool,
) -> Result<Prepared, ClipError> {
    Preset::DESIGN.prepare(bytes, progress, cancel)
}

/// The fastest a player is paced to ask a clip for frames, a second.
pub const MAX_PACE: f64 = 60.0;

/// When frame `n`, in display order, starts in the clip in `bytes`, in
/// seconds: the moment a poster showing that frame is written at, its frames
/// being spaced as the source spaced them. `None` past the last frame or for
/// bytes that are no clip.
pub fn frame_start(bytes: &[u8], n: usize) -> Option<f64> {
    let index = Source::read(bytes, f64::INFINITY).ok()?;
    let t = *index.times.get(n)?;
    Some(t as f64 / f64::from(index.timescale))
}

/// The frame `seconds` into the clip in `bytes`, wrapped at its duration.
pub fn poster(bytes: &[u8], seconds: f64) -> Result<image::RgbaImage, ClipError> {
    let mut clip = Clip::open(bytes)?;
    let (w, h) = (clip.width(), clip.height());
    let rgba = clip.frame_at(seconds)?.to_vec();
    image::RgbaImage::from_raw(w, h, rgba).ok_or_else(|| ClipError::Decode("frame size".into()))
}

impl Preset {
    /// What `bytes` hold, refused when they are past this preset's size or
    /// length or are not an H.264 MP4.
    pub fn probe(&self, bytes: &[u8]) -> Result<Probe, ClipError> {
        self.read(bytes).map(|index| index.probe())
    }

    /// `bytes` indexed, refused as [`Preset::probe`] refuses them.
    fn read(&self, bytes: &[u8]) -> Result<Index, ClipError> {
        let len = bytes.len() as u64;
        if len > self.max_bytes {
            return Err(ClipError::TooLarge { bytes: len });
        }
        let index = Source::read(bytes, self.max_seconds)?;
        let seconds = index.duration_s();
        if seconds > self.max_seconds + 1e-6 {
            return Err(ClipError::TooLong { seconds });
        }
        Ok(index)
    }

    /// `bytes` as a clip within this preset: the source's own bytes when it
    /// already keeps to it and decodes whole, otherwise decoded and encoded
    /// again. `progress` hears 0 to 1 as frames decode; `cancel` is polled at
    /// every sample.
    pub fn prepare(
        &self,
        bytes: &[u8],
        progress: &dyn Fn(f32),
        cancel: &AtomicBool,
    ) -> Result<Prepared, ClipError> {
        let index = self.read(bytes)?;
        let probe = index.probe();
        let n = index.samples.len();
        // Where a keep pass that fell through left the bar: a second pass runs
        // on from there, so progress never runs back.
        let reached = std::cell::Cell::new(0.0f32);
        let report = |i: usize| {
            let from = reached.get();
            progress(from + (1.0 - from) * (i as f32 / n.max(1) as f32));
        };
        if self.keeps(&probe, &index) {
            // Decoded whole first, so a clip that plays is all that is kept. Its
            // first frame's size decides at once whether it can be.
            let mut size = None;
            let mut frames = 0;
            let mut fits = true;
            let mut stream = Stream::new(&index, 0)?;
            stream.run(bytes, &index, Some(cancel), &mut |yuv, _| {
                let dims = yuv.dimensions();
                if *size.get_or_insert(dims) != dims {
                    return Err(ClipError::Decode("the frame size changes".into()));
                }
                let (w, h) = (dims.0 as u32, dims.1 as u32);
                fits = w % 2 == 0 && h % 2 == 0 && w.max(h) <= self.max_side;
                frames += 1;
                progress(frames as f32 / n.max(1) as f32);
                Ok(fits)
            })?;
            let (w, h) = size.ok_or_else(|| ClipError::Decode("no frames".into()))?;
            let (w, h) = (w as u32, h as u32);
            reached.set(match fits {
                true => frames as f32 / n.max(1) as f32,
                false => 0.0,
            });
            if frames == n && fits {
                progress(1.0);
                return Ok(Prepared {
                    bytes: bytes.to_vec(),
                    width: w,
                    height: h,
                    fps: probe.fps,
                    frames,
                    duration_s: probe.duration_s,
                    reencoded: false,
                });
            }
        }
        self.reencode(bytes, &index, &report, cancel)
            .inspect(|_| progress(1.0))
    }

    /// Whether a source of `probe` keeps to this preset as it is: no audio,
    /// no turn, square pixels, frames in display order, small enough, no
    /// faster than `max_fps`, a sync sample first and at least every
    /// `max_key_gap`, and no more bits a second than `max_bitrate`.
    fn keeps(&self, probe: &Probe, index: &Index) -> bool {
        let slots = index.kept(self.max_fps);
        !probe.audio
            && index.turns == 0
            && index.square()
            && !probe.reordered
            && probe.width.max(probe.height) <= self.max_side
            && slots.iter().all(|k| *k)
            && index.samples.first().is_some_and(|s| s.1)
            && probe.key_gap <= self.max_key_gap + 1e-6
            && probe.bitrate <= self.max_bitrate
    }

    /// Every kept frame of the source decoded, turned upright, resampled to
    /// square pixels, scaled to fit `max_side` and encoded again at the
    /// source's own times.
    fn reencode(
        &self,
        file: &[u8],
        index: &Index,
        report: &dyn Fn(usize),
        cancel: &AtomicBool,
    ) -> Result<Prepared, ClipError> {
        let keep = index.kept(self.max_fps);
        let probe = index.probe();
        let fps = probe.fps.min(f64::from(self.max_fps)).max(1.0);
        let ticks_per_key = (self.key_interval * f64::from(index.timescale)).max(1.0);
        let mut writer: Option<crate::media::h264::Writer> = None;
        let mut last_key = None;
        let mut rgba = Vec::new();
        let mut done = 0;
        let mut stream = Stream::new(index, 0)?;
        stream.run(file, index, Some(cancel), &mut |yuv, p| {
            done += 1;
            report(done);
            if !keep.get(p).copied().unwrap_or(false) {
                return Ok(true);
            }
            let dims = yuv.dimensions();
            let coded = (dims.0 as u32, dims.1 as u32);
            let upright = turned(coded, index.turns);
            let source = turned(index.shown(coded), index.turns);
            let out = match &mut writer {
                Some(w) => w,
                None => {
                    let target = fit_side(source, self.max_side);
                    writer.insert(
                        crate::media::h264::Writer::new(target, self.encoder(target, fps))
                            .map_err(ClipError::Decode)?,
                    )
                }
            };
            let start = index.times[p];
            let window = (start as f64 / ticks_per_key) as u64;
            let key = last_key != Some(window);
            last_key = Some(window);
            let pushed = match upright == out.size() && index.turns == 0 {
                true => out.push(yuv, start, key),
                false => {
                    rgba.resize(dims.0 * dims.1 * 4, 0);
                    yuv.write_rgba8(&mut rgba);
                    let turned = turn(&rgba, dims, index.turns);
                    let from = (upright.0 as usize, upright.1 as usize);
                    let scaled = match upright == out.size() {
                        true => turned,
                        false => Cow::Owned(resize(&turned, from, out.size())),
                    };
                    let size = (out.size().0 as usize, out.size().1 as usize);
                    out.push(
                        &YUVBuffer::from_rgb_source(RgbaSliceU8::new(&scaled, size)),
                        start,
                        key,
                    )
                }
            };
            pushed.map_err(ClipError::Decode)?;
            Ok(true)
        })?;
        // Each picture takes the next display slot's time, so one the decoder
        // never gave would stamp every later frame a slot early.
        if done != index.samples.len() {
            return Err(ClipError::Decode(format!(
                "{done} of {} frames decoded",
                index.samples.len()
            )));
        }
        let writer = writer.ok_or_else(|| ClipError::Decode("no frames".into()))?;
        let (width, height) = writer.size();
        let frames = writer.frames();
        let bytes = writer
            .finish(Cursor::new(Vec::new()), index.timescale, index.end)
            .map_err(ClipError::Decode)?
            .into_inner();
        Ok(Prepared {
            bytes,
            width,
            height,
            fps: frames as f64 / probe.duration_s.max(f64::EPSILON),
            frames,
            duration_s: probe.duration_s,
            reencoded: true,
        })
    }

    /// The encoder for a clip of `size` at `fps`: camera content (OpenH264
    /// refuses its non-real-time camera mode), the bit rate held, no frame
    /// skipped.
    fn encoder(&self, size: (u32, u32), fps: f64) -> EncoderConfig {
        let area = f64::from(size.0) * f64::from(size.1) / (1920.0 * 1080.0);
        let rate = (f64::from(self.bitrate) * area.min(1.0)).max(300_000.0);
        EncoderConfig::new()
            .usage_type(UsageType::CameraVideoRealTime)
            .rate_control_mode(RateControlMode::Bitrate)
            .max_frame_rate(FrameRate::from_hz(fps as f32))
            .skip_frames(false)
            .bitrate(BitRate::from_bps(rate as u32))
    }
}

/// `size` scaled down so its longer side is at most `max_side`, both sides
/// rounded to even and at least 2.
fn fit_side(size: (u32, u32), max_side: u32) -> (u32, u32) {
    let s = (f64::from(max_side) / f64::from(size.0.max(size.1))).min(1.0);
    let even = |v: u32| ((((f64::from(v) * s) / 2.0).round() as u32) * 2).max(2);
    (even(size.0), even(size.1))
}

/// `size` after `turns` clockwise quarter turns.
fn turned(size: (u32, u32), turns: u8) -> (u32, u32) {
    match turns % 2 {
        0 => size,
        _ => (size.1, size.0),
    }
}

/// `rgba` of `dims` pixels turned `turns` clockwise quarter turns.
fn turn(rgba: &[u8], dims: (usize, usize), turns: u8) -> Cow<'_, [u8]> {
    let image = || image::RgbaImage::from_raw(dims.0 as u32, dims.1 as u32, rgba.to_vec());
    let turned = match turns % 4 {
        1 => image().map(|i| image::imageops::rotate90(&i)),
        2 => image().map(|i| image::imageops::rotate180(&i)),
        3 => image().map(|i| image::imageops::rotate270(&i)),
        _ => None,
    };
    turned.map_or(Cow::Borrowed(rgba), |i| Cow::Owned(i.into_raw()))
}

/// The clockwise quarter turns a track header's matrix shows its frames at,
/// read from the signs of its rotation terms `a b c d`; a matrix that is no
/// quarter turn (a mirror, a shear) is played as stored.
fn quarter_turns((a, b, c, d): (i32, i32, i32, i32)) -> u8 {
    match (a.signum(), b.signum(), c.signum(), d.signum()) {
        (0, 1, -1, 0) => 1,
        (-1, 0, 0, -1) => 2,
        (0, -1, 1, 0) => 3,
        _ => 0,
    }
}

/// `rgba` of `from` pixels resampled to `to`, a triangle filter widened as it
/// shrinks so a large downscale averages rather than skips.
fn resize(rgba: &[u8], from: (usize, usize), to: (u32, u32)) -> Vec<u8> {
    let Some(img) = image::RgbaImage::from_raw(from.0 as u32, from.1 as u32, rgba.to_vec()) else {
        return vec![0; (to.0 * to.1 * 4) as usize];
    };
    image::imageops::resize(&img, to.0, to.1, image::imageops::FilterType::Triangle).into_raw()
}

/// A clip being played: its container, its index, the decoder where it has
/// got to, and the last picture it showed.
pub struct Clip {
    bytes: Arc<[u8]>,
    index: Index,
    stream: Option<Stream>,
    shown: Option<usize>,
    size: (u32, u32),
    rgba: Vec<u8>,
}

impl Clip {
    /// The clip in `bytes`, its first frame decoded to learn its size.
    pub fn open(bytes: impl Into<Arc<[u8]>>) -> Result<Clip, ClipError> {
        let bytes: Arc<[u8]> = bytes.into();
        let index = Source::read(&bytes, f64::INFINITY)?;
        let mut clip = Clip {
            bytes,
            index,
            stream: None,
            shown: None,
            size: (0, 0),
            rgba: Vec::new(),
        };
        clip.show(0)?;
        Ok(clip)
    }

    pub fn width(&self) -> u32 {
        self.size.0
    }

    pub fn height(&self) -> u32 {
        self.size.1
    }

    /// Frames over duration.
    pub fn fps(&self) -> f64 {
        self.index.probe().fps
    }

    /// The rate a player asks for frames at so it misses none: frames a
    /// second at the shortest time any frame shows, never under [`Clip::fps`]
    /// and at most [`MAX_PACE`] past it. A variable-rate clip's bursts need
    /// more than its mean.
    pub fn pace(&self) -> f64 {
        let fps = self.fps();
        let fastest = f64::from(self.index.timescale) / self.index.gap.max(1) as f64;
        fastest.min(MAX_PACE).max(fps)
    }

    /// Which frame, in display order, [`Clip::frame_at`] shows at `seconds`.
    pub fn frame_of(&self, seconds: f64) -> usize {
        self.index.at(seconds)
    }

    pub fn frames(&self) -> usize {
        self.index.samples.len()
    }

    pub fn duration_s(&self) -> f64 {
        self.index.duration_s()
    }

    /// The frame showing `seconds` in, wrapped at the duration, as RGBA8 of
    /// `width × height × 4` bytes. Playing forward decodes on from the last
    /// frame; a step back, the wrap, or a jump past the next sync sample
    /// starts again from the sync sample before the frame.
    pub fn frame_at(&mut self, seconds: f64) -> Result<&[u8], ClipError> {
        let p = self.index.at(seconds);
        self.show(p)?;
        Ok(&self.rgba)
    }

    /// Decode up to the frame `p`th in display order and keep its picture.
    fn show(&mut self, p: usize) -> Result<(), ClipError> {
        if self.shown == Some(p) {
            return Ok(());
        }
        let gop = self.index.sync_before(p);
        let restart = match &self.stream {
            None => true,
            Some(s) => p < s.out || gop > s.next,
        };
        if restart {
            self.stream = Some(Stream::new(&self.index, gop)?);
        }
        let Some(stream) = self.stream.as_mut() else {
            return Ok(());
        };
        let (size, rgba, shown) = (&mut self.size, &mut self.rgba, &mut self.shown);
        let turns = self.index.turns;
        stream.run(&self.bytes, &self.index, None, &mut |yuv, at| {
            if at < p {
                return Ok(true);
            }
            let (w, h) = yuv.dimensions();
            // Shown turned as the track header says, so a source not yet
            // prepared (its placeholder) stands as it will land.
            let dims = turned((w as u32, h as u32), turns);
            if rgba.is_empty() {
                *size = dims;
            }
            if *size != dims {
                return Err(ClipError::Decode("the frame size changes".into()));
            }
            rgba.resize(w * h * 4, 0);
            yuv.write_rgba8(rgba);
            if let Cow::Owned(upright) = turn(rgba, (w, h), turns) {
                *rgba = upright;
            }
            *shown = Some(at);
            Ok(false)
        })?;
        match self.shown == Some(p) {
            true => Ok(()),
            false => Err(ClipError::Decode(format!("frame {p} never decoded"))),
        }
    }
}

/// The container read and indexed, behind a guard: the `mp4` crate can panic
/// on a malformed file, and an import must refuse one rather than crash.
struct Source;

impl Source {
    /// The index of `file`, refused as too long once its time table passes
    /// `max_seconds`, before a sample is laid out.
    fn read(file: &[u8], max_seconds: f64) -> Result<Index, ClipError> {
        let size = file.len() as u64;
        // An allocation failure aborts, which the guard below cannot catch.
        if !boxes_nest(file, false) {
            return Err(ClipError::NotH264Mp4);
        }
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let reader = Mp4Reader::read_header(Cursor::new(file), size)
                .map_err(|_| ClipError::NotH264Mp4)?;
            Index::read(&reader, file, max_seconds)
        }))
        .unwrap_or(Err(ClipError::NotH264Mp4))
    }
}

/// The most samples a video track is indexed for: a thousand a second for
/// [`MAX_SECONDS`]. The bound comes before any allocation sized by the file's
/// own count, which a crafted `stsz` can set to four billion.
const MAX_SAMPLES: u64 = 1000 * MAX_SECONDS as u64;

/// A video track's samples: where each sits in time and which are sync
/// samples, and what the decoder needs before the first.
struct Index {
    timescale: u32,
    /// Bytes in each NAL unit's length prefix.
    length_size: usize,
    /// The sample entry's SPS and PPS in Annex B, or empty when they travel
    /// in the stream (`avc3`).
    params: Vec<u8>,
    /// Per sample in decode order: its display time in ticks from the first
    /// frame, and whether it is a sync sample.
    samples: Vec<(u64, bool)>,
    /// Per sample in decode order: its byte range in the file, inside it.
    spans: Vec<std::ops::Range<usize>>,
    /// Each sample's place in display order.
    rank: Vec<usize>,
    /// The display times in display order.
    times: Vec<u64>,
    /// The sync samples, in decode order.
    syncs: Vec<usize>,
    /// The end of the last frame in ticks.
    end: u64,
    /// The shortest time any frame shows, in ticks.
    gap: u64,
    /// The size the track header gives, before `turns`.
    header_size: (u32, u32),
    /// Clockwise quarter turns the track header's matrix shows the frames at:
    /// a phone's portrait clip is stored landscape and turned once.
    turns: u8,
    /// The sample entry's pixel aspect, horizontal to vertical spacing:
    /// `(1, 1)` for square pixels or no `pasp`.
    aspect: (u32, u32),
    audio: bool,
    sample_bytes: u64,
}

impl Index {
    /// The video track's index, laid out from the sample tables alone: no
    /// payload is read, every sample's bytes must lie inside `file`, and the
    /// count is bounded by [`MAX_SAMPLES`] and the time table by
    /// `max_seconds` before anything is sized by them.
    fn read<R>(reader: &Mp4Reader<R>, file: &[u8], max_seconds: f64) -> Result<Index, ClipError> {
        // The crate places every sample of a fragment at one offset, so a
        // fragmented file would decode the wrong bytes.
        if !reader.moofs.is_empty() {
            return Err(ClipError::NotH264Mp4);
        }
        let entries = sample_entries(file);
        let audio = (reader.moov.traks.iter()).any(|t| &t.mdia.hdlr.handler_type.value == b"soun");
        let (trak, entry) = reader
            .moov
            .traks
            .iter()
            .zip(&entries)
            .find_map(|(t, e)| {
                (&t.mdia.hdlr.handler_type.value == b"vide" && matches!(&e.kind, b"avc1" | b"avc3"))
                    .then_some((t, e))
            })
            .ok_or(ClipError::NotH264Mp4)?;
        let avcc = entry.avcc;
        let timescale = trak.mdia.mdhd.timescale;
        let header_size = (
            u32::from(trak.tkhd.width.value()),
            u32::from(trak.tkhd.height.value()),
        );
        let m = &trak.tkhd.matrix;
        let turns = quarter_turns((m.a, m.b, m.c, m.d));
        if timescale == 0 {
            return Err(ClipError::NotH264Mp4);
        }
        let (length_size, params) = match avcc {
            Some(c) => avc_config(c).ok_or(ClipError::NotH264Mp4)?,
            None => (4, Vec::new()),
        };
        let stbl = &trak.mdia.minf.stbl;
        let count = stbl.stsz.sample_count as usize;
        if count == 0 {
            return Err(ClipError::Decode("no frames".into()));
        }
        let mut left = count as u64;
        let mut listed = 0u64;
        for e in &stbl.stts.entries {
            let n = u64::from(e.sample_count).min(left);
            listed = listed.saturating_add(n * u64::from(e.sample_delta));
            left -= n;
        }
        let seconds = listed as f64 / f64::from(timescale);
        if seconds > max_seconds + 1.0 {
            return Err(ClipError::TooLong { seconds });
        }
        if count as u64 > MAX_SAMPLES {
            return Err(ClipError::Decode(format!("{count} frames")));
        }
        let chunks: Vec<u64> = match (&stbl.stco, &stbl.co64) {
            (Some(c), _) => c.entries.iter().map(|&o| u64::from(o)).collect(),
            (None, Some(c)) => c.entries.clone(),
            (None, None) => return Err(ClipError::NotH264Mp4),
        };
        let runs: Vec<(u32, u32)> = (stbl.stsc.entries.iter())
            .map(|e| (e.first_chunk, e.samples_per_chunk))
            .collect();
        let stsz = &stbl.stsz;
        let size = |i: usize| match stsz.sample_size {
            0 => stsz.sample_sizes.get(i).copied(),
            s => Some(s),
        };
        let spans = sample_spans(&chunks, &runs, &size, count, file.len())?;
        // Samples never share bytes. A table pointing many samples at one
        // run would feed that run to the decoder over and over, past any
        // bound the file's size sets.
        let mut starts: Vec<&std::ops::Range<usize>> = spans.iter().collect();
        starts.sort_unstable_by_key(|s| s.start);
        if starts.windows(2).any(|w| w[1].start < w[0].end) {
            return Err(ClipError::Decode("samples overlap".into()));
        }
        let sample_bytes = spans.iter().map(|s| s.len() as u64).sum();
        let deltas: Vec<(u32, u32)> = (stbl.stts.entries.iter())
            .map(|e| (e.sample_count, e.sample_delta))
            .collect();
        let offsets: Vec<(u32, i32)> = (stbl.ctts.iter().flat_map(|c| &c.entries))
            .map(|e| (e.sample_count, e.sample_offset))
            .collect();
        let times = sample_times(&deltas, &offsets, count)?;
        let syncs = stbl.stss.as_ref().map(|s| &s.entries);
        let raw: Vec<(i64, u64, bool)> = (times.into_iter().enumerate())
            .map(|(i, (pts, duration))| {
                let id = i as u32 + 1;
                (
                    pts,
                    duration,
                    syncs.is_none_or(|s| s.binary_search(&id).is_ok()),
                )
            })
            .collect();
        let Order {
            samples,
            rank,
            times,
            end,
        } = display_order(&raw);
        let syncs = (0..samples.len()).filter(|&i| samples[i].1).collect();
        Ok(Index {
            gap: shortest_gap(&times, end),
            timescale,
            length_size,
            params,
            samples,
            spans,
            rank,
            times,
            syncs,
            end,
            header_size,
            turns,
            aspect: entry.aspect,
            audio,
            sample_bytes,
        })
    }

    /// Whether the frames' pixels are square, so their decoded size is the
    /// size they show at.
    fn square(&self) -> bool {
        self.aspect.0 == self.aspect.1
    }

    /// A decoded frame's `size` as it shows, its pixel aspect applied to the
    /// width.
    fn shown(&self, size: (u32, u32)) -> (u32, u32) {
        let (h, v) = (u64::from(self.aspect.0), u64::from(self.aspect.1));
        let w = (u64::from(size.0) * h + v / 2) / v;
        (u32::try_from(w).unwrap_or(u32::MAX).max(1), size.1)
    }

    fn duration_s(&self) -> f64 {
        self.end as f64 / f64::from(self.timescale)
    }

    fn probe(&self) -> Probe {
        let duration_s = self.duration_s();
        let frames = self.samples.len();
        let mut key_gap = 0.0f64;
        let mut at = 0;
        for &s in &self.syncs {
            let t = self.samples[s].0;
            key_gap = key_gap.max(t.saturating_sub(at) as f64);
            at = t;
        }
        key_gap = key_gap.max(self.end.saturating_sub(at) as f64) / f64::from(self.timescale);
        let (width, height) = turned(self.header_size, self.turns);
        Probe {
            width,
            height,
            fps: frames as f64 / duration_s,
            frames,
            duration_s,
            audio: self.audio,
            bitrate: (self.sample_bytes as f64 * 8.0 / duration_s) as u64,
            reordered: self.rank.iter().enumerate().any(|(i, r)| i != *r),
            key_gap,
        }
    }

    /// Which frames, in display order, a clip at `fps` keeps: the first in
    /// each `1 / fps` slot of time, so a faster source loses the rest. A frame
    /// counts in the slot nearest it (a half rounding down), so a variable-rate
    /// source's timestamps jittering a hair early do not lose a frame.
    fn kept(&self, fps: u32) -> Vec<bool> {
        let mut last = None;
        let scale = u128::from(self.timescale);
        self.times
            .iter()
            .map(|&t| {
                let slot = (2 * u128::from(t) * u128::from(fps) + scale - 1) / (2 * scale);
                let keep = last.is_none_or(|l| slot > l);
                if keep {
                    last = Some(slot);
                }
                keep
            })
            .collect()
    }

    /// The frame, in display order, showing `seconds` in, wrapped at the
    /// duration.
    fn at(&self, seconds: f64) -> usize {
        // A frame shows from a quarter of the shortest gap before its start,
        // so a moment on an even grid finds a frame stamped a little late of
        // it, while a frame's own start still finds that frame; a thousandth
        // of a tick more for a start that rounds a hair under. Wrapped in
        // ticks after it, so a hair under the end is the first.
        let lead = (self.gap / 4) as f64 + 1e-3;
        let tick = match seconds.is_finite() {
            true => (seconds * f64::from(self.timescale) + lead).rem_euclid(self.end as f64),
            false => 0.0,
        } as u64;
        self.times.partition_point(|&x| x <= tick).saturating_sub(1)
    }

    /// The last sync sample, in decode order, at or before the frame `p`th in
    /// display order; the first sample when none is.
    fn sync_before(&self, p: usize) -> usize {
        let i = self.syncs.partition_point(|&s| self.rank[s] <= p);
        match i {
            0 => 0,
            i => self.syncs[i - 1],
        }
    }

    /// Sample `i` (decode order) in Annex B, the parameter sets before a sync
    /// sample so decoding can start there.
    fn annex_b(&self, file: &[u8], i: usize, out: &mut Vec<u8>) -> Result<(), ClipError> {
        let bad = |m: &str| ClipError::Decode(format!("sample {}: {m}", i + 1));
        let bytes = (self.spans.get(i).cloned())
            .and_then(|s| file.get(s))
            .ok_or_else(|| bad("missing"))?;
        out.clear();
        if self.samples[i].1 {
            out.extend_from_slice(&self.params);
        }
        let mut rest = bytes;
        while !rest.is_empty() {
            let (len, body) = rest
                .split_at_checked(self.length_size)
                .ok_or_else(|| bad("a cut length"))?;
            let n = len.iter().fold(0usize, |n, b| n << 8 | usize::from(*b));
            let (nal, next) = body.split_at_checked(n).ok_or_else(|| bad("a cut unit"))?;
            out.extend_from_slice(&[0, 0, 0, 1]);
            out.extend_from_slice(nal);
            rest = next;
        }
        Ok(())
    }
}

/// A decoder fed from one sync sample on: the next sample to feed, and the
/// display-order place of the next picture it gives out.
struct Stream {
    decoder: Decoder,
    next: usize,
    out: usize,
    /// Samples fed since the start, which a test reads to see a seek skip.
    fed: usize,
}

impl Stream {
    /// A fresh decoder to start at sample `from` (decode order), a sync
    /// sample.
    fn new(index: &Index, from: usize) -> Result<Stream, ClipError> {
        // Without a flush after each packet, a stream with B-frames gives its
        // pictures out in display order.
        let config = DecoderConfig::new().flush_after_decode(Flush::NoFlush);
        let decoder = Decoder::with_api_config(openh264::OpenH264API::from_source(), config)
            .map_err(|e| ClipError::Decode(e.to_string()))?;
        Ok(Stream {
            decoder,
            next: from,
            out: index.rank.get(from).copied().unwrap_or(0),
            fed: 0,
        })
    }

    /// Feed samples on, handing each picture and its place in display order
    /// to `each` until it answers `false`, then the last pictures held once
    /// the samples run out. `cancel` is polled at every sample, since a
    /// stream may run long before it gives a picture.
    fn run(
        &mut self,
        file: &[u8],
        index: &Index,
        cancel: Option<&AtomicBool>,
        each: &mut dyn FnMut(&DecodedYUV<'_>, usize) -> Result<bool, ClipError>,
    ) -> Result<(), ClipError> {
        let decode = |e: openh264::Error| ClipError::Decode(e.to_string());
        let mut packet = Vec::new();
        while self.next < index.samples.len() {
            if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                return Err(ClipError::Cancelled);
            }
            index.annex_b(file, self.next, &mut packet)?;
            self.next += 1;
            self.fed += 1;
            if let Some(yuv) = self.decoder.decode(&packet).map_err(decode)? {
                let at = self.out;
                self.out += 1;
                if !each(&yuv, at)? {
                    return Ok(());
                }
            }
        }
        // An empty packet ends the stream; each one then gives out a picture
        // still held for reordering, until none is left.
        let flush = DecodeOptions::new().flush_after_decode(Flush::Flush);
        while self.out < index.samples.len() {
            let Ok(Some(yuv)) = self.decoder.decode_with_options(&[], flush.clone()) else {
                break;
            };
            let at = self.out;
            self.out += 1;
            if !each(&yuv, at)? {
                return Ok(());
            }
        }
        Ok(())
    }
}

/// The shortest time a frame shows, in ticks, from the display `times` and
/// the clip's `end`: frames sharing a time count as one.
fn shortest_gap(times: &[u64], end: u64) -> u64 {
    let last = times.last().map(|&t| end.saturating_sub(t));
    (times.windows(2).map(|w| w[1] - w[0]))
        .chain(last)
        .filter(|&g| g > 0)
        .min()
        .unwrap_or(end)
}

/// Each sample's byte range in decode order, from the chunk offsets, the
/// sample-to-chunk `runs` (first chunk, samples a chunk) and each sample's
/// `size`, refused when one passes `len`.
fn sample_spans(
    chunks: &[u64],
    runs: &[(u32, u32)],
    size: &dyn Fn(usize) -> Option<u32>,
    count: usize,
    len: usize,
) -> Result<Vec<std::ops::Range<usize>>, ClipError> {
    let mut spans = Vec::with_capacity(count);
    for (k, &(first, per_chunk)) in runs.iter().enumerate() {
        let last =
            (runs.get(k + 1)).map_or(chunks.len() as u64, |n| u64::from(n.0).saturating_sub(1));
        for chunk in u64::from(first)..=last {
            let Some(&start) = chunk.checked_sub(1).and_then(|c| chunks.get(c as usize)) else {
                break;
            };
            let mut at = start;
            for _ in 0..per_chunk {
                if spans.len() == count {
                    return Ok(spans);
                }
                let i = spans.len();
                let bad = |m: &str| ClipError::Decode(format!("sample {}: {m}", i + 1));
                let n = size(i).ok_or_else(|| bad("no size"))?;
                let end = at.saturating_add(u64::from(n));
                if end > len as u64 {
                    return Err(bad("past the end of the file"));
                }
                spans.push(at as usize..end as usize);
                at = end;
            }
        }
    }
    match spans.len() == count {
        true => Ok(spans),
        false => Err(ClipError::Decode(format!(
            "sample {} missing",
            spans.len() + 1
        ))),
    }
}

/// The samples laid out in display order: [`Index`]'s fields of that name.
struct Order {
    samples: Vec<(u64, bool)>,
    rank: Vec<usize>,
    times: Vec<u64>,
    end: u64,
}

/// `raw`, each sample's presentation time, duration and sync flag in decode
/// order, measured from the earliest frame and ranked by when it shows, a tie
/// kept in decode order.
fn display_order(raw: &[(i64, u64, bool)]) -> Order {
    let first = raw.iter().map(|s| s.0).min().unwrap_or(0);
    let end = raw
        .iter()
        .map(|s| (s.0 - first) as u64 + s.1)
        .max()
        .unwrap_or(0);
    let samples: Vec<(u64, bool)> = raw.iter().map(|s| ((s.0 - first) as u64, s.2)).collect();
    let mut order: Vec<usize> = (0..samples.len()).collect();
    order.sort_by_key(|&i| (samples[i].0, i));
    let mut rank = vec![0; samples.len()];
    for (r, &i) in order.iter().enumerate() {
        rank[i] = r;
    }
    let times: Vec<u64> = order.iter().map(|&i| samples[i].0).collect();
    Order {
        samples,
        rank,
        times,
        end: end.max(1),
    }
}

/// Each sample's presentation time and duration in ticks, decode order: the
/// decode times from the `stts` runs (count, delta), shifted by the `ctts`
/// runs (count, offset).
fn sample_times(
    deltas: &[(u32, u32)],
    offsets: &[(u32, i32)],
    count: usize,
) -> Result<Vec<(i64, u64)>, ClipError> {
    let mut times = Vec::with_capacity(count);
    let mut at = 0u64;
    'runs: for &(n, delta) in deltas {
        for _ in 0..n {
            if times.len() == count {
                break 'runs;
            }
            times.push((at as i64, u64::from(delta)));
            at += u64::from(delta);
        }
    }
    if times.len() < count {
        return Err(ClipError::Decode(format!(
            "sample {} missing",
            times.len() + 1
        )));
    }
    let mut i = 0;
    'offsets: for &(n, offset) in offsets {
        for _ in 0..n {
            let Some(t) = times.get_mut(i) else {
                break 'offsets;
            };
            t.0 += i64::from(offset);
            i += 1;
        }
    }
    Ok(times)
}

/// A track's first sample entry: its type, for an AVC entry the body of its
/// `avcC`, and its pixel aspect from `pasp`.
struct Entry<'a> {
    kind: [u8; 4],
    avcc: Option<&'a [u8]>,
    aspect: (u32, u32),
}

/// Each `trak`'s first sample entry in file order. The `mp4` crate reads only
/// `avc1`'s, so the boxes are walked here for `avc3` too.
fn sample_entries(file: &[u8]) -> Vec<Entry<'_>> {
    fn child<'a>(data: &'a [u8], kind: &[u8; 4]) -> Option<&'a [u8]> {
        boxes(data).find(|b| &b.0 == kind).map(|b| b.1)
    }
    let mut out = Vec::new();
    let Some(moov) = child(file, b"moov") else {
        return out;
    };
    for (kind, trak) in boxes(moov) {
        if &kind != b"trak" {
            continue;
        }
        let entry = child(trak, b"mdia")
            .and_then(|b| child(b, b"minf"))
            .and_then(|b| child(b, b"stbl"))
            .and_then(|b| child(b, b"stsd"))
            .and_then(|b| b.get(8..))
            .and_then(|b| boxes(b).next());
        let Some((kind, body)) = entry else {
            out.push(Entry {
                kind: [0; 4],
                avcc: None,
                aspect: (1, 1),
            });
            continue;
        };
        // A visual sample entry's own fields take 78 bytes before its child
        // boxes.
        let children = body.get(78..).unwrap_or_default();
        let word = |b: &[u8], at: usize| {
            let w: [u8; 4] = b.get(at..at + 4)?.try_into().ok()?;
            Some(u32::from_be_bytes(w))
        };
        let aspect = child(children, b"pasp")
            .and_then(|p| Some((word(p, 0)?, word(p, 4)?)))
            .filter(|&(h, v)| h > 0 && v > 0)
            .unwrap_or((1, 1));
        out.push(Entry {
            kind,
            avcc: child(children, b"avcC"),
            aspect,
        });
    }
    out
}

/// The boxes laid end to end in `data`: each one's type and body.
fn boxes(mut data: &[u8]) -> impl Iterator<Item = ([u8; 4], &[u8])> {
    std::iter::from_fn(move || {
        let size = u32::from_be_bytes(data.get(0..4)?.try_into().ok()?) as u64;
        let kind: [u8; 4] = data.get(4..8)?.try_into().ok()?;
        let (head, size) = match size {
            0 => (8, data.len() as u64),
            1 => (16, u64::from_be_bytes(data.get(8..16)?.try_into().ok()?)),
            s => (8, s),
        };
        let size = usize::try_from(size).ok()?;
        let body = data.get(head..size)?;
        data = &data[size..];
        Some((kind, body))
    })
}

/// Whether every box inside the containers the `mp4` crate descends fits in
/// what its parent has left. The crate sizes a buffer from a child's declared
/// size before reading it and does not check `meta`'s children against
/// `meta`, so a child claiming exabytes would abort the process. `strict`
/// refuses a box that runs past `data`; at the file's own top level a box cut
/// short is read as far as the file goes, so a clip cut in its `mdat` reads as
/// the crate reads it.
fn boxes_nest(mut data: &[u8], strict: bool) -> bool {
    // A QuickTime list may end in a 32-bit zero, too short for a header.
    while data.len() >= 8 {
        let word =
            |at: usize| u32::from_be_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]]);
        let kind: [u8; 4] = [data[4], data[5], data[6], data[7]];
        let (head, size) = match word(0) {
            0 => (8, data.len() as u64),
            1 if data.len() >= 16 => (16, u64::from(word(8)) << 32 | u64::from(word(12))),
            1 => return !strict,
            s => (8, u64::from(s)),
        };
        if size < head as u64 || (strict && size > data.len() as u64) {
            return false;
        }
        let size = size.min(data.len() as u64) as usize;
        let body = &data[head..size];
        let inner = match &kind {
            b"moov" | b"trak" | b"mdia" | b"minf" | b"stbl" | b"udta" | b"edts" | b"dinf"
            | b"mvex" | b"moof" | b"traf" | b"ilst" => Some(body),
            // A full box's version and flags, which some writers leave out of
            // `meta`, whose `hdlr` then follows at once.
            b"meta" => Some(match body.get(4..8) {
                Some(b"hdlr") => body,
                _ => body.get(4..).unwrap_or_default(),
            }),
            b"dref" => Some(body.get(8..).unwrap_or_default()),
            _ => None,
        };
        if inner.is_some_and(|inner| !boxes_nest(inner, true)) {
            return false;
        }
        data = &data[size..];
    }
    true
}

/// An `avcC` body's NAL length size and its SPS and PPS in Annex B.
fn avc_config(c: &[u8]) -> Option<(usize, Vec<u8>)> {
    let length_size = usize::from(c.get(4)? & 3) + 1;
    let mut params = Vec::new();
    let mut at = 5;
    for mask in [0x1f, 0xff] {
        let count = c.get(at)? & mask;
        at += 1;
        for _ in 0..count {
            let n = usize::from(u16::from_be_bytes(c.get(at..at + 2)?.try_into().ok()?));
            params.extend_from_slice(&[0, 0, 0, 1]);
            params.extend_from_slice(c.get(at + 2..at + 2 + n)?);
            at += 2 + n;
        }
    }
    Some((length_size, params))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::cell::RefCell;

    /// A B-frame stream's tables, decode order I P B with `ctts` offsets 1, 2
    /// and 0 frames, show I, then B, then P: times from the earliest frame, the
    /// ranks, the display times and the end all follow display order.
    /// flip: `sample_times` leaving out the `ctts` offsets → fails at the
    /// samples' times; `display_order` ranking by decode order → fails at the
    /// ranks.
    #[test]
    fn a_reordered_stream_is_laid_out_in_display_order() {
        let times = sample_times(&[(3, 1000)], &[(1, 1000), (1, 2000), (1, 0)], 3).unwrap();
        assert_eq!(times, [(1000, 1000), (3000, 1000), (2000, 1000)]);
        let raw: Vec<(i64, u64, bool)> = times
            .iter()
            .enumerate()
            .map(|(i, &(t, d))| (t, d, i == 0))
            .collect();
        let o = display_order(&raw);
        assert_eq!(
            o.samples,
            [(0, true), (2000, false), (1000, false)],
            "the samples' times"
        );
        assert_eq!(o.rank, [0, 2, 1], "the ranks");
        assert_eq!(o.times, [0, 1000, 2000]);
        assert_eq!(o.end, 3000);
    }

    /// Frame `i`'s colour: 36 colours 40 apart, far past the codec's error.
    fn colour(i: usize) -> [u8; 3] {
        let i = i % 36;
        [20 + 40 * (i % 6) as u8, 20 + 40 * (i / 6) as u8, 128]
    }

    /// Which of the 36 colours the centre of `rgba` (`size` pixels) is.
    pub(crate) fn which(rgba: &[u8], size: (u32, u32)) -> usize {
        let c = ((size.1 / 2 * size.0 + size.0 / 2) * 4) as usize;
        let px = &rgba[c..c + 3];
        (0..36)
            .min_by_key(|&i| {
                let k = colour(i);
                (0..3)
                    .map(|j| (i32::from(px[j]) - i32::from(k[j])).pow(2))
                    .sum::<i32>()
            })
            .unwrap_or(0)
    }

    /// An MP4 of `frames` solid frames of `size` at `fps`, frame `i` in
    /// `colour(i)`, an IDR every `key_every` frames.
    pub(crate) fn fixture(size: (u32, u32), fps: u32, frames: usize, key_every: usize) -> Vec<u8> {
        let config = EncoderConfig::new()
            .usage_type(UsageType::CameraVideoRealTime)
            .rate_control_mode(RateControlMode::Bitrate)
            .max_frame_rate(FrameRate::from_hz(fps as f32))
            .skip_frames(false)
            .bitrate(BitRate::from_bps(1_000_000));
        let mut w = crate::media::h264::Writer::new(size, config).unwrap();
        let (sw, sh) = w.size();
        for i in 0..frames {
            let [r, g, b] = colour(i);
            let rgba = [r, g, b, 255].repeat((sw * sh) as usize);
            let rgba = RgbaSliceU8::new(&rgba, (sw as usize, sh as usize));
            w.push(
                &YUVBuffer::from_rgb_source(rgba),
                i as u64,
                i % key_every == 0,
            )
            .unwrap();
        }
        w.finish(Cursor::new(Vec::new()), fps, frames as u64)
            .unwrap()
            .into_inner()
    }

    /// An MP4 of solid frames of `size`, frame `i` in `colour(i)` starting at
    /// `starts[i]` ticks of `timescale`, the last lasting until `end`; every
    /// frame an IDR.
    pub(crate) fn timed_fixture(
        size: (u32, u32),
        timescale: u32,
        starts: &[u64],
        end: u64,
    ) -> Vec<u8> {
        let config = EncoderConfig::new()
            .usage_type(UsageType::CameraVideoRealTime)
            .skip_frames(false)
            .bitrate(BitRate::from_bps(1_000_000));
        let mut w = crate::media::h264::Writer::new(size, config).unwrap();
        let (sw, sh) = w.size();
        for (i, &start) in starts.iter().enumerate() {
            let [r, g, b] = colour(i);
            let rgba = [r, g, b, 255].repeat((sw * sh) as usize);
            let rgba = RgbaSliceU8::new(&rgba, (sw as usize, sh as usize));
            w.push(&YUVBuffer::from_rgb_source(rgba), start, true)
                .unwrap();
        }
        w.finish(Cursor::new(Vec::new()), timescale, end)
            .unwrap()
            .into_inner()
    }

    /// `video` muxed again with an AAC track of silence beside it.
    fn with_audio(video: &[u8]) -> Vec<u8> {
        let mut r = Mp4Reader::read_header(Cursor::new(video), video.len() as u64).unwrap();
        let t = r.tracks().values().next().unwrap();
        let (id, count, scale) = (t.track_id(), t.sample_count(), t.timescale());
        let avc = mp4::AvcConfig {
            width: t.width(),
            height: t.height(),
            seq_param_set: t.sequence_parameter_set().unwrap().to_vec(),
            pic_param_set: t.picture_parameter_set().unwrap().to_vec(),
        };
        let config = mp4::Mp4Config {
            major_brand: str::parse("isom").unwrap(),
            minor_version: 512,
            compatible_brands: vec![str::parse("isom").unwrap()],
            timescale: scale,
        };
        let mut w = mp4::Mp4Writer::write_start(Cursor::new(Vec::new()), &config).unwrap();
        for media_conf in [
            mp4::MediaConfig::AvcConfig(avc),
            mp4::MediaConfig::AacConfig(mp4::AacConfig::default()),
        ] {
            let track_type = match media_conf {
                mp4::MediaConfig::AvcConfig(_) => mp4::TrackType::Video,
                _ => mp4::TrackType::Audio,
            };
            w.add_track(&mp4::TrackConfig {
                track_type,
                timescale: scale,
                language: "und".into(),
                media_conf,
            })
            .unwrap();
        }
        for i in 1..=count {
            let s = r.read_sample(id, i).unwrap().unwrap();
            w.write_sample(1, &s).unwrap();
            let silence = mp4::Mp4Sample {
                bytes: bytes::Bytes::from(vec![0u8; 8]),
                ..s
            };
            w.write_sample(2, &silence).unwrap();
        }
        w.write_end().unwrap();
        w.into_writer().into_inner()
    }

    /// A preset as small as the fixtures, otherwise the design's.
    fn tiny() -> Preset {
        Preset {
            max_side: 32,
            ..Preset::DESIGN
        }
    }

    fn prepared(preset: &Preset, bytes: &[u8]) -> Prepared {
        preset
            .prepare(bytes, &|_| {}, &AtomicBool::new(false))
            .unwrap()
    }

    /// The clip's frames show at their own times, played forward and every
    /// frame visited.
    #[test]
    fn a_clip_shows_each_frame_at_its_time() {
        let mut clip = Clip::open(fixture((64, 48), 30, 30, 10)).unwrap();
        assert_eq!((clip.width(), clip.height(), clip.frames()), (64, 48, 30));
        assert!((clip.duration_s() - 1.0).abs() < 1e-9);
        let size = (clip.width(), clip.height());
        for i in 0..30 {
            let t = (i as f64 + 0.5) / 30.0;
            assert_eq!(which(clip.frame_at(t).unwrap(), size), i, "frame {i}");
        }
        assert_eq!(clip.frame_at(0.0).unwrap().len(), 64 * 48 * 4);
    }

    /// Time wraps at the duration, both ways.
    ///
    /// flip: `Index::at` without the wrap → fails at "past the end".
    #[test]
    fn time_wraps_at_the_duration() {
        let mut clip = Clip::open(fixture((64, 48), 30, 30, 10)).unwrap();
        let size = (64, 48);
        assert_eq!(which(clip.frame_at(0.95).unwrap(), size), 28);
        assert_eq!(
            which(clip.frame_at(1.0 + 0.21).unwrap(), size),
            6,
            "past the end"
        );
        assert_eq!(
            which(clip.frame_at(-0.05).unwrap(), size),
            28,
            "before the start"
        );
    }

    /// A step back decodes again from the sync sample before the frame.
    ///
    /// flip: `Clip::show` restarting only on a jump ahead → fails at the
    /// `unwrap` of the step back, the frame having passed.
    #[test]
    fn a_step_back_restarts_at_the_sync_sample_before() {
        let mut clip = Clip::open(fixture((64, 48), 30, 30, 10)).unwrap();
        let size = (64, 48);
        assert_eq!(which(clip.frame_at(25.5 / 30.0).unwrap(), size), 25);
        assert_eq!(which(clip.frame_at(12.5 / 30.0).unwrap(), size), 12);
        let fed = clip.stream.as_ref().map(|s| s.fed);
        assert_eq!(fed, Some(3), "from frame 10, not 0");
    }

    /// A jump past the next sync sample starts there rather than decoding
    /// every frame between.
    ///
    /// flip: `Clip::show` restarting only on a step back → fails at "from
    /// frame 20".
    #[test]
    fn a_jump_ahead_skips_to_the_sync_sample_before() {
        let mut clip = Clip::open(fixture((64, 48), 30, 30, 10)).unwrap();
        let size = (64, 48);
        assert_eq!(which(clip.frame_at(27.5 / 30.0).unwrap(), size), 27);
        let fed = clip.stream.as_ref().map(|s| s.fed);
        assert_eq!(fed, Some(8), "from frame 20");
    }

    /// A 60 fps source keeps every other frame at its own time, an IDR a
    /// second, and progress climbs to 1.
    ///
    /// flip: `Index::kept` keeping every frame → fails at "re-encoded", the
    /// source then kept as it is.
    #[test]
    fn a_fast_source_loses_frames_by_time() {
        let source = fixture((64, 48), 60, 120, 60);
        let heard = RefCell::new(Vec::new());
        let p = Preset::DESIGN
            .prepare(
                &source,
                &|f| heard.borrow_mut().push(f),
                &AtomicBool::new(false),
            )
            .unwrap();
        assert!(p.reencoded, "re-encoded");
        assert_eq!(p.frames, 60, "30 a second");
        assert!((p.fps - 30.0).abs() < 1e-9 && (p.duration_s - 2.0).abs() < 1e-9);
        let heard = heard.into_inner();
        assert!(heard.windows(2).all(|w| w[0] <= w[1]) && heard.last() == Some(&1.0));
        assert!(heard.len() >= 60, "often enough for a pill");
        let index = Source::read(&p.bytes, f64::INFINITY).unwrap();
        // The encoder may add one at a cut in the picture, as here.
        let keys: Vec<u64> = index.syncs.iter().map(|&s| index.samples[s].0).collect();
        assert!(
            keys.contains(&0) && keys.contains(&60),
            "one IDR a second: {keys:?}"
        );
        let mut clip = Clip::open(p.bytes).unwrap();
        for k in [0usize, 1, 17, 59] {
            let t = (k as f64 + 0.5) / 30.0;
            assert_eq!(
                which(clip.frame_at(t).unwrap(), (64, 48)),
                (2 * k) % 36,
                "{k}"
            );
        }
    }

    /// A source whose header passes the preset but whose frames decode past it
    /// is decoded once to keep it, not twice: its first frame decides, and
    /// progress never runs back.
    ///
    /// flip: the keep pass deciding the decoded size only after its last frame
    /// → fails at "never runs back".
    #[test]
    fn a_source_decoding_past_its_header_is_decided_on_its_first_frame() {
        let mut source = fixture((64, 48), 30, 12, 30);
        // The track header says 16 × 12, inside `tiny`'s side; the frames are
        // 64 × 48. A v0 `tkhd` holds its width and height, 16.16, 76 bytes in.
        let at = source.windows(4).position(|w| w == b"tkhd").unwrap() + 4;
        assert_eq!(source[at], 0, "a version 0 track header");
        source[at + 76..at + 80].copy_from_slice(&(16u32 << 16).to_be_bytes());
        source[at + 80..at + 84].copy_from_slice(&(12u32 << 16).to_be_bytes());
        assert_eq!(tiny().probe(&source).unwrap().width, 16, "the fixture");
        let heard = RefCell::new(Vec::new());
        let p = tiny()
            .prepare(
                &source,
                &|f| heard.borrow_mut().push(f),
                &AtomicBool::new(false),
            )
            .unwrap();
        assert!(p.reencoded && (p.width, p.height) == (32, 24), "{p:?}");
        let heard = heard.into_inner();
        assert!(
            heard.windows(2).all(|w| w[0] <= w[1]),
            "never runs back: {heard:?}"
        );
        assert_eq!(heard.last(), Some(&1.0));
    }

    /// A source past the longest side is scaled to it, even on both sides,
    /// keeping its picture.
    ///
    /// flip: `fit_side` ignoring `max_side` → fails at the size.
    #[test]
    fn a_large_source_is_scaled_down() {
        let p = prepared(&tiny(), &fixture((64, 48), 30, 12, 30));
        assert!(p.reencoded);
        assert_eq!((p.width, p.height), (32, 24));
        let mut clip = Clip::open(p.bytes).unwrap();
        assert_eq!((clip.width(), clip.height()), (32, 24));
        assert_eq!(which(clip.frame_at(7.5 / 30.0).unwrap(), (32, 24)), 7);
        assert_eq!(fit_side((4000, 1001), 1920), (1920, 480));
    }

    /// A source inside the preset comes back as its own bytes, and so does a
    /// clip the preset itself wrote.
    ///
    /// flip: `Preset::keeps` answering false → fails at "the source's own".
    #[test]
    fn a_source_within_the_preset_is_kept_as_it_is() {
        let source = fixture((64, 48), 30, 30, 30);
        let p = prepared(&Preset::DESIGN, &source);
        assert!(!p.reencoded && p.bytes == source, "the source's own");
        assert_eq!((p.width, p.height, p.frames), (64, 48, 30));
        let again = prepared(&tiny(), &fixture((64, 48), 60, 60, 60));
        let twice = prepared(&tiny(), &again.bytes);
        assert!(!twice.reencoded && twice.bytes == again.bytes, "idempotent");
    }

    /// A source with an audio track is re-encoded without it.
    ///
    /// flip: `Preset::keeps` ignoring audio → fails at `p.reencoded`.
    #[test]
    fn audio_is_dropped() {
        let source = with_audio(&fixture((64, 48), 30, 30, 30));
        assert!(probe(&source).unwrap().audio);
        let p = prepared(&Preset::DESIGN, &source);
        assert!(p.reencoded);
        assert!(!probe(&p.bytes).unwrap().audio);
        assert_eq!(p.frames, 30);
    }

    /// Bytes that are no MP4, or a cut one, are refused without a panic.
    #[test]
    fn what_is_not_an_mp4_is_refused() {
        for bytes in [
            &b""[..],
            b"not a video at all",
            b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR",
        ] {
            assert_eq!(probe(bytes), Err(ClipError::NotH264Mp4));
            assert!(Clip::open(bytes).is_err());
        }
        let source = fixture((64, 48), 30, 30, 30);
        assert!(probe(&source[..source.len() / 2]).is_err());
        assert!(Clip::open(&source[..source.len() / 2]).is_err());
    }

    /// A `meta` child declaring a 64-bit size past its parent is refused
    /// before the `mp4` crate sizes a buffer from it.
    ///
    /// flip: `Source::read` without `boxes_nest` → the test binary aborts on
    /// the allocation.
    #[test]
    fn a_meta_child_larger_than_its_parent_is_refused() {
        fn boxed(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
            let mut out = (8 + body.len() as u32).to_be_bytes().to_vec();
            out.extend_from_slice(kind);
            out.extend_from_slice(body);
            out
        }
        let mut hdlr = 1u32.to_be_bytes().to_vec();
        hdlr.extend_from_slice(b"hdlr");
        hdlr.extend_from_slice(&0x4000_0000_0000_0000u64.to_be_bytes());
        hdlr.extend_from_slice(&[0; 24]);
        let mut meta = vec![0; 4];
        meta.extend_from_slice(&hdlr);
        let mut file = boxed(b"ftyp", b"isom\0\0\0\0");
        file.extend_from_slice(&boxed(b"moov", &boxed(b"meta", &meta)));
        assert_eq!(probe(&file), Err(ClipError::NotH264Mp4));
        assert!(Clip::open(&file[..]).is_err());
        assert!(boxes_nest(&fixture((64, 48), 30, 30, 30), false));
    }

    /// The caps on length and size refuse a source past them.
    #[test]
    fn caps_refuse_a_long_or_large_source() {
        let source = fixture((64, 48), 30, 30, 30);
        let short = Preset {
            max_seconds: 0.5,
            ..Preset::DESIGN
        };
        assert!(matches!(
            short.probe(&source),
            Err(ClipError::TooLong { seconds }) if (seconds - 1.0).abs() < 1e-9
        ));
        let small = Preset {
            max_bytes: 100,
            ..Preset::DESIGN
        };
        let bytes = source.len() as u64;
        assert_eq!(small.probe(&source), Err(ClipError::TooLarge { bytes }));
    }

    /// Cancelling stops a prepare at the next frame.
    ///
    /// flip: the re-encode never polling `cancel` → fails at the `assert_eq`.
    #[test]
    fn cancelling_stops_a_prepare() {
        let source = fixture((64, 48), 60, 30, 30);
        let cancel = AtomicBool::new(true);
        let got = Preset::DESIGN.prepare(&source, &|_| {}, &cancel);
        assert_eq!(got, Err(ClipError::Cancelled));
    }

    /// A poster is the frame at its time, as an image of the clip's size.
    #[test]
    fn a_poster_is_the_frame_at_its_time() {
        let img = poster(&fixture((64, 48), 30, 30, 10), 0.5).unwrap();
        assert_eq!(img.dimensions(), (64, 48));
        assert_eq!(which(img.as_raw(), (64, 48)), 15);
    }

    /// An index of `frames` frames `step` ticks apart at `timescale`, every
    /// one a sync sample, made without a file.
    fn even_index(timescale: u32, step: u64, frames: usize) -> Index {
        let samples: Vec<(u64, bool)> = (0..frames as u64).map(|i| (i * step, true)).collect();
        Index {
            timescale,
            length_size: 4,
            params: Vec::new(),
            times: samples.iter().map(|s| s.0).collect(),
            rank: (0..frames).collect(),
            syncs: (0..frames).collect(),
            samples,
            spans: Vec::new(),
            end: frames as u64 * step,
            gap: step,
            header_size: (2, 2),
            turns: 0,
            aspect: (1, 1),
            audio: false,
            sample_bytes: 0,
        }
    }

    /// A moment computed as a take computes it, frame `i` at `i * (1000 / 30)`
    /// ms, finds frame `i` however the float rounds, at the 30-tick and 90 kHz
    /// timescales, across the wrap of a 5 s loop.
    ///
    /// flip: `Index::at` truncating the tick with no tolerance → fails at the
    /// first frame whose moment lands a hair under its start.
    #[test]
    fn a_frames_own_moment_finds_that_frame() {
        for index in [even_index(30, 1, 150), even_index(90_000, 3000, 150)] {
            for i in 0..600usize {
                let t = i as f64 * (1000.0 / 30.0) / 1000.0;
                assert_eq!(index.at(t), i % 150, "frame {i} at {}", index.timescale);
            }
        }
    }

    /// An MP4 of `frames` frames of `size`, the left half `colour(0)` and the
    /// right `colour(20)`, its track header's rotation terms set to `abcd`.
    fn turned_fixture(size: (u32, u32), frames: usize, abcd: [i32; 4]) -> Vec<u8> {
        let config = EncoderConfig::new()
            .usage_type(UsageType::CameraVideoRealTime)
            .skip_frames(false)
            .bitrate(BitRate::from_bps(1_000_000));
        let mut w = crate::media::h264::Writer::new(size, config).unwrap();
        let (sw, sh) = w.size();
        let mut rgba = Vec::new();
        for _ in 0..sh {
            for x in 0..sw {
                let [r, g, b] = colour(if x < sw / 2 { 0 } else { 20 });
                rgba.extend_from_slice(&[r, g, b, 255]);
            }
        }
        for i in 0..frames {
            let src = RgbaSliceU8::new(&rgba, (sw as usize, sh as usize));
            w.push(&YUVBuffer::from_rgb_source(src), i as u64, i == 0)
                .unwrap();
        }
        let mut file = w
            .finish(Cursor::new(Vec::new()), 30, frames as u64)
            .unwrap()
            .into_inner();
        let moov = boxes(&file).find(|b| &b.0 == b"moov").unwrap().1;
        let trak = boxes(moov).find(|b| &b.0 == b"trak").unwrap().1;
        let tkhd = boxes(trak).find(|b| &b.0 == b"tkhd").unwrap().1;
        let at = tkhd.as_ptr() as usize - file.as_ptr() as usize;
        // The matrix follows the times, ids and reserved words: 40 bytes into
        // a version 0 header, 52 into a version 1.
        let m = at + if tkhd[0] == 1 { 52 } else { 40 };
        for (k, v) in [0, 1, 3, 4].into_iter().zip(abcd) {
            file[m + 4 * k..m + 4 * k + 4].copy_from_slice(&v.to_be_bytes());
        }
        file
    }

    /// Which of the colours `rgba` (`size` pixels) is at `x`, `y`.
    fn which_at(rgba: &[u8], size: (u32, u32), x: u32, y: u32) -> usize {
        let c = ((y * size.0 + x) * 4) as usize;
        which(&rgba[c..], (1, 1))
    }

    /// A source whose track header turns it a quarter clockwise, as a phone
    /// stores a portrait clip, probes, plays and prepares upright: its left
    /// half on top. Other quarter turns read from the matrix's signs; a
    /// mirror plays as stored.
    ///
    /// flip: `Index::read` ignoring the matrix (`turns` 0) → fails at
    /// "probed upright"; `reencode` not turning the frame → fails at
    /// "prepared, right half below".
    #[test]
    fn a_turned_source_lands_upright() {
        const ONE: i32 = 1 << 16;
        let source = turned_fixture((64, 48), 6, [0, ONE, -ONE, 0]);
        let p = probe(&source).unwrap();
        assert_eq!((p.width, p.height), (48, 64), "probed upright");
        let mut clip = Clip::open(&source[..]).unwrap();
        assert_eq!((clip.width(), clip.height()), (48, 64));
        let f = clip.frame_at(0.0).unwrap();
        assert_eq!(which_at(f, (48, 64), 24, 8), 0, "played, left half on top");
        assert_eq!(which_at(f, (48, 64), 24, 56), 20);
        let prepared = prepared(&Preset::DESIGN, &source);
        assert!(prepared.reencoded, "a turn is never kept");
        assert_eq!((prepared.width, prepared.height), (48, 64));
        let mut clip = Clip::open(prepared.bytes).unwrap();
        let f = clip.frame_at(0.0).unwrap();
        assert_eq!(
            which_at(f, (48, 64), 24, 8),
            0,
            "prepared, left half on top"
        );
        assert_eq!(
            which_at(f, (48, 64), 24, 56),
            20,
            "prepared, right half below"
        );
        assert_eq!(quarter_turns((-ONE, 0, 0, -ONE)), 2);
        assert_eq!(quarter_turns((0, -ONE, ONE, 0)), 3);
        assert_eq!(quarter_turns((ONE, 0, 0, ONE)), 0);
        assert_eq!(quarter_turns((-ONE, 0, 0, ONE)), 0, "a mirror");
    }

    /// A 30 fps source whose timestamps jitter either side of the frame grid
    /// keeps every frame; a 60 fps one keeps every other, from the first.
    ///
    /// flip: `Index::kept` flooring the slot → fails at "jitter keeps all".
    #[test]
    fn jittered_timestamps_keep_every_frame() {
        let mut index = even_index(600, 20, 8);
        index.times = vec![0, 19, 41, 59, 80, 99, 121, 140];
        assert!(index.kept(30).iter().all(|k| *k), "jitter keeps all");
        let fast = even_index(60, 1, 8).kept(30);
        assert_eq!(fast, [true, false, true, false, true, false, true, false]);
    }

    /// Moments on the even 30 fps grid find every frame of a clip whose
    /// times jitter either side of it, and each frame's own start finds that
    /// frame in a burst far faster than the clip's mean.
    ///
    /// flip: `Index::at` without the quarter-gap lead → fails at "on the
    /// grid", frames 2 and 6 being stamped a tick late.
    #[test]
    fn a_variable_rate_clip_shows_every_frame() {
        let mut index = even_index(600, 20, 8);
        index.times = vec![0, 19, 41, 59, 80, 99, 121, 140];
        index.gap = shortest_gap(&index.times, index.end);
        let grid: Vec<usize> = (0..8).map(|k| index.at(k as f64 / 30.0)).collect();
        assert_eq!(grid, (0..8).collect::<Vec<_>>(), "on the grid");
        let mut burst = even_index(600, 20, 6);
        burst.times = vec![0, 300, 310, 320, 330, 340];
        burst.end = 600;
        burst.gap = shortest_gap(&burst.times, burst.end);
        for (k, &t) in burst.times.iter().enumerate() {
            assert_eq!(burst.at(t as f64 / 600.0), k, "frame {k} at its start");
        }
    }

    /// `frame_start` gives each frame's own start, which shows that frame in
    /// a variable-rate clip too, and `pace` is the clip's rate when its frames
    /// are evenly spaced.
    #[test]
    fn a_frame_starts_at_its_own_time() {
        let bytes = fixture((64, 48), 30, 30, 10);
        assert_eq!(frame_start(&bytes, 0), Some(0.0));
        assert!((frame_start(&bytes, 12).unwrap() - 12.0 / 30.0).abs() < 1e-9);
        assert_eq!(frame_start(&bytes, 30), None);
        let clip = Clip::open(&bytes[..]).unwrap();
        assert!((clip.pace() - 30.0).abs() < 1e-9, "{}", clip.pace());
        let starts = [0, 300, 302, 304];
        let bytes = timed_fixture((64, 48), 600, &starts, 600);
        let clip = Clip::open(&bytes[..]).unwrap();
        for (k, &s) in starts.iter().enumerate() {
            let t = frame_start(&bytes, k).unwrap();
            assert!((t - s as f64 / 600.0).abs() < 1e-9, "frame {k} starts");
            assert_eq!(clip.frame_of(t), k, "frame {k} shows");
        }
    }

    /// The body of the first box `kind` in `data`.
    fn find<'a>(data: &'a [u8], kind: &[u8; 4]) -> &'a [u8] {
        boxes(data).find(|b| &b.0 == kind).unwrap().1
    }

    /// Where the body of the first video track's sample-table box `kind`
    /// starts in `file`.
    fn table_at(file: &[u8], kind: &[u8; 4]) -> usize {
        let moov = find(file, b"moov");
        let trak = find(moov, b"trak");
        let stbl = find(find(find(trak, b"mdia"), b"minf"), b"stbl");
        find(stbl, kind).as_ptr() as usize - file.as_ptr() as usize
    }

    /// The index laid out from the tables places, times and marks each
    /// sample as the `mp4` crate's own reader does, interleaved with audio
    /// too.
    #[test]
    fn the_index_matches_the_crates_own_sample_reads() {
        for file in [
            fixture((64, 48), 30, 30, 7),
            with_audio(&fixture((64, 48), 30, 30, 10)),
        ] {
            let index = Source::read(&file, f64::INFINITY).unwrap();
            let mut r = Mp4Reader::read_header(Cursor::new(&file), file.len() as u64).unwrap();
            let track = (r.tracks().values())
                .find(|t| t.track_type().ok() == Some(mp4::TrackType::Video))
                .unwrap()
                .track_id();
            let mut read = Vec::new();
            for id in 1..=r.sample_count(track).unwrap() {
                read.push(r.read_sample(track, id).unwrap().unwrap());
            }
            let first = (read.iter())
                .map(|s| s.start_time as i64 + i64::from(s.rendering_offset))
                .min()
                .unwrap();
            assert_eq!(index.samples.len(), read.len());
            for (i, s) in read.iter().enumerate() {
                let pts = s.start_time as i64 + i64::from(s.rendering_offset) - first;
                assert_eq!(index.samples[i], (pts as u64, s.is_sync), "sample {i}");
                assert_eq!(&file[index.spans[i].clone()], &s.bytes[..], "sample {i}");
            }
        }
    }

    /// A sample table claiming four billion samples, one sample past the
    /// file, or a run past the length cap is refused from the tables, before
    /// anything is sized by it.
    ///
    /// flip: `Index::read` without the `MAX_SAMPLES` bound → fails at "too
    /// many", the count reaching the reserve; `sample_spans` without the
    /// file-length check → fails at "past the file".
    #[test]
    fn a_crafted_sample_table_is_refused_unread() {
        let source = fixture((64, 48), 30, 30, 30);
        let stsz = table_at(&source, b"stsz");
        let stts = table_at(&source, b"stts");
        let set = |file: &mut Vec<u8>, at: usize, v: u32| {
            file[at..at + 4].copy_from_slice(&v.to_be_bytes());
        };
        // stsz: version and flags, then the constant size and the count.
        let mut many = source.clone();
        set(&mut many, stsz + 4, 1);
        set(&mut many, stsz + 8, u32::MAX);
        let got = probe(&many);
        assert!(
            matches!(&got, Err(ClipError::Decode(m)) if m.contains("frames")),
            "too many: {got:?}"
        );
        assert!(Clip::open(&many[..]).is_err());
        let mut huge = source.clone();
        set(&mut huge, stsz + 4, u32::MAX);
        let got = probe(&huge);
        assert!(
            matches!(&got, Err(ClipError::Decode(m)) if m.contains("past the end")),
            "past the file: {got:?}"
        );
        // stts: version and flags, the entry count, then each run's count
        // and delta.
        let mut long = many.clone();
        set(&mut long, stts + 8, u32::MAX);
        let got = probe(&long);
        assert!(matches!(got, Err(ClipError::TooLong { .. })), "{got:?}");
    }

    /// A chunk table pointing every chunk at the first one's bytes is refused
    /// from the tables, so no decode feeds the same run over and over.
    ///
    /// flip: `Index::read` without the overlap check → fails at the first
    /// `assert!`, the probe succeeding.
    #[test]
    fn samples_sharing_bytes_are_refused() {
        let frames = 30;
        let mut shared = fixture((64, 48), 30, frames, 30);
        let at = |file: &[u8], b: &[u8]| b.as_ptr() as usize - file.as_ptr() as usize;
        let heads = {
            let moov = find(&shared, b"moov");
            assert!(
                at(&shared, moov) > at(&shared, find(&shared, b"mdat")),
                "moov last"
            );
            let trak = find(moov, b"trak");
            let mdia = find(trak, b"mdia");
            let minf = find(mdia, b"minf");
            let stbl = find(minf, b"stbl");
            [moov, trak, mdia, minf, stbl].map(|b| at(&shared, b) - 8)
        };
        let word =
            |file: &[u8], at: usize| u32::from_be_bytes(file[at..at + 4].try_into().unwrap());
        // stsc: version and flags, the entry count, then each run's first
        // chunk, samples a chunk and entry: one run, now a sample a chunk.
        let stsc = table_at(&shared, b"stsc");
        assert_eq!(word(&shared, stsc + 4), 1, "fixture: one run");
        shared[stsc + 12..stsc + 16].copy_from_slice(&1u32.to_be_bytes());
        // stco: version and flags, the entry count, then each chunk's offset,
        // every one made the first's.
        let stco = table_at(&shared, b"stco");
        assert_eq!(word(&shared, stco + 4), 1, "fixture: one chunk");
        let first = shared[stco + 8..stco + 12].to_vec();
        let grown = (4 * (frames - 1)) as u32;
        shared.splice(stco + 12..stco + 12, first.repeat(frames - 1));
        shared[stco + 4..stco + 8].copy_from_slice(&(frames as u32).to_be_bytes());
        for head in heads.into_iter().chain([stco - 8]) {
            let size = word(&shared, head);
            shared[head..head + 4].copy_from_slice(&(size + grown).to_be_bytes());
        }
        let got = probe(&shared);
        assert!(
            matches!(&got, Err(ClipError::Decode(m)) if m.contains("overlap")),
            "{got:?}"
        );
        assert!(Clip::open(&shared[..]).is_err());
    }

    /// `file` with a `pasp` of `h:v` added to its video sample entry. The
    /// writer puts `moov` after `mdat`, so no chunk offset moves.
    fn with_pasp(mut file: Vec<u8>, h: u32, v: u32) -> Vec<u8> {
        let (heads, end) = {
            let at = |b: &[u8]| b.as_ptr() as usize - file.as_ptr() as usize;
            let moov = find(&file, b"moov");
            assert!(at(moov) > at(find(&file, b"mdat")), "moov last");
            let trak = find(moov, b"trak");
            let mdia = find(trak, b"mdia");
            let minf = find(mdia, b"minf");
            let stbl = find(minf, b"stbl");
            let stsd = find(stbl, b"stsd");
            let avc1 = boxes(&stsd[8..]).next().unwrap().1;
            let heads = [moov, trak, mdia, minf, stbl, stsd, avc1].map(|b| at(b) - 8);
            (heads, at(avc1) + avc1.len())
        };
        let mut pasp = 16u32.to_be_bytes().to_vec();
        pasp.extend_from_slice(b"pasp");
        pasp.extend_from_slice(&h.to_be_bytes());
        pasp.extend_from_slice(&v.to_be_bytes());
        file.splice(end..end, pasp);
        for at in heads {
            let size = u32::from_be_bytes(file[at..at + 4].try_into().unwrap());
            file[at..at + 4].copy_from_slice(&(size + 16).to_be_bytes());
        }
        file
    }

    /// A source with non-square pixels is never kept: it is re-encoded at
    /// the width its pixel aspect shows it at. Square pixels named by a
    /// `pasp` are kept.
    ///
    /// flip: `Index::square` answering true → fails at "re-encoded";
    /// `Index::shown` ignoring the aspect → fails at "shown wide".
    #[test]
    fn non_square_pixels_land_at_their_shown_width() {
        let source = with_pasp(fixture((64, 48), 30, 6, 30), 4, 3);
        let p = prepared(&Preset::DESIGN, &source);
        assert!(p.reencoded, "re-encoded");
        assert_eq!((p.width, p.height), (86, 48), "shown wide");
        let mut clip = Clip::open(p.bytes).unwrap();
        assert_eq!(which(clip.frame_at(2.5 / 30.0).unwrap(), (86, 48)), 2);
        let square = with_pasp(fixture((64, 48), 30, 6, 30), 1, 1);
        let p = prepared(&Preset::DESIGN, &square);
        assert!(!p.reencoded && p.bytes == square, "square is kept");
    }

    /// A clip can move to a worker thread.
    #[test]
    fn a_clip_is_send() {
        fn send<T: Send>() {}
        send::<Clip>();
    }

    /// `timing` counts a GIF's frames and delays (a zero delay as 100 ms) and
    /// reads a video's index; a still has none.
    ///
    /// flip: `timing` reading a zero delay as zero → fails at "the floor".
    #[test]
    fn timing_reads_frames_and_length_without_decoding() {
        use mastik_core::ImageFormat;
        let mut gif = Vec::new();
        {
            let mut enc = image::codecs::gif::GifEncoder::new(&mut gif);
            for ms in [200, 0] {
                let f = image::RgbaImage::from_pixel(2, 2, image::Rgba([9, 9, 9, 255]));
                let delay = image::Delay::from_numer_denom_ms(ms, 1);
                enc.encode_frame(image::Frame::from_parts(f, 0, 0, delay))
                    .unwrap();
            }
        }
        let (frames, length) = timing(&gif, ImageFormat::Gif).expect("it moves");
        assert_eq!(frames, 2);
        assert!((length - 0.3).abs() < 1e-9, "the floor: {length}");
        let (frames, length) =
            timing(&fixture((64, 48), 30, 30, 10), ImageFormat::Mp4).expect("a video");
        assert_eq!(frames, 30);
        assert!((length - 1.0).abs() < 0.01, "{length}");
        assert_eq!(timing(&gif[..0], ImageFormat::Png), None);
    }
}
