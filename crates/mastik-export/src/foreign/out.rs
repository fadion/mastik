//! What the writers of other tools' files share (`sketch`, `penpot`): the
//! pictures a document's paints draw, each written once and named for the
//! writer by a stable key, the "drawn differently" list, and a text layer's
//! box.

use mastik_core::kurbo::{Point, Rect};
use mastik_core::{
    Document, ImageFormat, ImageId, ImageRef, NodeId, NodeKind, Resolved, TextSizing,
};
use std::collections::BTreeMap;

/// A picture to write: a stable `name` the writer keys its file by, its
/// bytes, their format and its size in pixels.
pub(crate) struct Still {
    pub(crate) name: String,
    pub(crate) bytes: Vec<u8>,
    pub(crate) format: ImageFormat,
    pub(crate) size: (u32, u32),
}

/// Where a writer puts what [`Pictures`] hands it.
pub(crate) trait Sink {
    /// What a written picture is referred to by in the file.
    type Out: Clone;
    /// Write `still` as an entry of the file.
    fn write(&mut self, still: Still) -> Self::Out;
    /// Report something the format draws differently.
    fn approximate(&mut self, what: &str);
}

/// Every picture written so far, by key, so each is written once; `None` for
/// one left out.
pub(crate) struct Pictures<T>(BTreeMap<String, Option<T>>);

impl<T> Default for Pictures<T> {
    fn default() -> Self {
        Self(BTreeMap::new())
    }
}

impl<T: Clone> Pictures<T> {
    /// The picture `r` draws: a moving picture's at its poster, as a PNG
    /// written once per distinct still and reported, since neither format plays
    /// a video or a GIF from a later frame; else the picture's own file.
    pub(crate) fn picture(
        &mut self,
        doc: &Document,
        r: &ImageRef,
        sink: &mut impl Sink<Out = T>,
    ) -> Option<T> {
        let Some(entry) = doc.image(&r.id).filter(|e| e.bytes().is_some()) else {
            return self.file(doc, &r.id, sink);
        };
        if !(entry.format.is_video() || entry.format == ImageFormat::Gif && r.poster > 0.0) {
            return self.file(doc, &r.id, sink);
        }
        let key = format!("{}@{}", r.id.0, (r.poster * 1000.0).round());
        if let Some(known) = self.0.get(&key) {
            return known.clone();
        }
        let made = match crate::png::poster(&r.id, entry, r.poster) {
            Some(p) => {
                sink.approximate(crate::svg::STILLED);
                Some(self.written(
                    p.name,
                    || Still {
                        name: String::new(),
                        bytes: p.png,
                        format: ImageFormat::Png,
                        size: p.size,
                    },
                    sink,
                ))
            }
            None if entry.format.is_video() => {
                sink.approximate(crate::svg::STILLED);
                None
            }
            None => self.file(doc, &r.id, sink),
        };
        self.0.insert(key, made.clone());
        made
    }

    /// A picture's own file, written once; a linked one is left out.
    fn file(
        &mut self,
        doc: &Document,
        image: &ImageId,
        sink: &mut impl Sink<Out = T>,
    ) -> Option<T> {
        if let Some(known) = self.0.get(&image.0) {
            return known.clone();
        }
        let made = match doc.image(image).and_then(|e| e.bytes().map(|b| (e, b))) {
            None => {
                sink.approximate("Linked or missing pictures, left out");
                None
            }
            // A video goes through `picture`, as its poster.
            Some((entry, _)) if entry.format.is_video() => None,
            Some((entry, bytes)) => Some(sink.write(Still {
                name: image.0.clone(),
                bytes: bytes.to_vec(),
                format: entry.format,
                size: (entry.width, entry.height),
            })),
        };
        self.0.insert(image.0.clone(), made.clone());
        made
    }

    /// A PNG the writer drew itself (a mesh's or a pattern's picture), keyed by
    /// `kind`, the picture's own `key` and its size, written once per key.
    pub(crate) fn drawn(
        &mut self,
        kind: &str,
        key: u64,
        (bytes, w, h): (Vec<u8>, u32, u32),
        sink: &mut impl Sink<Out = T>,
    ) -> T {
        let name = format!("{kind}-{key:016x}-{w}x{h}");
        self.written(
            name,
            || Still {
                name: String::new(),
                bytes,
                format: ImageFormat::Png,
                size: (w, h),
            },
            sink,
        )
    }

    /// The picture under `name`, written by `still` the first time.
    fn written(
        &mut self,
        name: String,
        still: impl FnOnce() -> Still,
        sink: &mut impl Sink<Out = T>,
    ) -> T {
        if let Some(Some(known)) = self.0.get(&name) {
            return known.clone();
        }
        let out = sink.write(Still {
            name: name.clone(),
            ..still()
        });
        self.0.insert(name, Some(out.clone()));
        out
    }
}

/// Add `what` to a writer's "drawn differently" list, once per wording.
pub(crate) fn approximate(list: &mut Vec<String>, what: &str) {
    if !list.iter().any(|s| s == what) {
        list.push(what.to_owned());
    }
}

/// A text layer's box in its own space: its fixed size, its width and laid
/// height, or its laid bounds.
pub(crate) fn text_box(res: &Resolved, id: NodeId, kind: &NodeKind) -> Rect {
    let laid = res.text_layout(id).map(|l| l.bounds());
    match kind {
        NodeKind::Text {
            sizing: TextSizing::Fixed(size),
            ..
        } => Rect::from_origin_size(Point::ZERO, *size),
        NodeKind::Text {
            sizing: TextSizing::AutoHeight(w),
            ..
        } => Rect::new(0.0, 0.0, *w, laid.map_or(0.0, |l| l.y1.max(0.0))),
        _ => laid.unwrap_or(Rect::ZERO),
    }
}
