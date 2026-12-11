//! Files imported by a drop, *Place image* or *Replace image*, and a pasted picture or
//! SVG markup, read off the frame. A worker reads the bytes, decodes pictures and
//! builds SVG and PDF layers, minting ids from an actor of its own; the frame loop
//! lands the result in the tab it was given to, once that tab is in front and no
//! drag or pen run is live. A tab closed first takes its imports with it, unsaid,
//! stopping a video they prepare: a tab behind is never written to while it waits.

pub(crate) mod figma;
pub(crate) mod foreign;
pub(crate) mod picture;
pub(crate) mod vector;

use crate::app::{ImageRefusal, LoadedImage, MastikApp};
use crate::infra::job::Job;
use crate::panels::PaintSlot;
use crate::session::StatusKind;
use crate::tabs::TabId;
use mastik_core::kurbo::{Point, Vec2};
use mastik_core::{IdSource, NodeId};
use std::path::PathBuf;
use std::sync::Arc;
use vector::{Decoded, PdfRead, SvgImport};

/// A file given to an import: its name, and its bytes or where to read them.
pub(crate) struct Incoming {
    pub(crate) name: String,
    pub(crate) bytes: Option<Arc<[u8]>>,
    pub(crate) path: Option<PathBuf>,
}

impl Incoming {
    /// A file dropped on the window. A file manager's drop names an absolute path,
    /// read on the worker; egui gives any other drop (a browser's) only the file's
    /// name, so its bytes are read here.
    pub(crate) fn dropped(file: &egui::DroppedFileHandle) -> Self {
        let path = file.path();
        let name = crate::app::image_name(path);
        if path.is_absolute() {
            Self {
                name,
                bytes: None,
                path: Some(path.to_path_buf()),
            }
        } else {
            Self {
                name,
                bytes: file.bytes().ok().map(Arc::from),
                path: None,
            }
        }
    }

    /// Whether this file is a video, by its bytes when they are given and by
    /// its name otherwise: how many videos an import holds is known before
    /// the worker reads them.
    fn is_video(&self) -> bool {
        match (&self.bytes, &self.path) {
            (Some(bytes), _) => looks_like_video(bytes),
            (None, Some(path)) => named_video(path),
            (None, None) => false,
        }
    }
}

/// A dropped file for tests: a bare name with its bytes, as a browser drops one,
/// or an absolute path on disk, as a file manager does.
#[cfg(test)]
#[derive(Debug)]
struct TestDrop {
    path: PathBuf,
    bytes: Option<Vec<u8>>,
}

#[cfg(test)]
impl egui::DroppedFile for TestDrop {
    fn path(&self) -> &std::path::Path {
        &self.path
    }

    fn bytes(&self) -> Result<Vec<u8>, String> {
        match &self.bytes {
            Some(bytes) => Ok(bytes.clone()),
            None => std::fs::read(&self.path).map_err(|e| e.to_string()),
        }
    }
}

/// A test's browser-style drop: `name` carrying `bytes`.
#[cfg(test)]
pub(crate) fn drop_bytes(name: &str, bytes: impl Into<Vec<u8>>) -> egui::DroppedFileHandle {
    Arc::new(TestDrop {
        path: PathBuf::from(name),
        bytes: Some(bytes.into()),
    })
}

/// A test's file-manager drop of the file at `path`, which must be absolute.
#[cfg(test)]
pub(crate) fn drop_path(path: impl Into<PathBuf>) -> egui::DroppedFileHandle {
    let path = path.into();
    assert!(path.is_absolute(), "a file manager drops absolute paths");
    Arc::new(TestDrop { path, bytes: None })
}

/// Whether `path` is named as a video.
fn named_video(path: &std::path::Path) -> bool {
    crate::app::file_extension(path)
        .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "mp4" | "m4v" | "mov"))
}

/// Which door the files came through, which decides how they land.
#[derive(Clone)]
pub(crate) enum Door {
    /// Dropped at `at` (world), `alone` when the drop was one file, which a picture
    /// needs to replace the fill under it.
    Drop { at: Option<Point>, alone: bool },
    /// Picked in *Place image*: pictures arm the Image tool, vector art lands where
    /// a paste would. Videos arm the tool while they prepare, and `spots` are
    /// where they were drawn meanwhile, in the order they prepare, which they
    /// land in.
    Place { spots: Vec<Spot> },
    /// Pasted, at *Paste here*'s point or, with `None`, aimed by the selection.
    Paste { at: Option<Point> },
    /// Picked in *Replace image*, for the picture in `slot` of `id`, which held
    /// `was` when asked: a slot changed meanwhile is not written to.
    Replace {
        id: NodeId,
        slot: PaintSlot,
        keep_framing: bool,
        was: Option<Box<mastik_core::Brush>>,
    },
}

/// Where a video still preparing was drawn with the Image tool: the box it lands
/// in, in world space, and the press that picks its parent frame, as a drawn
/// layer's does.
#[derive(Clone, Copy)]
pub(crate) struct Spot {
    pub(crate) at: Point,
    pub(crate) world: mastik_core::kurbo::Rect,
}

/// One import: the worker reading it, then what it read, waiting for its tab.
pub(crate) struct Import {
    tab: Option<TabId>,
    door: Door,
    /// Whether the Image tool was armed with this import's videos while they
    /// prepared ([`MastikApp::pending_videos`]), so it is armed once only.
    armed: bool,
    /// Whether the videos the Image tool holds are this import's: the one that
    /// armed it last, so a spot drawn never goes to another import's video.
    holds_tool: bool,
    /// How many of its files are videos, by name or by their first bytes:
    /// what the tool is armed with.
    videos: usize,
    /// The size its last video was probed at: what a click on a video still
    /// waiting to prepare fits, since its own is not known yet.
    probed: Option<(u32, u32)>,
    job: Option<Job<Vec<Read>>>,
    read: Option<Vec<Read>>,
    /// A video being prepared by the worker, which the status line follows
    /// and Escape stops.
    preparing: Arc<Preparing>,
    /// The percentage the status line last said for it.
    said: Option<u32>,
    /// Each video's first frame as its placeholder shows it, once the worker
    /// has decoded it, and which of the import's videos it is
    /// (`Preparing::videos`).
    firsts: Vec<(egui::TextureHandle, u32)>,
}

/// An import dropped unlanded (its tab closed, its session gone) stops the
/// video its worker prepares, so the app-wide `busy` goes free at the next
/// frame rather than when a prepare nobody will land finishes.
impl Drop for Import {
    fn drop(&mut self) {
        (self.preparing.cancel).store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// A video the worker is preparing: its name while it does, how far it has
/// got, and whether it was asked to stop.
#[derive(Default)]
pub(crate) struct Preparing {
    name: std::sync::Mutex<Option<String>>,
    /// Thousandths done.
    done: std::sync::atomic::AtomicU32,
    cancel: std::sync::atomic::AtomicBool,
    /// Asks the frame loop to show the new progress.
    ctx: std::sync::OnceLock<egui::Context>,
    /// The size the video lands at, once probed, for the placeholder.
    size: std::sync::Mutex<Option<(u32, u32)>>,
    /// The source's first frame, decoded before preparing starts, until the
    /// frame loop makes a texture of it, and its count in `videos`.
    first: std::sync::Mutex<Option<(egui::ColorImage, u32)>>,
    /// How many videos this import has begun to prepare, and how many it has
    /// finished, refused ones included: a drawn video's placeholder reads
    /// waiting, preparing or ready from the two.
    videos: std::sync::atomic::AtomicU32,
    finished: std::sync::atomic::AtomicU32,
    /// Set while any import of the app prepares a video: one at a time, since
    /// each takes every core the encoder can use.
    busy: Arc<std::sync::atomic::AtomicBool>,
}

/// A video being prepared, as the canvas shows it until it lands: chrome, not a
/// layer ([`MastikApp::preparing_placeholders`]).
pub(crate) struct Placeholder {
    /// Where it will land, in world space.
    pub(crate) world: mastik_core::kurbo::Rect,
    /// How far it has got, 0 to 1, and as the pill's whole percentage.
    pub(crate) done: f32,
    pub(crate) pct: u32,
    /// Drawn, but waiting for the videos before it to finish preparing.
    pub(crate) queued: bool,
    /// The first frame's texture and its pixel size.
    pub(crate) first: Option<(egui::TextureId, egui::Vec2)>,
}

/// What a video brought in while another prepares is refused with.
pub(crate) const STILL_PREPARING: &str = "Still preparing a video — try again in a moment";

/// Clears [`Preparing::busy`] however the preparation ends.
struct Busy<'a>(&'a std::sync::atomic::AtomicBool);

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.0.store(false, std::sync::atomic::Ordering::Release);
    }
}

impl Import {
    /// The video preparing now as a placeholder at `world`.
    fn placeholder(&self, world: mastik_core::kurbo::Rect) -> Option<Placeholder> {
        self.preparing.now()?;
        let n = self
            .preparing
            .videos
            .load(std::sync::atomic::Ordering::Acquire);
        self.nth_placeholder(n, world)
    }

    /// The import's `n`th video (from 1) as a placeholder at `world`: full
    /// once it has finished preparing, at its progress while it prepares,
    /// queued before it starts. `None` once the worker is done.
    fn nth_placeholder(&self, n: u32, world: mastik_core::kurbo::Rect) -> Option<Placeholder> {
        use std::sync::atomic::Ordering;
        self.job.as_ref()?;
        let p = &self.preparing;
        let (begun, finished) = (
            p.videos.load(Ordering::Acquire),
            p.finished.load(Ordering::Acquire),
        );
        let progress = || p.done.load(Ordering::Relaxed);
        let done = match n {
            n if n == begun && p.now().is_some() => progress(),
            n if n <= finished => 1000,
            n if n == begun => progress(),
            _ => 0,
        };
        Some(Placeholder {
            world,
            done: done as f32 / 1000.0,
            pct: done / 10,
            queued: n > begun,
            first: (self.firsts.iter())
                .find(|(_, of)| *of == n)
                .map(|(t, _)| (t.id(), t.resolution_vec2())),
        })
    }

    /// The drawn spots still owed to this import's videos, while the tool
    /// holds them.
    fn spots_owed(&self) -> usize {
        match &self.door {
            Door::Place { spots } if self.armed && self.job.is_some() => {
                self.videos.saturating_sub(spots.len())
            }
            _ => 0,
        }
    }
}

impl Preparing {
    /// The video being prepared and how far, while one is.
    fn now(&self) -> Option<(String, u32)> {
        let name = self
            .name
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()?;
        let done = self.done.load(std::sync::atomic::Ordering::Relaxed);
        Some((name, done / 10))
    }
}

/// One file as the worker left it.
enum Read {
    /// A picture, its pixels, what preparing it cost and which of the
    /// import's videos it is (`Preparing::videos`) when it is a video, and
    /// every frame of a GIF that moves, decoded here rather than on the frame.
    Picture(
        LoadedImage,
        mastik_core::peniko::ImageData,
        Option<(String, u32)>,
        Option<Arc<mastik_render::images::Motion>>,
    ),
    Svg {
        name: String,
        out: mastik_core::svg_in::Import,
        images: Decoded,
    },
    Pdf {
        name: String,
        read: PdfRead,
        images: Decoded,
    },
    /// What to tell the user about a file that did not read.
    Refused(String),
    /// Pasted markup that would not read as SVG, pasted as text instead.
    Text(String),
}

/// What the status line says while files are read.
fn importing(files: &[Incoming]) -> String {
    match files {
        [one] => format!("Importing {}…", one.name),
        many => format!("Importing {} files…", many.len()),
    }
}

/// Read every file, on the worker. Layers hang under `parent`, a stand-in id the
/// landing replaces with the parent it picks.
fn read_all(
    files: Vec<Incoming>,
    ids: &mut IdSource,
    parent: NodeId,
    preparing: &Preparing,
) -> Vec<Read> {
    files
        .into_iter()
        .map(|file| read_one(file, ids, parent, preparing))
        .collect()
}

/// Whether `bytes` open as an ISO media file (an MP4, a MOV): its first box is
/// `ftyp`, naming no still-image brand. HEIC and AVIF share the box and are
/// pictures, refused as one. Which codec a video carries is the preparation's
/// question.
pub(crate) fn looks_like_video(bytes: &[u8]) -> bool {
    const STILLS: [&[u8; 4]; 8] = [
        b"heic", b"heix", b"heim", b"heis", b"mif1", b"msf1", b"avif", b"avis",
    ];
    if bytes.get(4..8) != Some(b"ftyp") {
        return false;
    }
    let size = bytes
        .get(0..4)
        .map_or(0, |b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize);
    // The major brand at 8, the minor version at 12, compatible brands after.
    let ftyp = &bytes[..size.clamp(8, bytes.len())];
    let major = ftyp.get(8..12).and_then(|b| b.try_into().ok());
    let compatible = ftyp.get(16..).unwrap_or_default().as_chunks::<4>().0;
    !major
        .iter()
        .chain(compatible)
        .any(|brand| STILLS.contains(&brand))
}

/// The most of a file read to tell what it is before reading it whole: an
/// `ftyp` box is a few dozen bytes, and a PDF's header lies in its first 1024.
const SNIFF_BYTES: usize = 1024;

/// The bytes of the file at `path`, or what to say instead: a video past
/// `MAX_SOURCE_BYTES`, or a file that is none of what a read takes, is refused
/// before any of it is read whole.
fn read_path(path: &std::path::Path, name: &str) -> Result<Vec<u8>, String> {
    use std::io::Read as _;
    let unread = || ImageRefusal::NotAnImage.message(name);
    let mut file = std::fs::File::open(path).map_err(|_| unread())?;
    let len = file.metadata().map_err(|_| unread())?.len();
    let mut head = Vec::with_capacity(SNIFF_BYTES);
    (&mut file)
        .take(SNIFF_BYTES as u64)
        .read_to_end(&mut head)
        .map_err(|_| unread())?;
    let max = mastik_export::media::clip::MAX_SOURCE_BYTES;
    if (named_video(path) || looks_like_video(&head)) && len > max {
        let e = mastik_export::media::clip::ClipError::TooLarge { bytes: len };
        return Err(ImageRefusal::Video(e).message(name));
    }
    // A dropped archive or disk image would otherwise be read whole, holding the
    // tab's later imports, only to be refused.
    let ext = crate::app::file_extension(path);
    let takes = named_video(path)
        || looks_like_video(&head)
        || mastik_export::pdf_in::looks_like_pdf(&head)
        || vector::looks_like_svg(&head)
        || is_illustrator(name)
        || picture::image_format_of(ext.as_deref(), &head).is_some();
    if !takes {
        return Err(unread());
    }
    let mut bytes = head;
    file.read_to_end(&mut bytes).map_err(|_| unread())?;
    Ok(bytes)
}

/// A video, prepared for the design on this worker as the import's status
/// follows it, then its first frame decoded: what lands is the prepared file.
fn read_video(bytes: Vec<u8>, name: &str, preparing: &Preparing) -> Read {
    use std::sync::atomic::Ordering;
    let refused = |e| Read::Refused(ImageRefusal::Video(e).message(name));
    if preparing.busy.swap(true, Ordering::AcqRel) {
        return Read::Refused(STILL_PREPARING.to_string());
    }
    let _busy = Busy(&preparing.busy);
    // The last video's size and frame go before this one's are known.
    *preparing.size.lock().unwrap_or_else(|e| e.into_inner()) = None;
    *preparing.first.lock().unwrap_or_else(|e| e.into_inner()) = None;
    let count = preparing.videos.fetch_add(1, Ordering::AcqRel) + 1;
    let probe = mastik_export::media::clip::probe(&bytes).ok();
    let audio = probe.as_ref().is_some_and(|p| p.audio);
    // The placeholder's size and picture, before the long part starts.
    if let Some(p) = &probe {
        let long = p.width.max(p.height).max(1);
        let max = mastik_export::media::clip::Preset::DESIGN.max_side;
        let scale = (f64::from(max) / f64::from(long)).min(1.0);
        let side = |v: u32| ((f64::from(v) * scale).round() as u32).max(1);
        *preparing.size.lock().unwrap_or_else(|e| e.into_inner()) =
            Some((side(p.width), side(p.height)));
        if let Ok(f) = mastik_export::media::clip::poster(&bytes, 0.0) {
            let (w, h) = f.dimensions();
            let image = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &f);
            *preparing.first.lock().unwrap_or_else(|e| e.into_inner()) = Some((image, count));
        }
    }
    *preparing.name.lock().unwrap_or_else(|e| e.into_inner()) = Some(name.to_string());
    preparing.done.store(0, Ordering::Relaxed);
    // The placeholder shows from now, before the first percent.
    if let Some(ctx) = preparing.ctx.get() {
        ctx.request_repaint();
    }
    let progress = |f: f32| {
        let d = (f.clamp(0.0, 1.0) * 1000.0) as u32;
        if preparing.done.swap(d, Ordering::Relaxed) / 10 != d / 10
            && let Some(ctx) = preparing.ctx.get()
        {
            ctx.request_repaint();
        }
    };
    let out = mastik_export::media::clip::prepare(&bytes, &progress, &preparing.cancel);
    *preparing.name.lock().unwrap_or_else(|e| e.into_inner()) = None;
    preparing.finished.store(count, Ordering::Release);
    let prepared = match out {
        Ok(p) => p,
        Err(e) => return refused(e),
    };
    let poster = match mastik_export::media::clip::poster(&prepared.bytes, 0.0) {
        Ok(p) => p,
        Err(e) => return refused(e),
    };
    let (w, h) = (prepared.width, prepared.height);
    let pixels = mastik_core::peniko::ImageData {
        data: mastik_core::peniko::Blob::new(Arc::new(poster.into_raw())),
        format: mastik_core::peniko::ImageFormat::Rgba8,
        alpha_type: mastik_core::peniko::ImageAlphaType::Alpha,
        width: w,
        height: h,
    };
    let size = crate::settings::human_bytes(prepared.bytes.len() as u64);
    let mut cost = format!(
        "{}, {w} × {h}, {size}",
        crate::app::spoken_length(prepared.duration_s)
    );
    if prepared.reencoded {
        let from = crate::settings::human_bytes(bytes.len() as u64);
        cost.push_str(&format!(", from {from}"));
    }
    if audio {
        cost.push_str(" · sound dropped");
    }
    let image = LoadedImage {
        id: crate::app::content_hash(&prepared.bytes),
        entry: mastik_core::ImageEntry {
            source: mastik_core::ImageSource::Embedded(prepared.bytes.into()),
            format: mastik_core::ImageFormat::Mp4,
            width: w,
            height: h,
        },
        intrinsic: mastik_core::kurbo::Size::new(f64::from(w), f64::from(h)),
        name: Some(name.to_string()),
    };
    Read::Picture(
        image,
        pixels,
        Some((format!("“{name}” — {cost}"), count)),
        None,
    )
}

/// A picture read on the worker, with every frame of it decoded there when it
/// is a GIF that moves.
fn picture(image: LoadedImage, pixels: mastik_core::peniko::ImageData) -> Read {
    let format = image.entry.format;
    let motion = (format == mastik_core::ImageFormat::Gif)
        .then(|| image.entry.bytes())
        .flatten()
        .and_then(|b| mastik_render::images::decode_frames(b, format))
        .map(Arc::new);
    Read::Picture(image, pixels, None, motion)
}

/// One file: a PDF or SVG by its bytes becomes layers, a video is prepared, and
/// anything else is a picture.
fn read_one(file: Incoming, ids: &mut IdSource, parent: NodeId, preparing: &Preparing) -> Read {
    let name = file.name;
    // Another tool's document is a new library document, never layers in this one.
    if foreign::Kind::of(std::path::Path::new(&name)).is_document() {
        return Read::Refused(format!(
            "{name} is a document: bring it in with Import files in the library"
        ));
    }
    let bytes = match (file.bytes, &file.path) {
        (Some(b), _) => b.to_vec(),
        (None, Some(p)) => match read_path(p, &name) {
            Ok(b) => b,
            Err(said) => return Read::Refused(said),
        },
        (None, None) => return Read::Refused(ImageRefusal::NotAnImage.message(&name)),
    };
    let stem = std::path::Path::new(&name)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| name.clone());
    if looks_like_video(&bytes) {
        return read_video(bytes, &name, preparing);
    }
    let mut images = Decoded::default();
    // Vector art becomes layers, never a rasterized picture.
    let (kind, outcome) = if mastik_export::pdf_in::looks_like_pdf(&bytes) {
        let read = vector::read_pdf(bytes, ids, parent, &stem, &mut images);
        (
            "PDF",
            read.map(|read| Read::Pdf {
                name: name.clone(),
                read,
                images,
            }),
        )
    } else if vector::looks_like_svg(&bytes) {
        let read = String::from_utf8(bytes)
            .map_err(|_| SvgImport::Unreadable)
            .and_then(|text| vector::read_svg(&text, ids, parent, Some(&stem), &mut images));
        (
            "SVG",
            read.map(|out| Read::Svg {
                name: name.clone(),
                out,
                images,
            }),
        )
    } else if is_illustrator(&name) {
        // An `.ai` saved with PDF compatibility took the arm above; the rest are
        // Illustrator's private format, which only a re-save can open.
        return Read::Refused(format!(
            "{name} was saved without PDF compatibility: re-save it from Illustrator with Create PDF Compatible File"
        ));
    } else {
        let ext = file.path.as_deref().and_then(crate::app::file_extension);
        return match crate::app::read_picture(bytes, ext, Some(name.clone())) {
            Ok((image, pixels)) => picture(image, pixels),
            Err(why) => Read::Refused(why.message(&name)),
        };
    };
    outcome.unwrap_or_else(|why| {
        Read::Refused(match why {
            SvgImport::TooDeep => format!("“{name}” is nested too deeply to read"),
            SvgImport::Locked => format!("“{name}” is password-protected"),
            SvgImport::TooLarge => {
                format!("“{name}” draws shadings or pictures too large to read")
            }
            SvgImport::Placed(_) | SvgImport::Unreadable => {
                format!("“{name}” could not be read as {kind}")
            }
        })
    })
}

/// Whether a file is named as Illustrator's, `.ai`.
fn is_illustrator(name: &str) -> bool {
    std::path::Path::new(name)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("ai"))
}

impl MastikApp {
    /// Read `files` on a worker for the tab in front, saying so meanwhile;
    /// [`Self::poll_imports`] lands them.
    pub(crate) fn start_import(&mut self, ctx: &egui::Context, files: Vec<Incoming>, door: Door) {
        if files.is_empty() {
            return;
        }
        let said = importing(&files);
        let videos = files.iter().filter(|f| f.is_video()).count();
        self.start_reading(ctx, said, door, move |ids, parent, preparing| {
            read_all(files, ids, parent, preparing)
        });
        if let Some(import) = self.imports.last_mut() {
            import.videos = videos;
        }
    }

    /// Read a picture picked in *Replace image* on a worker, for the picture in
    /// `slot` of `id`; anything but a picture is refused, as the dialog's filter asks.
    pub(crate) fn start_replace_image(
        &mut self,
        ctx: &egui::Context,
        path: PathBuf,
        id: NodeId,
        slot: PaintSlot,
        keep_framing: bool,
    ) {
        let name = crate::app::image_name(&path);
        let door = Door::Replace {
            id,
            slot,
            keep_framing,
            was: self.slot_brush(id, slot).map(Box::new),
        };
        self.start_reading(
            ctx,
            format!("Importing {name}…"),
            door,
            move |_, _, preparing| {
                // An unreadable file and a non-picture share one message.
                let bytes = match read_path(&path, &name) {
                    Ok(bytes) => bytes,
                    Err(said) => return vec![Read::Refused(said)],
                };
                if looks_like_video(&bytes) {
                    return vec![read_video(bytes, &name, preparing)];
                }
                let ext = crate::app::file_extension(&path);
                let read = crate::app::read_picture(bytes, ext, Some(name.clone()));
                vec![match read {
                    Ok((image, pixels)) => picture(image, pixels),
                    Err(why) => Read::Refused(why.message(&name)),
                }]
            },
        );
    }

    /// Encode and decode a clipboard picture (`rgba`, `size` pixels) on a worker,
    /// pasted at `at` (`MastikApp::paste_image`).
    pub(crate) fn start_paste_image(
        &mut self,
        ctx: &egui::Context,
        rgba: Vec<u8>,
        size: (u32, u32),
        at: Option<Point>,
    ) {
        let said = "Pasting image…".to_string();
        self.start_reading(ctx, said, Door::Paste { at }, move |_, _, _| {
            // Weighed before the encode: past the decode limit is a refusal
            // with its numbers, not an unreadable paste after seconds of work.
            let rgba_bytes = u64::from(size.0) * u64::from(size.1) * 4;
            if let Err(e) = mastik_render::images::weigh(size, rgba_bytes) {
                return vec![Read::Refused(
                    ImageRefusal::Decode(e).message("the pasted picture"),
                )];
            }
            let read = crate::app::rgba_to_png(&rgba, size)
                .and_then(|png| crate::app::read_picture(png, None, None).ok());
            vec![match read {
                Some((image, pixels)) => Read::Picture(image, pixels, None, None),
                // Our own fresh PNG refused is a bug, said plainly rather than in detail.
                None => Read::Refused("The pasted picture could not be read".to_string()),
            }]
        });
    }

    /// Read pasted SVG markup on a worker, pasted at `at` (`MastikApp::paste_svg`):
    /// markup that will not read lands as text, as the paste's last arm would have.
    pub(crate) fn start_paste_svg(&mut self, ctx: &egui::Context, text: String, at: Option<Point>) {
        let said = "Pasting SVG…".to_string();
        self.start_reading(ctx, said, Door::Paste { at }, move |ids, parent, _| {
            let mut images = Decoded::default();
            vec![
                match vector::read_svg(&text, ids, parent, None, &mut images) {
                    Ok(out) => Read::Svg {
                        name: String::new(),
                        out,
                        images,
                    },
                    Err(SvgImport::TooDeep) => Read::Refused(
                        "That SVG is nested too deeply to read — nothing was pasted".to_string(),
                    ),
                    Err(_) => Read::Text(text),
                },
            ]
        });
    }

    /// Whether a drag, a pen run, a pencil stroke, a shape-builder trail or a knife
    /// cut is live: each writes back a
    /// document from before a landing when it ends, or loses its stroke to the tool
    /// change a landing makes, so work that lands waits for it.
    pub(crate) fn gesture_live(&self) -> bool {
        !self.doc_now.drag.is_none()
            || self.doc_now.pen.is_some()
            || self.doc_now.pencil.is_some()
            || self.doc_now.builder.is_some()
            || self.knife.is_some()
    }

    /// Run `work` on a worker for the tab in front, the status saying `said`
    /// meanwhile. Layers it builds hang under the stand-in parent it is given, minted
    /// from its own `IdSource`; the landing replaces the parent.
    fn start_reading(
        &mut self,
        ctx: &egui::Context,
        said: String,
        door: Door,
        work: impl FnOnce(&mut IdSource, NodeId, &Preparing) -> Vec<Read> + Send + 'static,
    ) {
        self.session.info(said);
        let mut ids = IdSource::new(crate::infra::ids::random_actor());
        let parent = ids.mint();
        // A worker's engine holds only Inter: an SVG naming the document's
        // families reads them as available only once they are registered there.
        let fonts = self.session.resolved.text_fonts();
        let preparing = Arc::new(Preparing {
            busy: Arc::clone(&self.video_busy),
            ..Preparing::default()
        });
        let _ = preparing.ctx.set(ctx.clone());
        let theirs = Arc::clone(&preparing);
        let job = Job::spawn("mastik-import", ctx, move || {
            mastik_core::text::register_font_data(&fonts);
            work(&mut ids, parent, &theirs)
        });
        self.imports.push(Import {
            tab: self.tabs.active,
            door,
            armed: false,
            holds_tool: false,
            videos: 0,
            probed: None,
            job: Some(job),
            read: None,
            preparing,
            said: None,
            firsts: Vec::new(),
        });
    }

    /// Where each video being prepared will land, in world space, with how far
    /// it has got and its first frame once decoded: the canvas's dashed
    /// placeholders. A drop lands as `drop_images_at` places it, on the shape
    /// it replaces or centred on the drop point at its fitted size; *Replace
    /// image* on the shape; *Place image* where it was drawn, none before.
    pub(crate) fn preparing_placeholders(&self) -> Vec<Placeholder> {
        let mut out = Vec::new();
        for import in self.imports.iter().filter(|i| i.job.is_some()) {
            if import.tab != self.tabs.active {
                continue;
            }
            let Some((w, h)) = *import
                .preparing
                .size
                .lock()
                .unwrap_or_else(|e| e.into_inner())
            else {
                continue;
            };
            let on_shape = |id: NodeId| self.session.preview_world_bounds(id);
            let world = match &import.door {
                Door::Replace { id, .. } => on_shape(*id),
                Door::Drop { at, alone } => {
                    let target = at
                        .filter(|_| *alone)
                        .and_then(|p| self.image_drop_target(Some(p)));
                    match target {
                        Some((id, _)) => on_shape(id),
                        None => {
                            let p = at.unwrap_or_else(|| self.viewport_centre());
                            let size = self.fitted_at(p, (w, h));
                            Some(mastik_core::kurbo::Rect::from_center_size(p, size))
                        }
                    }
                }
                // Each drawn video where it was drawn, preparing or not.
                Door::Place { spots } => {
                    out.extend(
                        spots
                            .iter()
                            .zip(1..)
                            .filter_map(|(s, n)| import.nth_placeholder(n, s.world)),
                    );
                    None
                }
                Door::Paste { .. } => None,
            };
            out.extend(world.and_then(|world| import.placeholder(world)));
        }
        out
    }

    /// The next video the Image tool holds while it prepares, as a
    /// placeholder at `world`: the box a draw of it spans so far.
    pub(crate) fn pending_video_placeholder(
        &self,
        world: mastik_core::kurbo::Rect,
    ) -> Option<Placeholder> {
        let import = self.pending_video_import()?;
        let Door::Place { spots } = &import.door else {
            return None;
        };
        import.nth_placeholder(spots.len() as u32 + 1, world)
    }

    /// The import whose videos the Image tool holds while they prepare, while
    /// its tab is in front.
    fn pending_video_import(&self) -> Option<&Import> {
        if self.pending_videos == 0 {
            return None;
        }
        let active = self.tabs.active;
        (self.imports.iter()).find(|i| i.holds_tool && i.tab == active && i.spots_owed() > 0)
    }

    /// The size the next video the Image tool holds lands at by a click, as
    /// `fitted_at` fits it there: the last one probed's, while its own is not
    /// known.
    pub(crate) fn pending_video_size(&self) -> Option<(u32, u32)> {
        self.pending_video_import()?.probed
    }

    /// Mark `spot` as where the next video the Image tool holds lands once
    /// prepared, its placeholder showing there meanwhile; the tool is put down
    /// with the last. Answers whether the tool held one.
    pub(crate) fn spot_pending_video(&mut self, spot: Spot) -> bool {
        if self.pending_videos == 0 {
            return false;
        }
        let active = self.tabs.active;
        let import = (self.imports.iter_mut())
            .find(|i| i.holds_tool && i.tab == active && i.spots_owed() > 0);
        let Some(import) = import else {
            self.pending_videos = 0;
            self.choose_tool(crate::tools::Tool::Select);
            return false;
        };
        if let Door::Place { spots } = &mut import.door {
            spots.push(spot);
        }
        // The status says the progress again, over the tool's prompt.
        import.said = None;
        self.pending_videos = import.spots_owed();
        if self.pending_videos == 0 {
            self.choose_tool(crate::tools::Tool::Select);
        }
        true
    }

    /// Arm the Image tool with the videos *Place image* is still preparing,
    /// once the first is probed, so they can be drawn before they are ready.
    /// Never over pictures the tool already holds, and once per import: a
    /// tool put down leaves the rest to arm it when they land, as stills do.
    fn arm_pending_video(&mut self) {
        if !self.pending_images.is_empty() || self.pending_videos > 0 {
            return;
        }
        let active = self.tabs.active;
        let ready = self.imports.iter().position(|i| {
            !i.armed
                && i.job.is_some()
                && i.tab == active
                && matches!(&i.door, Door::Place { spots } if spots.is_empty())
                && i.preparing.now().is_some()
                && i.probed.is_some()
        });
        let Some(ready) = ready else {
            return;
        };
        for (n, i) in self.imports.iter_mut().enumerate() {
            i.holds_tool = n == ready;
        }
        let import = &mut self.imports[ready];
        import.armed = true;
        // A video the name did not give away still counts once it prepares.
        import.videos = import.videos.max(1);
        import.said = None;
        let owed = import.spots_owed();
        self.choose_tool(crate::tools::Tool::Image);
        self.pending_videos = owed;
    }

    /// Stop every video being prepared: Escape's rung above a gesture in
    /// flight. Answers whether one was.
    pub(crate) fn cancel_preparing(&mut self) -> bool {
        let mut any = false;
        for i in self.imports.iter().filter(|i| i.job.is_some()) {
            if i.preparing.now().is_some() {
                i.preparing
                    .cancel
                    .store(true, std::sync::atomic::Ordering::Relaxed);
                any = true;
            }
        }
        any
    }

    /// Land every import read for the tab in front, oldest first; drop those whose
    /// tab has closed. Held while a gesture is live ([`Self::gesture_live`]) and
    /// while a modal is up, which may be asking about the document as it stands.
    pub(crate) fn poll_imports(&mut self) {
        for import in &mut self.imports {
            let probed = *import
                .preparing
                .size
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            import.probed = probed.or(import.probed);
            if let Some(ctx) = import.preparing.ctx.get()
                && let Some((image, video)) = import
                    .preparing
                    .first
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .take()
            {
                let options = egui::TextureOptions::LINEAR;
                let texture = ctx.load_texture("preparing-video", image, options);
                import.firsts.retain(|(_, of)| *of != video);
                import.firsts.push((texture, video));
            }
        }
        if self.imports.is_empty() || self.gesture_live() || self.modal_is_up() {
            return;
        }
        // The tool holds videos only while their import's tab is in front:
        // another tab has nowhere to place them.
        if self.pending_videos > 0 && self.pending_video_import().is_none() {
            self.pending_videos = 0;
            if self.tool == crate::tools::Tool::Image && self.pending_images.is_empty() {
                self.choose_tool(crate::tools::Tool::Select);
            }
        }
        self.arm_pending_video();
        let mut say = None;
        let held = self.pending_videos > 0;
        for import in &mut self.imports {
            if let Some((name, pct)) = import.preparing.now()
                && import.said != Some(pct)
            {
                import.said = Some(pct);
                let place = match import.spots_owed() {
                    _ if !held || !import.holds_tool => "",
                    0 => "",
                    1 => " · click or drag to place it now",
                    _ => " · click or drag to place them now",
                };
                say = Some(format!(
                    "Preparing “{name}” for the design — {pct}%{place} · Esc to cancel"
                ));
            }
            if let Some(job) = &import.job {
                match job.poll() {
                    Ok(None) => {}
                    Ok(Some(read)) => {
                        import.read = Some(read);
                        import.job = None;
                    }
                    // Said where it was asked, as a read that refused.
                    Err(()) => {
                        import.read = Some(vec![Read::Refused(
                            "Could not import: the reader stopped".to_string(),
                        )]);
                        import.job = None;
                    }
                }
            }
        }
        if let Some(said) = say {
            self.session.info(said);
        }
        self.land_ready();
    }

    /// Land the imports that have been read and whose tab is in front. One asked of
    /// the scratch session no tab shows is dropped once a tab is active, as that
    /// session is gone.
    fn land_ready(&mut self) {
        let tabs = &self.tabs;
        self.imports.retain(|i| match i.tab {
            Some(t) => tabs.get(t).is_some(),
            None => tabs.active.is_none(),
        });
        let active = self.tabs.active;
        // In the order asked: one still reading holds those asked after it.
        let mut held = false;
        let (ready, waiting) = std::mem::take(&mut self.imports)
            .into_iter()
            .partition(|i| {
                if i.tab != active {
                    return false;
                }
                held |= i.read.is_none();
                !held
            });
        self.imports = waiting;
        for mut import in ready {
            if let Some(read) = import.read.take() {
                self.land_import(import.door.clone(), import.holds_tool, read);
            }
        }
    }

    /// Wait for every import's worker, then poll as a frame would (tests only).
    #[cfg(test)]
    pub(crate) fn settle_imports(&mut self) {
        for import in &mut self.imports {
            if let Some(job) = import.job.take() {
                import.read = Some(job.wait().unwrap_or_default());
            }
        }
        self.poll_imports();
    }

    /// Place what one import read, as its door places it, and report it in one
    /// status: the pictures first, then a line per vector file; refusals on their
    /// own. `holds_tool` says the Image tool holds its videos, and is put down
    /// if it still does.
    fn land_import(&mut self, door: Door, holds_tool: bool, reads: Vec<Read>) {
        if holds_tool && self.pending_videos > 0 {
            self.pending_videos = 0;
            if self.tool == crate::tools::Tool::Image && self.pending_images.is_empty() {
                self.choose_tool(crate::tools::Tool::Select);
            }
        }
        // Videos drawn while they prepared land where they were drawn, each
        // by its number, so one refused leaves its spot empty, not the next's.
        let spots = match &door {
            Door::Place { spots } => spots.clone(),
            _ => Vec::new(),
        };
        let (mut spotted, mut placed) = (Vec::new(), Vec::new());
        let (mut pictures, mut vector, mut refused) = (Vec::new(), Vec::new(), Vec::new());
        let mut text = None;
        let mut prepared = Vec::new();
        for read in reads {
            match read {
                Read::Picture(image, pixels, cost, motion) => {
                    match motion {
                        Some(m) => self.canvas.images_mut().adopt_motion(&image.id, m),
                        None => self.canvas.images_mut().adopt(&image.id, pixels),
                    }
                    let spot =
                        (cost.as_ref()).and_then(|(_, n)| spots.get((*n as usize).checked_sub(1)?));
                    match spot {
                        Some(&spot) => {
                            spotted.push((image, spot));
                            placed.extend(cost.map(|(c, _)| c));
                        }
                        None => {
                            pictures.push(image);
                            prepared.extend(cost.map(|(c, _)| c));
                        }
                    }
                }
                Read::Svg { name, out, images } => {
                    self.adopt_decoded(images);
                    vector.push((name, Vector::Svg(out)));
                }
                Read::Pdf { name, read, images } => {
                    self.adopt_decoded(images);
                    vector.push((name, Vector::Pdf(read)));
                }
                Read::Refused(why) => refused.push(why),
                Read::Text(t) => text = Some(t),
            }
        }
        if !refused.is_empty() {
            self.session.fail(refused.join("; "));
        }
        let landed = match spotted.is_empty() {
            true => Vec::new(),
            false => self.place_images_in(&spotted),
        };
        if !landed.is_empty() {
            self.session.selection.set(landed.clone());
            self.session.info(match placed.as_slice() {
                [cost] => format!("Placed {cost}"),
                _ => format!("Placed {} videos", landed.len()),
            });
        }
        let reported = !pictures.is_empty() || !landed.is_empty();
        match door {
            Door::Drop { at, alone } => {
                let mut selected = Vec::new();
                // The pictures' step, which the drop's vector files join.
                let mut steps = 0;
                if reported {
                    let depth = self.session.history.undo_depth();
                    self.drop_images_at(pictures, at, alone);
                    steps = self.session.history.undo_depth().saturating_sub(depth);
                    selected.extend_from_slice(self.session.selection.ids());
                    // A video's cost to the file is never hidden; a drop that
                    // replaced a picture says so first.
                    if let [cost] = prepared.as_slice() {
                        let said = self.session.status().text.clone();
                        self.session.info(match said.starts_with("Replaced") {
                            true => format!("{said} · {cost}"),
                            false => format!("Placed {cost}"),
                        });
                    }
                }
                self.place_vectors(vector, at, selected, reported, steps);
            }
            // What was not drawn arms the tool; drawn videos landed above.
            Door::Place { .. } => {
                let n = pictures.len();
                if n > 0 {
                    self.pending_images = pictures;
                    self.choose_tool(crate::tools::Tool::Image);
                    self.session.info(match (n, prepared.as_slice()) {
                        (1, [cost]) => format!("Prepared {cost} · click to place it"),
                        (1, _) => "Click to place the image".to_string(),
                        (n, _) => format!("Click to place {n} images"),
                    });
                    prepared.clear();
                }
                self.place_vectors(vector, None, Vec::new(), reported, 0);
            }
            Door::Paste { at } => {
                for image in &pictures {
                    self.land_pasted_image(image, at);
                }
                for (_, file) in vector {
                    if let Vector::Svg(out) = file
                        && let SvgImport::Placed(said) = self.place_svg(out, at, None)
                    {
                        self.session.info(format!("Pasted SVG — {said}"));
                    }
                }
                if let Some(text) = text {
                    self.paste_text(&text, at);
                }
            }
            Door::Replace {
                id,
                slot,
                keep_framing,
                was,
            } => {
                if let Some(image) = pictures.first() {
                    if was.is_some() && self.slot_brush(id, slot).map(Box::new) == was {
                        self.replace_image_with(id, slot, keep_framing, image);
                        prepared.clear();
                    } else {
                        self.session.fail(format!(
                            "{} was not placed: the fill it was replacing changed while it read",
                            image.label()
                        ));
                    }
                }
            }
        }
    }

    /// Place read SVG and PDF files as layers, cascaded from `at` as dropped
    /// pictures are, and select them beside `selected` (what the same import placed
    /// already). Each file says what it made, after the pictures' report when
    /// `reported` says one was written. One import is one undo step: each file
    /// commits as its own, and they are joined with the `steps` the same import
    /// made already (the pictures').
    fn place_vectors(
        &mut self,
        files: Vec<(String, Vector)>,
        at: Option<Point>,
        mut selected: Vec<NodeId>,
        reported: bool,
        mut steps: usize,
    ) {
        if files.is_empty() {
            return;
        }
        let (mut said, mut failed) = (Vec::new(), Vec::new());
        for (i, (name, file)) in files.into_iter().enumerate() {
            let step = crate::app::DROP_CASCADE * i as f64;
            let at = at.map(|p| p + Vec2::new(step, step));
            let depth = self.session.history.undo_depth();
            let (kind, outcome) = match file {
                Vector::Svg(out) => ("SVG", self.place_svg(out, at, None)),
                Vector::Pdf(read) => ("PDF", self.place_pdf(read, at)),
            };
            steps += self.session.history.undo_depth().saturating_sub(depth);
            match outcome {
                SvgImport::Placed(made) => {
                    said.push(format!("Imported “{name}” — {made}"));
                    selected.extend_from_slice(self.session.selection.ids());
                }
                _ => failed.push(format!("“{name}” could not be read as {kind}")),
            }
        }
        if steps > 1 {
            self.session.history.join_last(steps);
        }
        if !failed.is_empty() {
            self.session.fail(failed.join("; "));
        }
        if said.is_empty() {
            return;
        }
        // The pictures' report goes first; an error joins on its own.
        let shown = self.session.status();
        let placed = (reported && shown.kind == StatusKind::Info)
            .then(|| shown.text.clone())
            .filter(|t| !t.is_empty());
        said.splice(0..0, placed);
        self.session.selection.set(selected);
        self.session.info(said.join(crate::session::STATUS_JOIN));
    }
}

/// A vector file read and waiting to be placed.
enum Vector {
    Svg(mastik_core::svg_in::Import),
    Pdf(PdfRead),
}

#[cfg(test)]
mod tests {
    use super::*;
    use mastik_core::{Brush, NodeKind};

    /// An import through `door` whose worker `job` is still reading.
    fn reading(
        tab: Option<TabId>,
        door: Door,
        job: Job<Vec<Read>>,
        preparing: Arc<Preparing>,
    ) -> Import {
        Import {
            tab,
            door,
            armed: false,
            holds_tool: false,
            videos: 0,
            probed: None,
            job: Some(job),
            read: None,
            preparing,
            said: None,
            firsts: Vec::new(),
        }
    }

    /// A document dropped on a canvas is refused with a pointer to the library,
    /// whoever's it is, rather than read as a picture that fails.
    #[test]
    fn a_document_dropped_on_a_canvas_points_to_the_library() {
        let mut ids = IdSource::new(1);
        let parent = ids.mint();
        for name in [
            "Marketing.sketch",
            "Onboarding.mastik",
            "Kit.penpot",
            "Checkout.fig",
        ] {
            let file = Incoming {
                name: name.into(),
                bytes: Some(Arc::from(&b"PK\x03\x04"[..])),
                path: None,
            };
            let Read::Refused(why) = read_one(file, &mut ids, parent, &Preparing::default()) else {
                panic!("{name} is refused");
            };
            assert!(why.contains("Import files"), "{why}");
        }
    }

    /// An `.ai` is read as the PDF its bytes are; one without a PDF inside is
    /// refused with the re-save that fixes it, not as a picture that failed.
    ///
    /// flip: `read_one` without its `is_illustrator` arm → fails at "re-save".
    #[test]
    fn an_illustrator_file_reads_as_its_pdf_or_asks_for_a_re_save() {
        let mut ids = IdSource::new(1);
        let parent = ids.mint();
        let read = |bytes: &'static [u8], ids: &mut IdSource| {
            let file = Incoming {
                name: "Logo.AI".into(),
                bytes: Some(Arc::from(bytes)),
                path: None,
            };
            match read_one(file, ids, parent, &Preparing::default()) {
                Read::Refused(why) => why,
                _ => panic!("neither fixture is a PDF that parses"),
            }
        };
        let pdf = read(b"%PDF-1.4 not really", &mut ids);
        assert_eq!(
            pdf, "“Logo.AI” could not be read as PDF",
            "took the PDF arm"
        );
        let ps = read(b"%!PS-Adobe-3.0\n%%Creator: Adobe Illustrator", &mut ids);
        assert!(ps.contains("re-save"), "{ps}");
    }

    /// A refused file's name is quoted, so the status line's chord respelling
    /// leaves it as the user wrote it.
    /// flip: `read_one`'s unreadable arm writing the name bare → fails at "kept".
    #[test]
    fn a_refused_file_keeps_its_name_on_a_mac() {
        let mut ids = IdSource::new(1);
        let parent = ids.mint();
        let file = Incoming {
            name: "Shift+Logo.svg".into(),
            bytes: Some(Arc::from(&b"<svg"[..])),
            path: None,
        };
        let Read::Refused(why) = read_one(file, &mut ids, parent, &Preparing::default()) else {
            panic!("the fixture is no SVG that parses");
        };
        assert_eq!(
            crate::input::keys_for(&why, true),
            why.as_str(),
            "the name is kept"
        );
    }

    /// The nodes on the document's first page.
    fn page_nodes(app: &MastikApp) -> Vec<&mastik_core::Node> {
        let doc = &app.session.doc;
        mastik_core::build::subtree_nodes(doc, &[doc.first_page()])
            .into_iter()
            .filter_map(|id| doc.get(id))
            .collect()
    }

    /// An SVG pasted with a turned frame selected lands inside it, centred on the
    /// frame's centre: its box measured alone stands in the frame's own space.
    /// flip: `place_svg` mapping the scratch bounds' centre through the parent's
    /// inverse as well → fails at the centre assertion.
    #[test]
    fn a_pasted_svg_centres_in_a_turned_frame() {
        use mastik_core::kurbo::{Affine, Size};
        use mastik_core::{Operation, Transaction};
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let page = app.session.doc.first_page();
        let frame = app.session.ids.mint();
        assert!(app.session.commit(Transaction(vec![Operation::CreateNode {
            id: frame,
            parent: page,
            index: 0,
            kind: NodeKind::Artboard {
                size: Size::new(400.0, 200.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((300.0, 100.0)) * Affine::rotate(0.5)),
            name: None,
        }])));
        app.session.selection.set_one(frame);
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 20"><rect x="5" y="5" width="40" height="20" fill="red"/></svg>"#;
        app.start_paste_svg(&ctx, svg.to_string(), None);
        app.settle_imports();
        let root = app.session.selection.single().expect("the import selected");
        assert_eq!(
            app.session.doc.get(root).and_then(|n| n.parent()),
            Some(frame)
        );
        let res = &app.session.resolved;
        let (got, want) = (
            res.world_bounds(root).unwrap().center(),
            res.world_bounds(frame).unwrap().center(),
        );
        assert!((got - want).hypot() < 1e-6, "{got:?} vs {want:?}");
    }

    /// Imports land in the order they were asked, whichever finished reading first:
    /// a quick second one waits for a slow first.
    /// flip: `land_ready` partitioning on `read.is_some()` alone → fails at "the
    /// second waits".
    #[test]
    fn imports_land_in_the_order_asked() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let slow = Job::spawn("test-import", &ctx, move || {
            let _ = wait.recv();
            vec![Read::Text("first".into())]
        });
        let tab = app.tabs.active;
        let paste = Door::Paste { at: None };
        app.imports
            .push(reading(tab, paste.clone(), slow, Arc::default()));
        let second = Job::done(vec![Read::Text("second".into())]);
        app.imports
            .push(reading(tab, paste, second, Arc::default()));
        let landed = |app: &MastikApp, s: &str| {
            page_nodes(app)
                .iter()
                .any(|n| matches!(n.kind(), NodeKind::Text { content, .. } if content == s))
        };
        app.poll_imports();
        assert!(!landed(&app, "second"), "the second waits");
        go.send(()).unwrap();
        app.settle_imports();
        assert!(landed(&app, "first") && landed(&app, "second"));
        // Document order, bottom first.
        let order: Vec<String> = page_nodes(&app)
            .iter()
            .filter_map(|n| match n.kind() {
                NodeKind::Text { content, .. } if content != "Mastik" => Some(content.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(order, ["first", "second"], "the first below");
    }

    /// A pasted SVG's text in a family the document uses lands in that family, read
    /// on a worker whose engine was given the document's faces.
    /// flip: `start_reading` without `register_font_data` → fails at the family.
    #[test]
    fn a_pasted_svgs_text_keeps_the_documents_family() {
        use mastik_core::{Operation, Transaction};
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        assert!(mastik_core::text::register_fonts_as(
            mastik_core::text::bundled_inter()[0].to_vec(),
            "Probe Sans"
        ));
        let page = app.session.doc.first_page();
        let id = app.session.ids.mint();
        assert!(app.session.commit(Transaction(vec![Operation::CreateNode {
            id,
            parent: page,
            index: 0,
            kind: NodeKind::Text {
                content: "Probe".into(),
                style: Box::new(mastik_core::TextStyle {
                    font_family: "Probe Sans".into(),
                    font_size: 20.0,
                    ..Default::default()
                }),
                spans: Default::default(),
                para_spans: Default::default(),
                paragraph: Default::default(),
                block: Default::default(),
                sizing: mastik_core::TextSizing::Auto,
                on_path: None,
                on_path_flip: false,
                on_path_offset: 0.0,
            },
            transform: None,
            name: None,
        }])));
        assert!(
            !app.session.resolved.text_fonts().is_empty(),
            "fixture: a face drew"
        );

        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 40"><text x="0" y="30" font-family="Probe Sans" font-size="20">Pasted</text></svg>"#;
        app.start_paste_svg(&ctx, svg.to_string(), None);
        app.settle_imports();
        let pasted = page_nodes(&app)
            .into_iter()
            .find_map(|n| match n.kind() {
                NodeKind::Text { content, style, .. } if content == "Pasted" => {
                    Some(style.font_family.clone())
                }
                _ => None,
            })
            .expect("the text came in");
        assert_eq!(pasted, "Probe Sans");
        let status = &app.session.status().text;
        assert!(!status.contains("substituted"), "{status}");
    }

    /// Pasted SVG markup is read off the frame and lands as layers; markup that
    /// sniffs as SVG but will not read lands as the text layer the paste's last arm
    /// would have made.
    ///
    /// flip: `start_paste_svg` refusing unreadable markup instead of `Read::Text` →
    /// fails at "lands as text".
    #[test]
    fn pasted_svg_lands_as_layers_or_else_as_text() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><rect width="10" height="10" fill="red"/></svg>"#;
        let before = app.session.revision();
        app.start_paste_svg(&ctx, svg.to_string(), None);
        assert_eq!(
            (app.session.revision(), app.session.status().text.as_str()),
            (before, "Pasting SVG…"),
            "read off the frame"
        );
        app.settle_imports();
        assert!(
            app.session.status().text.starts_with("Pasted SVG — "),
            "{}",
            app.session.status().text
        );
        assert!(
            page_nodes(&app)
                .iter()
                .any(|n| matches!(n.kind(), NodeKind::Rect { .. })),
            "the rect came in"
        );

        let empty = r#"<svg xmlns="http://www.w3.org/2000/svg"></svg>"#;
        app.start_paste_svg(&ctx, empty.to_string(), None);
        app.settle_imports();
        assert!(
            page_nodes(&app)
                .iter()
                .any(|n| matches!(n.kind(), NodeKind::Text { content, .. } if content == empty)),
            "lands as text"
        );
        assert!(app.imports.is_empty());
    }

    /// A clipboard picture is encoded and decoded off the frame, then lands as an
    /// image layer whose pixels the decode cache holds.
    ///
    /// flip: `land_import` skipping `adopt` for a picture → fails at "decoded".
    #[test]
    fn a_pasted_picture_lands_as_a_layer_with_its_pixels() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let before = app.session.revision();
        app.start_paste_image(&ctx, vec![255; 2 * 2 * 4], (2, 2), None);
        assert_eq!(
            (app.session.revision(), app.session.status().text.as_str()),
            (before, "Pasting image…"),
            "read off the frame"
        );
        app.settle_imports();
        assert_eq!(app.session.status().text, "Pasted image");
        let id = page_nodes(&app)
            .iter()
            .find_map(|n| match n.paint().fills.first()?.brush.literal() {
                Some(Brush::Image(img)) => Some(img.image.id.clone()),
                _ => None,
            })
            .expect("an image layer");
        assert_eq!(
            app.canvas.images().get(&id).map(|d| (d.width, d.height)),
            Some((2, 2)),
            "decoded"
        );
    }

    /// A pasted picture past the decoder's edge is refused with its numbers,
    /// before anything is encoded.
    /// flip: `start_paste_image` without its `weigh` → fails at the status.
    #[test]
    fn a_pasted_picture_past_the_limit_is_refused_with_its_numbers() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        app.start_paste_image(&ctx, vec![255; 70_000 * 4], (70_000, 1), None);
        app.settle_imports();
        let said = app.session.status().text.clone();
        assert!(said.contains("70000 × 1"), "{said}");
    }

    /// *Replace image* reads its file off the frame and gives it to the slot; a file
    /// that is not a picture is refused by name and leaves the fill alone, and so
    /// does a picture whose fill changed while it read.
    ///
    /// flip: `land_import`'s `Door::Replace` arm doing nothing → fails at "replaced";
    /// the arm without its `was` check → fails at "the changed fill stands".
    #[test]
    fn replace_image_reads_its_file_off_the_frame() {
        use mastik_core::kurbo::{Affine, Size};
        use mastik_core::peniko::Color;
        use mastik_core::{Fill, Operation, Transaction, item::keyed_by_position};
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let shape = app.session.ids.mint();
        let page = app.session.doc.first_page();
        assert!(app.session.commit(Transaction(vec![
            Operation::CreateNode {
                id: shape,
                parent: page,
                index: 0,
                kind: NodeKind::Rect {
                    size: Size::new(100.0, 100.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: Some(Affine::IDENTITY),
                name: None,
            },
            Operation::SetFills {
                id: shape,
                fills: keyed_by_position([Fill {
                    brush: Brush::Solid(Color::from_rgba8(0, 0, 255, 255)).into(),
                    visible: true,
                }]),
            },
        ])));
        let dir = std::env::temp_dir().join(format!("mastik-replace-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (png, notes) = (dir.join("photo.png"), dir.join("notes.txt"));
        std::fs::write(
            &png,
            crate::app::rgba_to_png(&[255, 0, 0, 255], (1, 1)).unwrap(),
        )
        .unwrap();
        std::fs::write(&notes, "not a picture").unwrap();
        let is_image = |app: &MastikApp| {
            matches!(
                app.session.doc.get(shape).unwrap().paint().fills[0]
                    .brush
                    .literal(),
                Some(Brush::Image(_))
            )
        };
        let slot = PaintSlot::Fill(0);

        app.start_replace_image(&ctx, notes, shape, slot, true);
        app.settle_imports();
        assert_eq!(app.session.status().text, "Could not read “notes.txt”");
        assert!(!is_image(&app), "the fill stands");

        // The fill edited while the file reads: the picture goes nowhere, and says so.
        app.start_replace_image(&ctx, png.clone(), shape, slot, true);
        let green = Fill {
            brush: Brush::Solid(Color::from_rgba8(0, 255, 0, 255)).into(),
            visible: true,
        };
        assert!(app.session.commit(Transaction(vec![Operation::SetFills {
            id: shape,
            fills: keyed_by_position([green]),
        }])));
        app.settle_imports();
        assert!(!is_image(&app), "the changed fill stands");
        assert!(
            app.session.status().text.contains("was not placed"),
            "{}",
            app.session.status().text
        );

        let before = app.session.revision();
        app.start_replace_image(&ctx, png, shape, slot, true);
        assert_eq!(app.session.revision(), before, "read off the frame");
        app.settle_imports();
        assert!(is_image(&app), "replaced");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A dropped MP4 is prepared on the worker and lands as a video layer the
    /// canvas plays, its cost said, as *Place video*; another put in its place
    /// is *Replace video*; one that is not H.264 in MP4 is refused by name,
    /// with what Mastik reads.
    ///
    /// flip: `read_one` without its `looks_like_video` arm → fails at the
    /// *Placed* status; `replace_step` ignoring a video → fails at "Replace
    /// video".
    #[test]
    fn a_dropped_video_is_prepared_and_lands_as_a_video_layer() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let colours: Vec<[u8; 3]> = (0..30u8).map(|i| [i * 8, 100, 200]).collect();
        let clip = mastik_export::media::clip::solid((64, 48), 30, &colours).expect("a clip");
        let drop = |name: &str, bytes: Vec<u8>| Incoming {
            name: name.into(),
            bytes: Some(Arc::from(bytes)),
            path: None,
        };
        let door = Door::Drop {
            at: None,
            alone: true,
        };
        app.start_import(&ctx, vec![drop("clip.mp4", clip)], door.clone());
        app.settle_imports();
        let status = app.session.status().text.clone();
        assert!(
            status.starts_with("Placed “clip.mp4” — 1 s, 64 × 48"),
            "{status}"
        );
        let id = page_nodes(&app)
            .iter()
            .find_map(|n| match n.paint().fills.first()?.brush.literal() {
                Some(Brush::Image(img)) => Some(img.image.id.clone()),
                _ => None,
            })
            .expect("a video layer");
        let entry = app.session.doc.image(&id).expect("its entry");
        assert_eq!(entry.format, mastik_core::ImageFormat::Mp4);
        let step = |app: &MastikApp| {
            app.session
                .history
                .done()
                .last()
                .unwrap()
                .note
                .label
                .clone()
        };
        assert_eq!(step(&app), "Place video");
        let node = page_nodes(&app)
            .iter()
            .find(|n| !n.paint().fills.is_empty())
            .expect("the video layer")
            .id();
        let colours: Vec<[u8; 3]> = (0..30u8).map(|i| [200, i * 8, 100]).collect();
        let other = mastik_export::media::clip::solid((64, 48), 30, &colours).expect("a clip");
        let path = std::env::temp_dir().join(format!("mastik-replace-{}.mp4", std::process::id()));
        std::fs::write(&path, other).unwrap();
        let slot = PaintSlot::Fill(0);
        app.start_replace_image(&ctx, path.clone(), node, slot, true);
        app.settle_imports();
        let _ = std::fs::remove_file(&path);
        let status = app.session.status().text.clone();
        assert_eq!(step(&app), "Replace video", "{status}");
        app.canvas.images_mut().prepare(&app.session.doc);
        app.canvas.images_mut().settle_opens();
        let info = app.canvas.images().video(&id).expect("the canvas plays it");
        assert!((info.length - 1.0).abs() < 0.05, "{info:?}");

        let mut not_h264 = vec![0, 0, 0, 16];
        not_h264.extend_from_slice(b"ftypqt  \0\0\0\0");
        app.start_import(&ctx, vec![drop("clip.mov", not_h264)], door);
        app.settle_imports();
        assert_eq!(
            app.session.status().text,
            "“clip.mov” is not H.264 in MP4, the one kind of video Mastik reads for now"
        );
    }

    /// An `ftyp` box naming a still-image brand, major or compatible, is a
    /// picture: a HEIC dropped while a video prepares is refused as a picture,
    /// never told to wait.
    ///
    /// flip: `looks_like_video` reading only the box type → fails at "a
    /// HEIC is no video".
    #[test]
    fn a_heic_or_avif_is_refused_as_a_picture() {
        let ftyp = |major: &[u8; 4], compatible: &[&[u8; 4]]| {
            let mut b = ((16 + 4 * compatible.len()) as u32).to_be_bytes().to_vec();
            b.extend_from_slice(b"ftyp");
            b.extend_from_slice(major);
            b.extend_from_slice(&[0; 4]);
            compatible.iter().for_each(|c| b.extend_from_slice(&c[..]));
            b.extend_from_slice(&[0, 0, 0, 8, b'm', b'e', b't', b'a']);
            b
        };
        let heic = ftyp(b"heic", &[b"mif1", b"heic"]);
        assert!(!looks_like_video(&heic), "a HEIC is no video");
        assert!(!looks_like_video(&ftyp(b"avif", &[b"avif", b"mif1"])));
        assert!(!looks_like_video(&ftyp(b"isom", &[b"isom", b"avis"])));
        assert!(looks_like_video(&ftyp(b"isom", &[b"isom", b"avc1"])));
        assert!(looks_like_video(&ftyp(b"qt  ", &[])));

        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        app.video_busy
            .store(true, std::sync::atomic::Ordering::Release);
        let drop = Incoming {
            name: "photo.heic".into(),
            bytes: Some(Arc::from(heic)),
            path: None,
        };
        let door = Door::Drop {
            at: None,
            alone: true,
        };
        app.start_import(&ctx, vec![drop], door);
        app.settle_imports();
        assert_eq!(app.session.status().text, "Could not read “photo.heic”");
    }

    /// A dropped GIF that moves lands with every frame decoded on the worker:
    /// the store holds them before any `prepare` could read them on the frame.
    ///
    /// flip: `land_import` adopting only the first frame (`adopt`) → fails at
    /// "frames from the worker".
    #[test]
    fn a_dropped_gif_lands_with_its_frames() {
        let gif = moving_gif();
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let drop = Incoming {
            name: "loop.gif".into(),
            bytes: Some(Arc::from(gif)),
            path: None,
        };
        let door = Door::Drop {
            at: None,
            alone: true,
        };
        app.start_import(&ctx, vec![drop], door);
        app.settle_imports();
        let id = page_nodes(&app)
            .iter()
            .find_map(|n| match n.paint().fills.first()?.brush.literal() {
                Some(Brush::Image(img)) => Some(img.image.id.clone()),
                _ => None,
            })
            .expect("a picture layer");
        let frames = app.canvas.images().motion(&id).map(|m| m.frame_count());
        assert_eq!(frames, Some(2), "frames from the worker");
    }

    /// One drop of a picture and two SVGs is one undo step, which one undo takes
    /// back whole.
    /// flip: `place_vectors` passing no `fold` → fails at "one step".
    #[test]
    fn a_drop_of_several_files_is_one_undo_step() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let before = page_nodes(&app).len();
        let depth = app.session.history.undo_depth();
        let svg = |fill: &str| -> Option<Arc<[u8]>> {
            let text = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10" fill="{fill}"/></svg>"#
            );
            Some(Arc::from(text.into_bytes()))
        };
        let png = crate::app::rgba_to_png(&[0, 255, 0, 255], (1, 1)).unwrap();
        let files = vec![
            Incoming {
                name: "a.svg".into(),
                bytes: svg("red"),
                path: None,
            },
            Incoming {
                name: "photo.png".into(),
                bytes: Some(Arc::from(png)),
                path: None,
            },
            Incoming {
                name: "b.svg".into(),
                bytes: svg("blue"),
                path: None,
            },
        ];
        let door = Door::Drop {
            at: None,
            alone: false,
        };
        app.start_import(&ctx, files, door);
        app.settle_imports();
        assert!(page_nodes(&app).len() >= before + 3, "the three landed");
        assert_eq!(app.session.history.undo_depth(), depth + 1, "one step");
        assert!(app.session.undo());
        assert_eq!(page_nodes(&app).len(), before, "one undo takes it all");
    }

    /// A 2×2 GIF of two frames, red then green, 100 ms each.
    fn moving_gif() -> Vec<u8> {
        let mut gif = Vec::new();
        {
            let mut enc = image::codecs::gif::GifEncoder::new(&mut gif);
            for px in [[255, 0, 0, 255], [0, 255, 0, 255]] {
                let f = image::RgbaImage::from_pixel(2, 2, image::Rgba(px));
                let delay = image::Delay::from_numer_denom_ms(100, 1);
                enc.encode_frame(image::Frame::from_parts(f, 0, 0, delay))
                    .unwrap();
            }
        }
        gif
    }

    /// A moving GIF inside an imported SVG or PDF has its frames decoded by
    /// the import's sink, on the worker, and lands with them in the store.
    ///
    /// flip: `Decoded::place` not reading the frames → fails at "frames from
    /// the worker"; `adopt_decoded` adopting only the first frame → the same.
    #[test]
    fn a_gif_inside_an_imported_file_lands_with_its_frames() {
        use mastik_core::image::ImageSink;
        let mut sink = Decoded::default();
        let (id, _) = sink
            .place(moving_gif(), mastik_core::ImageFormat::Gif)
            .expect("placed");
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        app.adopt_decoded(sink);
        let frames = app.canvas.images().motion(&id).map(|m| m.frame_count());
        assert_eq!(frames, Some(2), "frames from the worker");
    }

    /// A PNG inside an imported file that declares itself a JPEG is stored as a
    /// PNG by both sinks: the bytes decide the format.
    /// flip: `Decoded::place` keeping the declared format → fails at "Decoded".
    #[test]
    fn a_misdeclared_picture_is_stored_as_its_bytes_say_by_both_sinks() {
        use mastik_core::ImageFormat;
        use mastik_core::image::ImageSink;
        let png = mastik_export::png::encode_rgba8(&[255; 16], 2, 2);
        let (_, decoded) = Decoded::default()
            .place(png.clone(), ImageFormat::Jpeg)
            .expect("placed");
        assert_eq!(decoded.format, ImageFormat::Png, "Decoded");
        let (_, pictures) = crate::import::foreign::Pictures
            .place(png, ImageFormat::Jpeg)
            .expect("placed");
        assert_eq!(pictures.format, ImageFormat::Png, "Pictures");
    }

    /// A video file past the size cap is refused from its length on disk,
    /// before it is read whole; the same length of anything else is read.
    ///
    /// flip: `read_path` without its cap → fails at "refused unread", the
    /// whole sparse gigabyte read.
    #[test]
    fn an_oversized_video_is_refused_before_it_is_read() {
        let dir = std::env::temp_dir().join(format!("mastik-big-video-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("long.mp4");
        let mut head = vec![0, 0, 0, 16];
        head.extend_from_slice(b"ftypisom\0\0\0\0");
        std::fs::write(&path, &head).unwrap();
        // Sparse, so the test spends no disk on it.
        let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.set_len(mastik_export::media::clip::MAX_SOURCE_BYTES + 1)
            .unwrap();
        drop(file);
        let got = read_path(&path, "long.mp4");
        let _ = std::fs::remove_dir_all(&dir);
        let Err(said) = got else {
            panic!("refused unread");
        };
        assert!(said.starts_with("“long.mp4” is 1"), "{said}");
    }

    /// A file whose head marks it as nothing a read takes is refused before it
    /// is read whole; the same bytes named as a picture are read, for the
    /// decoder to judge.
    ///
    /// flip: `read_path` without its sniff of the head → fails at "refused
    /// unread".
    #[test]
    fn a_file_of_no_kind_read_takes_is_refused_unread() {
        let dir = std::env::temp_dir().join(format!("mastik-no-kind-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let bytes = vec![b'x'; 4096];
        let (bin, png) = (dir.join("backup.bin"), dir.join("art.png"));
        std::fs::write(&bin, &bytes).unwrap();
        std::fs::write(&png, &bytes).unwrap();
        let (got, named) = (read_path(&bin, "backup.bin"), read_path(&png, "art.png"));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(
            got,
            Err(ImageRefusal::NotAnImage.message("backup.bin")),
            "refused unread"
        );
        assert_eq!(named.map(|b| b.len()), Ok(4096), "a picture's name is read");
    }

    /// A video dropped on bare canvas shows its placeholder centred on the
    /// drop point at the size it will land at, with its progress, only while
    /// it prepares; *Place image* shows none until the video is drawn.
    ///
    /// flip: `preparing_placeholders` not fitting the size (`fitted_at`) →
    /// fails at "fitted to the view".
    #[test]
    fn a_preparing_drop_shows_where_it_will_land() {
        use std::sync::atomic::Ordering;
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        app.canvas_px = (800, 600);
        let at = Point::new(40.0, 30.0);
        let preparing = Arc::new(Preparing::default());
        *preparing.size.lock().unwrap() = Some((4000, 3000));
        preparing.done.store(420, Ordering::Relaxed);
        let (_go, wait) = std::sync::mpsc::channel::<()>();
        let job = Job::spawn("test-import", &ctx, move || {
            let _ = wait.recv();
            Vec::new()
        });
        let tab = app.tabs.active;
        let door = Door::Drop {
            at: Some(at),
            alone: true,
        };
        app.imports
            .push(reading(tab, door, job, Arc::clone(&preparing)));
        assert!(app.preparing_placeholders().is_empty(), "not yet preparing");
        *preparing.name.lock().unwrap() = Some("hero.mp4".into());
        let shown = app.preparing_placeholders();
        let [p] = &shown[..] else {
            panic!("one placeholder");
        };
        assert_eq!(p.pct, 42);
        assert!((p.world.center() - at).hypot() < 1e-6, "on the drop point");
        let view = app.session.camera.viewport(app.canvas_px).view;
        assert!(
            p.world.width() <= view.width() + 1e-6 && p.world.height() <= view.height() + 1e-6,
            "fitted to the view: {:?} in {view:?}",
            p.world
        );
        app.imports[0].door = Door::Place { spots: Vec::new() };
        assert!(
            app.preparing_placeholders().is_empty(),
            "Place, not yet drawn"
        );
    }

    /// An import whose tab closed is dropped unlanded and stops the video its
    /// worker prepares. flip: `Import` without its `Drop` → fails at "told to
    /// stop".
    #[test]
    fn an_import_dropped_with_its_tab_stops_its_video() {
        use std::sync::atomic::Ordering;
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let preparing = Arc::new(Preparing::default());
        *preparing.name.lock().unwrap() = Some("hero.mp4".into());
        let (_go, wait) = std::sync::mpsc::channel::<()>();
        let job = Job::spawn("test-import", &ctx, move || {
            let _ = wait.recv();
            Vec::new()
        });
        let gone = TabId::MAX;
        assert!(app.tabs.get(gone).is_none(), "the fixture: no such tab");
        let door = Door::Drop {
            at: None,
            alone: true,
        };
        app.imports
            .push(reading(Some(gone), door, job, Arc::clone(&preparing)));
        app.poll_imports();
        assert!(app.imports.is_empty(), "dropped with its tab");
        assert!(preparing.cancel.load(Ordering::Relaxed), "told to stop");
    }

    /// Two videos *Place image* is still preparing arm the Image tool with
    /// both once the first prepares. Each click marks where the next lands,
    /// the tool going down with the last; each placeholder stays on its spot,
    /// the second waiting, the first full once prepared, and both land on
    /// their spots in one step.
    ///
    /// flip: `spot_pending_video` putting the tool down on the first spot →
    /// fails at "the tool still holds the second".
    #[test]
    fn videos_drawn_while_they_prepare_land_where_they_were_drawn() {
        use crate::tools::Tool;
        use std::sync::atomic::Ordering;
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        app.canvas_px = (800, 600);
        let clip = |c: u8| {
            let colours = [[c, 40, 40]; 30];
            mastik_export::media::clip::solid((64, 48), 30, &colours).expect("a clip")
        };
        let (a, b) = (clip(200), clip(40));
        let preparing = Arc::new(Preparing::default());
        let theirs = Arc::clone(&preparing);
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let job = Job::spawn("test-import", &ctx, move || {
            let _ = wait.recv();
            vec![
                read_video(a, "a.mp4", &theirs),
                read_video(b, "b.mp4", &theirs),
            ]
        });
        let tab = app.tabs.active;
        let door = Door::Place { spots: Vec::new() };
        let mut import = reading(tab, door, job, Arc::clone(&preparing));
        import.videos = 2;
        app.imports.push(import);
        app.poll_imports();
        assert_eq!(app.pending_videos, 0, "not armed before it prepares");
        // The first video prepares, as `read_video` would say.
        *preparing.size.lock().unwrap() = Some((64, 48));
        *preparing.name.lock().unwrap() = Some("a.mp4".into());
        preparing.videos.store(1, Ordering::Release);
        app.poll_imports();
        assert!(
            app.pending_videos == 2 && app.tool == Tool::Image,
            "armed with both while the first prepares"
        );
        let (at_a, at_b) = (Point::new(100.0, 80.0), Point::new(300.0, 200.0));
        app.place_image_at(at_a);
        assert!(
            app.pending_videos == 1 && app.tool == Tool::Image,
            "the tool still holds the second"
        );
        app.place_image_at(at_b);
        assert!(
            app.pending_videos == 0 && app.tool == Tool::Select,
            "the tool is put down with the last"
        );
        let shown = app.preparing_placeholders();
        let [first, second] = &shown[..] else {
            panic!("a placeholder on each spot");
        };
        assert!(!first.queued && second.queued, "the second waits its turn");
        let spots = [first.world, second.world];
        assert!(
            (spots[0].center() - at_a).hypot() < 1e-6,
            "on the first click"
        );
        assert!(
            (spots[1].center() - at_b).hypot() < 1e-6,
            "on the second click"
        );
        // The first is prepared and the second begins: the first stays, full.
        preparing.finished.store(1, Ordering::Release);
        preparing.videos.store(2, Ordering::Release);
        let shown = app.preparing_placeholders();
        assert!(
            shown.len() == 2 && shown[0].done == 1.0 && !shown[1].queued,
            "the first stays up, full, while the second prepares"
        );
        // The worker prepares both itself from here.
        *preparing.name.lock().unwrap() = None;
        preparing.videos.store(0, Ordering::Release);
        preparing.finished.store(0, Ordering::Release);
        go.send(()).unwrap();
        app.settle_imports();
        let ids = app.session.selection.ids().to_vec();
        assert_eq!(ids.len(), 2, "both placed and selected");
        for (id, spot) in ids.iter().zip(spots) {
            let bounds = app.session.resolved.world_bounds(*id).expect("bounds");
            assert!(
                (bounds.origin() - spot.origin()).hypot() < 1e-6
                    && (bounds.size() - spot.size()).to_vec2().hypot() < 1e-6,
                "landed on its spot: {bounds:?} vs {spot:?}"
            );
        }
        assert_eq!(app.session.status().text, "Placed 2 videos");
        assert!(app.session.undo(), "one step");
        assert!(
            ids.iter().all(|id| app.session.doc.get(*id).is_none()),
            "both undone together"
        );
    }

    /// A *Place image* import of one video, its worker held, armed as soon as
    /// the frame loop polls it.
    fn armed_place(app: &mut MastikApp, ctx: &egui::Context) -> std::sync::mpsc::Sender<()> {
        use std::sync::atomic::Ordering;
        let preparing = Arc::new(Preparing::default());
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let job = Job::spawn("test-import", ctx, move || {
            let _ = wait.recv();
            Vec::new()
        });
        let door = Door::Place { spots: Vec::new() };
        let mut import = reading(app.tabs.active, door, job, Arc::clone(&preparing));
        import.videos = 1;
        app.imports.push(import);
        *preparing.size.lock().unwrap() = Some((64, 48));
        *preparing.name.lock().unwrap() = Some("v.mp4".into());
        preparing.videos.store(1, Ordering::Release);
        app.poll_imports();
        go
    }

    /// The Image tool holds the import that armed it: a spot drawn goes to that
    /// import's video, not to an earlier import armed before the tool was put
    /// down, and another tab puts the tool down rather than holding a video it
    /// cannot place there.
    ///
    /// flip: `pending_video_import` taking any import still owed a spot →
    /// fails at "the spot goes to the second import"; `poll_imports` keeping the
    /// tool over another tab → fails at "another tab puts the tool down".
    #[test]
    fn the_image_tool_holds_the_import_that_armed_it() {
        use crate::tools::Tool;
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        app.canvas_px = (800, 600);
        let _first = armed_place(&mut app, &ctx);
        assert_eq!(app.tool, Tool::Image, "the first import armed the tool");
        app.choose_tool(Tool::Select);
        let _second = armed_place(&mut app, &ctx);
        assert!(
            app.tool == Tool::Image && app.pending_videos == 1,
            "the second import armed it again"
        );
        app.place_image_at(Point::new(100.0, 80.0));
        let spots = |i: &Import| match &i.door {
            Door::Place { spots } => spots.len(),
            _ => 0,
        };
        assert_eq!(
            (spots(&app.imports[0]), spots(&app.imports[1])),
            (0, 1),
            "the spot goes to the second import"
        );

        let _third = armed_place(&mut app, &ctx);
        assert_eq!(app.tool, Tool::Image, "the third armed it");
        app.tab_for_adopting(None);
        app.poll_imports();
        assert!(
            app.tool == Tool::Select && app.pending_videos == 0,
            "another tab puts the tool down"
        );
    }

    /// The placeholder of each video in one import shows that video's frame:
    /// the first keeps its own once the second's arrives, since a drawn
    /// video's placeholder stays up until the import lands, and a video with
    /// no frame yet shows none rather than the last one's.
    ///
    /// flip: `poll_imports` clearing every frame before keeping the new one →
    /// fails at "the first video's frame kept".
    #[test]
    fn each_video_of_an_import_shows_its_own_frame() {
        use std::sync::atomic::Ordering;
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let preparing = Arc::new(Preparing::default());
        let _ = preparing.ctx.set(ctx.clone());
        let (_go, wait) = std::sync::mpsc::channel::<()>();
        let job = Job::spawn("test-import", &ctx, move || {
            let _ = wait.recv();
            Vec::new()
        });
        let tab = app.tabs.active;
        let door = Door::Drop {
            at: None,
            alone: true,
        };
        app.imports
            .push(reading(tab, door, job, Arc::clone(&preparing)));
        let frame = |w: usize, h: usize| egui::ColorImage::filled([w, h], egui::Color32::RED);
        let shown = |app: &MastikApp, n: u32| {
            (app.imports[0].firsts.iter())
                .find(|(_, of)| *of == n)
                .map(|(t, _)| t.resolution())
        };
        let video = |n: u32, image: Option<egui::ColorImage>| {
            preparing.videos.store(n, Ordering::Release);
            *preparing.first.lock().unwrap() = image.map(|i| (i, n));
        };
        video(1, Some(frame(4, 2)));
        app.poll_imports();
        assert_eq!(shown(&app, 1), Some([4, 2]), "the first video's frame");
        video(2, Some(frame(2, 4)));
        app.poll_imports();
        assert_eq!(shown(&app, 2), Some([2, 4]), "the second video's frame");
        assert_eq!(shown(&app, 1), Some([4, 2]), "the first video's frame kept");
        video(3, None);
        app.poll_imports();
        assert_eq!(shown(&app, 3), None, "no frame yet, not the last one's");
    }

    /// A video brought in while another prepares is refused, saying so; the
    /// next one, once that is done, prepares.
    ///
    /// flip: `read_video` without its `busy` check → fails at "refused".
    #[test]
    fn a_second_video_waits_for_the_first() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let colours = [[200u8, 40, 40]; 30];
        let clip = mastik_export::media::clip::solid((64, 48), 30, &colours).expect("a clip");
        let drop = || Incoming {
            name: "clip.mp4".into(),
            bytes: Some(Arc::from(clip.clone())),
            path: None,
        };
        let door = Door::Drop {
            at: None,
            alone: true,
        };
        app.video_busy
            .store(true, std::sync::atomic::Ordering::Release);
        app.start_import(&ctx, vec![drop()], door.clone());
        app.settle_imports();
        assert_eq!(app.session.status().text, STILL_PREPARING, "refused");
        app.video_busy
            .store(false, std::sync::atomic::Ordering::Release);
        app.start_import(&ctx, vec![drop()], door);
        app.settle_imports();
        let status = app.session.status().text.clone();
        assert!(status.contains("Placed “clip.mp4”"), "{status}");
        assert!(
            !app.video_busy.load(std::sync::atomic::Ordering::Acquire),
            "cleared when done"
        );
    }
}
