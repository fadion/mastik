//! H.264 coded by OpenH264 and muxed into an MP4 by the `mp4` crate: what a
//! prototype's video ([`mod@crate::video`]) and a prepared clip
//! ([`mod@crate::media::clip`]) both write.

use openh264::encoder::{Encoder, EncoderConfig};
use openh264::formats::YUVSource;
use std::io::{Seek, Write};

/// An MP4 being written: the encoder, the parameter sets from its first frame,
/// and each frame as length-prefixed NAL units with its start time and whether
/// it is an IDR picture.
pub(crate) struct Writer {
    encoder: Encoder,
    size: (u32, u32),
    sps: Vec<u8>,
    pps: Vec<u8>,
    samples: Vec<(Vec<u8>, bool, u64)>,
}

impl Writer {
    /// A writer of frames of `size` pixels, cut to even sides because H.264
    /// codes 4:2:0, encoded as `config` asks.
    pub(crate) fn new(size: (u32, u32), config: EncoderConfig) -> Result<Self, String> {
        let encoder = Encoder::with_api_config(openh264::OpenH264API::from_source(), config)
            .map_err(|e| e.to_string())?;
        Ok(Self {
            encoder,
            size: (size.0 & !1, size.1 & !1),
            sps: Vec::new(),
            pps: Vec::new(),
            samples: Vec::new(),
        })
    }

    /// The even size every frame pushed has.
    pub(crate) fn size(&self) -> (u32, u32) {
        self.size
    }

    /// How many frames have been pushed.
    pub(crate) fn frames(&self) -> usize {
        self.samples.len()
    }

    /// Encode `frame`, which starts at `start` in the track's timescale, as an
    /// IDR picture when `key`.
    pub(crate) fn push(
        &mut self,
        frame: &impl YUVSource,
        start: u64,
        key: bool,
    ) -> Result<(), String> {
        if key {
            self.encoder.force_intra_frame();
        }
        let stream = self
            .encoder
            .encode(frame)
            .map_err(|e| e.to_string())?
            .to_vec();
        let (mut sample, mut sync) = (Vec::new(), false);
        for nal in openh264::nal_units(&stream) {
            let body = strip_start_code(nal);
            match body.first().map(|b| b & 0x1f) {
                Some(7) => self.sps = body.to_vec(),
                Some(8) => self.pps = body.to_vec(),
                Some(kind) => {
                    sync |= kind == 5;
                    sample.extend_from_slice(&(body.len() as u32).to_be_bytes());
                    sample.extend_from_slice(body);
                }
                None => {}
            }
        }
        self.samples.push((sample, sync, start));
        Ok(())
    }

    /// The MP4 written into `out`: one video track in `timescale` ticks a
    /// second, each sample lasting until the next one starts and the last until
    /// `end`.
    pub(crate) fn finish<W: Write + Seek>(
        self,
        out: W,
        timescale: u32,
        end: u64,
    ) -> Result<W, String> {
        let err = |e: &dyn std::fmt::Display| e.to_string();
        // The muxer indexes into both and panics on an empty one.
        if self.sps.len() < 4 || self.pps.is_empty() {
            return Err("no parameter sets".into());
        }
        let config = mp4::Mp4Config {
            major_brand: str::parse("isom").map_err(|e| err(&e))?,
            minor_version: 512,
            compatible_brands: ["isom", "iso2", "avc1", "mp41"]
                .iter()
                .map(|b| str::parse(b))
                .collect::<Result<_, _>>()
                .map_err(|e| err(&e))?,
            timescale,
        };
        let mut w = mp4::Mp4Writer::write_start(out, &config).map_err(|e| err(&e))?;
        w.add_track(&mp4::TrackConfig {
            track_type: mp4::TrackType::Video,
            timescale,
            language: "und".into(),
            media_conf: mp4::MediaConfig::AvcConfig(mp4::AvcConfig {
                width: self.size.0 as u16,
                height: self.size.1 as u16,
                seq_param_set: self.sps,
                pic_param_set: self.pps,
            }),
        })
        .map_err(|e| err(&e))?;
        let starts: Vec<u64> = self.samples.iter().map(|s| s.2).collect();
        for (i, (bytes, is_sync, start)) in self.samples.into_iter().enumerate() {
            let next = starts.get(i + 1).copied().unwrap_or(end);
            let duration = u32::try_from(next.saturating_sub(start).max(1)).map_err(|e| err(&e))?;
            w.write_sample(
                1,
                &mp4::Mp4Sample {
                    start_time: start,
                    duration,
                    rendering_offset: 0,
                    is_sync,
                    bytes: bytes::Bytes::from(bytes),
                },
            )
            .map_err(|e| err(&e))?;
        }
        w.write_end().map_err(|e| err(&e))?;
        Ok(w.into_writer())
    }
}

/// A NAL unit without the Annex B start code `openh264::nal_units` leaves on it.
fn strip_start_code(nal: &[u8]) -> &[u8] {
    let zeros = nal.iter().take_while(|b| **b == 0).count();
    match nal.get(zeros) {
        Some(1) if zeros >= 2 => &nal[zeros + 1..],
        _ => nal,
    }
}
