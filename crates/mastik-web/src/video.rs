//! Video in the page's picture store. The player decodes no H.264: the page's
//! script plays each video in a hidden, muted, looping `<video>` and hands the
//! frames the store asks for to [`crate::Player::video_frame`]. The store is lent
//! a [`Codec`] whose feeds only pass those frames on, so the store's clock, its
//! on-show tracking and its repaint pacing work as on the desktop.
//!
//! Until the browser has a frame, a video draws the still the export carries
//! beside it (`mastik_render::video::still_id`), and for good where the browser
//! cannot play the file.

use mastik_core::peniko::{Blob, ImageAlphaType, ImageData, ImageFormat};
use mastik_core::{Document, ImageId};
use mastik_render::video::{VideoCodec, VideoFeed};
use std::sync::{Arc, Mutex};

/// What the store asks the browser to pace frames by: the most the design's
/// preset keeps. The browser plays at the file's own rate.
const FPS: f64 = 30.0;
/// The loop the store wraps its clock at. The browser loops the file itself,
/// so this only paces frames and is never shown.
const LOOP: f64 = 3600.0;

/// What a feed and the page's script share for one video.
#[derive(Default)]
struct Slot {
    /// The store asked for a frame since the script last brought one: the
    /// video is on show.
    wanted: bool,
    ready: Option<ImageData>,
}

/// One video of the document.
struct Video {
    id: ImageId,
    bytes: Arc<[u8]>,
    size: (u32, u32),
    slot: Arc<Mutex<Slot>>,
}

/// The document's videos, which the codec opens by their bytes and the page's
/// script plays by their ids.
#[derive(Clone, Default)]
pub(crate) struct Videos(Arc<Mutex<Vec<Video>>>);

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Videos {
    /// Every embedded video `doc` holds, replacing the list.
    pub(crate) fn read(&self, doc: &Document) {
        let mut held = lock(&self.0);
        let mut next = Vec::new();
        for (id, entry) in doc.images().filter(|(_, e)| e.format.is_video()) {
            let mastik_core::ImageSource::Embedded(bytes) = &entry.source else {
                continue;
            };
            // A video kept from before keeps its slot, so its feed still hears.
            let slot = held
                .iter()
                .find(|v| v.id == *id)
                .map_or_else(Arc::default, |v| Arc::clone(&v.slot));
            next.push(Video {
                id: id.clone(),
                bytes: Arc::clone(bytes),
                size: (entry.width, entry.height),
                slot,
            });
        }
        *held = next;
    }

    /// The still of each video `wants` names, decoded, for the store to adopt
    /// as its first frame.
    pub(crate) fn stills(
        &self,
        doc: &Document,
        wants: impl Fn(&ImageId) -> bool,
    ) -> Vec<(ImageId, ImageData)> {
        lock(&self.0)
            .iter()
            .filter(|v| wants(&v.id))
            .filter_map(|v| {
                let still = doc.image(&mastik_render::video::still_id(&v.id))?;
                let data = mastik_render::images::decode(still.bytes()?, still.format).ok()?;
                Some((v.id.clone(), data))
            })
            .collect()
    }

    pub(crate) fn is_empty(&self) -> bool {
        lock(&self.0).is_empty()
    }

    pub(crate) fn ids(&self) -> Vec<String> {
        lock(&self.0).iter().map(|v| v.id.0.clone()).collect()
    }

    pub(crate) fn bytes(&self, id: &str) -> Option<Vec<u8>> {
        lock(&self.0)
            .iter()
            .find(|v| v.id.0 == id)
            .map(|v| v.bytes.to_vec())
    }

    /// The videos the store asked a frame of since the script last brought one.
    pub(crate) fn wanted(&self) -> Vec<String> {
        lock(&self.0)
            .iter()
            .filter(|v| lock(&v.slot).wanted)
            .map(|v| v.id.0.clone())
            .collect()
    }

    /// The script's frame of `id`, `width` × `height` straight RGBA, for the
    /// store's next `prepare`. Whether it was taken: a frame of the wrong
    /// length is not.
    pub(crate) fn bring(&self, id: &str, width: u32, height: u32, rgba: Vec<u8>) -> bool {
        if rgba.len() != width as usize * height as usize * 4 || width == 0 || height == 0 {
            return false;
        }
        let held = lock(&self.0);
        let Some(v) = held.iter().find(|v| v.id.0 == id) else {
            return false;
        };
        let mut slot = lock(&v.slot);
        slot.wanted = false;
        slot.ready = Some(ImageData {
            data: Blob::new(Arc::new(rgba)),
            format: ImageFormat::Rgba8,
            alpha_type: ImageAlphaType::Alpha,
            width,
            height,
        });
        true
    }

    /// The codec the store is lent.
    pub(crate) fn codec(&self) -> mastik_render::video::SharedCodec {
        Arc::new(Codec(self.clone()))
    }
}

/// Opens a video the page plays: decodes nothing.
struct Codec(Videos);

impl VideoCodec for Codec {
    fn open(&self, bytes: Arc<[u8]>) -> Option<Box<dyn VideoFeed>> {
        let held = lock(&(self.0).0);
        let v = held
            .iter()
            .find(|v| Arc::ptr_eq(&v.bytes, &bytes) || *v.bytes == *bytes)?;
        Some(Box::new(Feed {
            size: v.size,
            slot: Arc::clone(&v.slot),
        }))
    }
}

/// One video's frames as the page's script brings them.
struct Feed {
    size: (u32, u32),
    slot: Arc<Mutex<Slot>>,
}

impl VideoFeed for Feed {
    fn length(&self) -> f64 {
        LOOP
    }

    fn fps(&self) -> f64 {
        FPS
    }

    fn size(&self) -> (u32, u32) {
        self.size
    }

    fn want(&mut self, _: f64) {
        lock(&self.slot).wanted = true;
    }

    fn take(&mut self) -> Option<ImageData> {
        lock(&self.slot).ready.take()
    }

    /// The page shows no poster but the still the store adopted, its first
    /// frame: its clock always runs.
    fn still(&mut self, _: f64) -> Option<ImageData> {
        None
    }
}
