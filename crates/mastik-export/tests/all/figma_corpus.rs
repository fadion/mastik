//! Figma files captured with Figma's own picture of each top-level frame
//! (`tests/figma-corpus/<case>/`, made by `mastik-app`'s ignored `capture_figma`).
//! Each file is read by `mastik_core::figma_in`, each frame drawn by the CPU
//! backend on the box Figma drew, and graded as `corpus` grades against
//! `tests/figma-corpus/grades.txt`.
//!
//! A frame is noted when the read reported anything, or when its file asks for a
//! font other than the bundled Inter, which is the only one the core shapes with.

use crate::corpus::{Difference, Grade, Graded, Pictures, hold_to_list};
use crate::report::Pair;
use mastik_core::foreign::Archive;
use mastik_core::kurbo::Rect;
use mastik_core::{Document, IdSource, NodeId, Resolved};
use mastik_export::png::{RasterOpts, raster_region};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn folder() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/figma-corpus")
}

/// A captured case, read entry by entry as the app reads a fetch.
struct Case(PathBuf);

impl Archive for Case {
    fn entry(&mut self, name: &str) -> Option<Vec<u8>> {
        std::fs::read(self.0.join(name)).ok()
    }
}

/// The top-level frame `frame` records: on its page, the `nth` of that name.
fn frame_of(doc: &Document, frame: &Value) -> Option<NodeId> {
    let page = doc.pages().get(frame["page"].as_u64()? as usize)?.id;
    let name = frame["name"].as_str()?;
    doc.get(page)?
        .children()
        .iter()
        .copied()
        .filter(|&id| doc.get(id).is_some_and(|n| n.name() == name))
        .nth(frame["nth"].as_u64()? as usize)
}

/// `a` (`aw` wide) and `b` (`bw` wide) cut to the size they share, so a
/// rounding of the box by a pixel does not fail a frame.
fn shared(a: &[u8], aw: usize, b: &[u8], bw: usize) -> (Vec<u8>, Vec<u8>, usize) {
    let (ah, bh) = (a.len() / 4 / aw.max(1), b.len() / 4 / bw.max(1));
    let (w, h) = (aw.min(bw), ah.min(bh));
    let cut = |p: &[u8], pw: usize| {
        (0..h)
            .flat_map(|y| p[y * pw * 4..(y * pw + w) * 4].iter().copied())
            .collect::<Vec<u8>>()
    };
    (cut(a, aw), cut(b, bw), w)
}

/// Every frame of `dir`'s case, by `<case>/<frame name>#<nth>`, with its grade
/// and, for a frame that was drawn, its two pictures.
fn grade_case(
    dir: &Path,
    grades: &mut BTreeMap<String, Graded>,
    pairs: &mut BTreeMap<String, Pair>,
) {
    let case = dir.file_name().unwrap().to_string_lossy().into_owned();
    let list: Vec<Value> =
        serde_json::from_slice(&std::fs::read(dir.join("renders.json")).expect("renders.json"))
            .expect("renders.json is JSON");
    let mut ids = IdSource::new(0xF16);
    let read = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        mastik_core::figma_in::read(&mut Case(dir.to_path_buf()), &mut ids, &mut Pictures).ok()
    }));
    for frame in &list {
        let key = format!(
            "{case}/{}#{}",
            frame["name"].as_str().unwrap_or_default(),
            frame["nth"]
        );
        // A frame Figma drew no picture of has nothing to compare.
        let Some(render) = frame["render"].as_str() else {
            continue;
        };
        let (graded, pair) = match &read {
            Err(_) => (Graded::undrawn(Grade::Crashed), None),
            Ok(None) => (Graded::undrawn(Grade::Refused), None),
            Ok(Some(read)) => grade_frame(dir, read, frame, render),
        };
        pairs.extend(pair.map(|p| (key.clone(), p)));
        grades.insert(key, graded);
    }
}

/// One frame drawn on the box Figma drew it on, against `render`, Figma's picture.
fn grade_frame(
    dir: &Path,
    read: &mastik_core::figma_in::Read,
    frame: &Value,
    render: &str,
) -> (Graded, Option<Pair>) {
    let reference = image::open(dir.join(render))
        .expect("Figma's picture")
        .to_rgba8();
    let Some(id) = frame_of(&read.doc, frame) else {
        return (Graded::undrawn(Grade::Silent), None);
    };
    let b = &frame["box"];
    let view = Rect::from_origin_size(
        (
            b["x"].as_f64().unwrap_or(0.0),
            b["y"].as_f64().unwrap_or(0.0),
        ),
        (
            b["width"].as_f64().unwrap_or(1.0),
            b["height"].as_f64().unwrap_or(1.0),
        ),
    );
    let res = Resolved::rebuild(&read.doc);
    let opts = RasterOpts {
        scale: f64::from(reference.width()) / view.width().max(1.0),
        background: None,
        trim: false,
        pad_square: false,
    };
    let ours = raster_region(&read.doc, &res, &[id], view, &opts);
    let (a, b, w) = shared(
        &ours.rgba,
        ours.width as usize,
        reference.as_raw(),
        reference.width() as usize,
    );
    let fonts = read.families.keys().filter(|f| *f != "Inter");
    let rows = read.report.iter().map(|u| u.what);
    let notes = rows
        .filter(|what| !NOT_DRAWN.contains(what))
        .map(str::to_owned)
        .chain(fonts.map(|f| format!("{f} (drawn in Inter)")))
        .collect();
    let difference = Difference::between(&a, &b, w);
    (Graded::drawn(difference, notes), Some(Pair::of(&b, &a, w)))
}

/// Report rows about what a frame does not draw: names, exports, prototype
/// links, and bound variables, whose values come in. The report is the file's,
/// not a frame's, so any other row notes every frame; one of these would leave
/// no frame able to grade silent.
const NOT_DRAWN: &[&str] = &[
    "Colour names used twice",
    "Style names used twice",
    "Export formats Mastik lacks",
    "Export names without their scale",
    "Prototype interactions",
    "Prototype links to layers not brought in",
    "Overlay positions set by hand",
    "Variables",
];

/// Every captured Figma frame grades as `tests/figma-corpus/grades.txt` says.
#[test]
fn every_figma_frame_grades_as_listed() {
    let mut grades = BTreeMap::new();
    let mut pairs = BTreeMap::new();
    for e in std::fs::read_dir(folder()).expect("the corpus reads") {
        let dir = e.expect("an entry").path();
        if dir.join("renders.json").is_file() {
            grade_case(&dir, &mut grades, &mut pairs);
        }
    }
    assert!(!grades.is_empty(), "the corpus was reached");
    hold_to_list(
        &grades,
        &folder().join("grades.txt"),
        "# The Figma corpus as Mastik imports it: every frame that does not pass,\n\
         # with its grade, the shares of its pixels that differ visibly and\n\
         # faintly, and what the import reported (`tests/all/corpus.rs`).\n",
        "figma-corpus",
        |case| pairs.get(case).cloned(),
    );
}
