//! PDFs from other producers as an import corpus (`tests/pdf-corpus/`): each
//! file's first page imported as the app imports it, drawn by the CPU backend,
//! compared with the picture poppler draws of it, and graded as `corpus` grades,
//! against `tests/pdf-corpus/grades.txt`.

use crate::corpus::{Difference, Grade, Graded, Pictures, hold_to_list};
use crate::report::Pair;
use mastik_core::kurbo::Rect;
use mastik_core::{Document, IdSource, Resolved};
use mastik_export::png::{RasterOpts, raster_region};
use std::collections::BTreeMap;
use std::path::Path;

fn folder() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/pdf-corpus")
}

/// `pdf`'s first page imported and drawn at a pixel per point, against
/// `reference`, straight RGBA8, with the two pictures if ours was drawn.
fn grade(pdf: Vec<u8>, reference: &image::RgbaImage) -> (Graded, Option<Pair>) {
    let drawn = std::panic::catch_unwind(|| {
        let import = mastik_export::pdf_in::import(pdf).ok()?;
        let page = import.pages.into_iter().next()?;
        let mut ids = IdSource::new(0x9DF);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let parent = doc.first_page();
        let out = mastik_core::svg_in::import(&page.svg, &mut ids, parent, 0, Some(&mut Pictures))
            .ok()?;
        doc.apply(&out.tx).ok()?;
        let notes = [out.skipped, out.approximated].concat();
        let res = Resolved::rebuild(&doc);
        // poppler draws a page on white.
        let opts = RasterOpts {
            scale: 1.0,
            background: Some(mastik_core::peniko::Color::WHITE),
            trim: false,
            pad_square: false,
        };
        let (w, h) = reference.dimensions();
        let view = Rect::new(0.0, 0.0, f64::from(w), f64::from(h));
        Some((raster_region(&doc, &res, &[out.root], view, &opts), notes))
    });
    match drawn {
        Err(_) => (Graded::undrawn(Grade::Crashed), None),
        Ok(None) => (Graded::undrawn(Grade::Refused), None),
        Ok(Some((raster, notes))) => {
            assert_eq!(
                (raster.width, raster.height),
                reference.dimensions(),
                "one frame for both"
            );
            let width = raster.width as usize;
            let difference = Difference::between(&raster.rgba, reference.as_raw(), width);
            let pair = Pair::of(reference.as_raw(), &raster.rgba, width);
            (Graded::drawn(difference, notes), Some(pair))
        }
    }
}

/// Every PDF in the corpus grades as `tests/pdf-corpus/grades.txt` says.
/// flip: a `noted` line deleted from the list → fails at "cases moved", that
/// file `pass → noted`.
#[test]
fn every_pdf_grades_as_listed() {
    let mut grades = BTreeMap::new();
    let mut pairs = BTreeMap::new();
    for e in std::fs::read_dir(folder()).expect("the corpus reads") {
        let p = e.expect("an entry").path();
        if p.extension().is_none_or(|x| x != "pdf") {
            continue;
        }
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        let reference = image::open(p.with_extension("png"))
            .unwrap_or_else(|e| panic!("{name} has a reference picture: {e}"))
            .to_rgba8();
        let pdf = std::fs::read(&p).expect("the PDF reads");
        let (graded, pair) = grade(pdf, &reference);
        pairs.extend(pair.map(|p| (name.clone(), p)));
        grades.insert(name, graded);
    }
    assert!(
        grades.len() >= 10,
        "the corpus was reached: {}",
        grades.len()
    );
    hold_to_list(
        &grades,
        &folder().join("grades.txt"),
        "# The PDF corpus as Mastik imports it: every file that does not pass,\n\
         # with its grade, the shares of its pixels that differ visibly and\n\
         # faintly, and what the import reported (`tests/all/corpus.rs`).\n",
        "pdf-corpus",
        |case| pairs.get(case).cloned(),
    );
}
