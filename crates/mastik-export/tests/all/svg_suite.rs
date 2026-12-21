//! resvg's SVG test suite as an import corpus: some 1,700 small files, each
//! with the picture resvg draws of it. Each case is imported by
//! `mastik_core::svg_in`, drawn by the CPU backend, compared with that picture
//! and graded as `corpus` grades, against `tests/svg-suite.txt`.
//!
//! The suite is fetched, not committed, so the test is ignored by default:
//! `sh crates/mastik-export/tests/fetch-svg-suite.sh`, then
//! `cargo test -p mastik-export --release --test all svg_suite -- --ignored`.

use crate::corpus::{Grade, Pictures, hold_to_list, visible_share};
use mastik_core::kurbo::Rect;
use mastik_core::{Document, IdSource, Resolved};
use mastik_export::png::{Raster, viewport_at};
use mastik_render::{RenderOverrides, VelloCpuRenderer};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Every case's `viewBox` is 200 units square, drawn by resvg at 300 pixels.
const VIEW: f64 = 200.0;
const PIXELS: u32 = 300;

fn suite_dir() -> PathBuf {
    let dir = std::env::var_os("MASTIK_SVG_SUITE").map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/svg-suite"),
        PathBuf::from,
    );
    let cases = dir.join("crates/resvg/tests/tests");
    assert!(
        cases.is_dir(),
        "resvg's suite is not at {}: run sh crates/mastik-export/tests/fetch-svg-suite.sh",
        cases.display()
    );
    cases
}

/// Every case under `dir`, by its path from there with `/` separators.
fn cases(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).expect("the suite reads") {
            let p = e.expect("an entry").path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "svg") {
                let rel = p.strip_prefix(dir).expect("under the suite");
                out.push(rel.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    out.sort();
    out
}

/// One case imported and drawn: its grade and the share of pixels that differ.
/// `None` for a case resvg draws no picture of, which has nothing to compare.
fn grade(dir: &Path, case: &str) -> Option<(Grade, f64)> {
    let reference = image::open(dir.join(case).with_extension("png"))
        .ok()?
        .to_rgba8();
    if reference.dimensions() != (PIXELS, PIXELS) {
        return None;
    }
    let markup = std::fs::read_to_string(dir.join(case)).unwrap_or_default();
    let drawn = std::panic::catch_unwind(|| {
        let mut ids = IdSource::new(0x5u64);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let page = doc.first_page();
        let out =
            mastik_core::svg_in::import(&markup, &mut ids, page, 0, Some(&mut Pictures)).ok()?;
        doc.apply(&out.tx).ok()?;
        let noted = !out.skipped.is_empty() || !out.approximated.is_empty();
        let res = Resolved::rebuild(&doc);
        // Drawn unsnapped: resvg places edges exactly, and the half-pixel moves
        // of the app's snapping would fail every case on its one-unit frame alone.
        let mut exact = RenderOverrides::default();
        exact.set_exact(true);
        let vp = viewport_at(Rect::new(0.0, 0.0, VIEW, VIEW), f64::from(PIXELS) / VIEW);
        let mut images = mastik_export::media::feed::store();
        images.prepare(&doc);
        let (rgba, width, height) = VelloCpuRenderer::new().render_subtrees_with(
            &doc,
            &res,
            &vp,
            &images,
            &[out.root],
            &exact,
        );
        Some((
            Raster {
                rgba,
                width,
                height,
            },
            noted,
        ))
    });
    Some(match drawn {
        Err(_) => (Grade::Crashed, 1.0),
        Ok(None) => (Grade::Refused, 1.0),
        Ok(Some((raster, noted))) => {
            assert_eq!((raster.width, raster.height), (PIXELS, PIXELS), "{case}");
            let share = visible_share(&raster.rgba, reference.as_raw(), PIXELS as usize);
            (Grade::of(share, noted), share)
        }
    })
}

/// Every case of resvg's suite grades as `tests/svg-suite.txt` says.
#[test]
#[ignore = "needs resvg's suite: sh crates/mastik-export/tests/fetch-svg-suite.sh"]
fn svg_suite_grades_as_listed() {
    let dir = suite_dir();
    let all = cases(&dir);
    assert!(
        all.len() > 1000,
        "the suite was reached: {} cases",
        all.len()
    );
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    let chunk = all.len().div_ceil(threads);
    let grades: BTreeMap<String, (Grade, f64)> = std::thread::scope(|s| {
        let handles: Vec<_> = all
            .chunks(chunk)
            .map(|part| {
                let dir = &dir;
                s.spawn(move || {
                    part.iter()
                        .filter_map(|c| grade(dir, c).map(|g| (c.clone(), g)))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().expect("a grading thread"))
            .collect()
    });
    hold_to_list(
        &grades,
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/svg-suite.txt"),
        "# resvg's SVG test suite (v0.47.0) as Mastik imports it: every case that\n\
         # does not pass, with its grade (`tests/all/corpus.rs`).\n",
    );
}
