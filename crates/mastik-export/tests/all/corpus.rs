//! What the import corpora share (`svg_suite`, `pdf_corpus`): how a case is
//! graded against the picture another renderer drew of it, and the checked-in
//! list of grades the run is held to.
//!
//! A list names every case that does not pass, with its grade. A run fails when
//! any case's grade moves either way, so the list can only be tightened: a fix
//! that makes a case pass removes its line. `MASTIK_UPDATE_GOLDENS=1` rewrites
//! the list; read what moved before committing it.

use crate::report::{Pair, Report};
use mastik_core::image::{ImageEntry, ImageFormat, ImageId, ImageSink, ImageSource};
use std::collections::BTreeMap;
use std::path::Path;

/// A pixel differs visibly when a premultiplied channel moves by more than
/// this; antialiasing moves edges by more, but only along them.
pub const VISIBLE: u8 = 48;

/// The most of a case's pixels that may differ visibly for it to pass.
pub const PASS_SHARE: f64 = 0.01;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Grade {
    /// Drawn alike, within the tolerance.
    Pass,
    /// Drawn differently, and the import says what it skipped or approximated.
    Noted,
    /// Drawn differently with no note: a reader bug, or a missing note.
    Silent,
    /// The import returned an error.
    Refused,
    /// The import or the render panicked.
    Crashed,
}

const GRADES: [Grade; 5] = [
    Grade::Pass,
    Grade::Noted,
    Grade::Silent,
    Grade::Refused,
    Grade::Crashed,
];

impl Grade {
    pub fn word(self) -> &'static str {
        match self {
            Grade::Pass => "pass",
            Grade::Noted => "noted",
            Grade::Silent => "silent",
            Grade::Refused => "refused",
            Grade::Crashed => "crashed",
        }
    }

    /// A drawn case's grade: `share` of its pixels differ visibly, and `noted`
    /// says whether the import reported anything skipped or approximated.
    pub fn of(share: f64, noted: bool) -> Self {
        match (share <= PASS_SHARE, noted) {
            (true, _) => Grade::Pass,
            (false, true) => Grade::Noted,
            (false, false) => Grade::Silent,
        }
    }
}

/// The share of pixels that differ visibly between `a` and `b` (`visible`).
pub fn visible_share(a: &[u8], b: &[u8], width: usize) -> f64 {
    let differs = visible(a, b, width);
    differs.iter().filter(|d| **d).count() as f64 / differs.len().max(1) as f64
}

/// Which pixels differ visibly between `a` and `b`, both straight RGBA8, `width`
/// pixels wide. A pixel differs when no pixel of the other picture within one
/// step of it (its 3×3 neighbourhood) is within `VISIBLE` on every premultiplied
/// channel, either way round: two rasterizers place an antialiased edge up to a
/// pixel apart, and a moved or missing shape moves far more than a pixel.
pub fn visible(a: &[u8], b: &[u8], width: usize) -> Vec<bool> {
    let pre = |p: &[u8; 4]| {
        let a = u16::from(p[3]);
        [
            ((u16::from(p[0]) * a + 127) / 255) as u8,
            ((u16::from(p[1]) * a + 127) / 255) as u8,
            ((u16::from(p[2]) * a + 127) / 255) as u8,
            p[3],
        ]
    };
    let a: Vec<[u8; 4]> = a.as_chunks::<4>().0.iter().map(pre).collect();
    let b: Vec<[u8; 4]> = b.as_chunks::<4>().0.iter().map(pre).collect();
    assert_eq!(a.len(), b.len(), "two pictures of one size");
    let height = a.len() / width.max(1);
    let near = |p: &[u8; 4], q: &[u8; 4]| p.iter().zip(q).all(|(m, n)| m.abs_diff(*n) <= VISIBLE);
    // Whether `from[i]` finds a match in `to` around the same place.
    let matched = |from: &[[u8; 4]], to: &[[u8; 4]], i: usize| {
        let (x, y) = (i % width, i / width);
        (y.saturating_sub(1)..=(y + 1).min(height - 1)).any(|yy| {
            (x.saturating_sub(1)..=(x + 1).min(width - 1))
                .any(|xx| near(&from[i], &to[yy * width + xx]))
        })
    };
    (0..a.len())
        .map(|i| !matched(&a, &b, i) || !matched(&b, &a, i))
        .collect()
}

/// Pictures an import places, embedded at their decoded size.
pub struct Pictures;

impl ImageSink for Pictures {
    fn place(&mut self, bytes: Vec<u8>, format: ImageFormat) -> Option<(ImageId, ImageEntry)> {
        let (width, height) = image::load_from_memory(&bytes)
            .ok()?
            .into_rgba8()
            .dimensions();
        Some((
            ImageId(format!("corpus:{}:{}", bytes.len(), width)),
            ImageEntry {
                source: ImageSource::Embedded(bytes.into()),
                format,
                width,
                height,
            },
        ))
    }
}

/// Holds `grades` (each case's grade and differing share) to the list at
/// `list`, or rewrites the list under `MASTIK_UPDATE_GOLDENS=1`. `header` heads a
/// rewritten list. A case that moved is shown on the failure page `report`, by
/// the pictures `pair_of` answers for it (none for a case that was not drawn).
pub fn hold_to_list(
    grades: &BTreeMap<String, (Grade, f64)>,
    list: &Path,
    header: &str,
    report: &str,
    pair_of: impl Fn(&str) -> Option<Pair>,
) {
    let mut report = Report::new(report);
    if std::env::var("MASTIK_UPDATE_GOLDENS").is_ok_and(|v| v == "1") {
        let mut out = String::from(header);
        for (case, (g, _)) in grades {
            if *g != Grade::Pass {
                out.push_str(&format!("{} {case}\n", g.word()));
            }
        }
        std::fs::write(list, out).expect("write the list");
        return;
    }
    let text = std::fs::read_to_string(list).unwrap_or_default();
    let want: BTreeMap<&str, Grade> = text
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .map(|l| {
            let (word, case) = l.split_once(' ').expect("`<grade> <case>`");
            let g = GRADES
                .into_iter()
                .find(|g| g.word() == word)
                .unwrap_or_else(|| panic!("unknown grade {word}"));
            (case, g)
        })
        .collect();
    let mut moved = Vec::new();
    for (case, (got, share)) in grades {
        let was = want.get(case.as_str()).copied().unwrap_or(Grade::Pass);
        // A case within half the pass share of the line may land either side
        // of it on another machine's rasterizer, so it has not moved.
        let drawn = |g: Grade| matches!(g, Grade::Noted | Grade::Silent);
        let borderline = (*got == Grade::Pass && drawn(was) || was == Grade::Pass && drawn(*got))
            && (share - PASS_SHARE).abs() <= PASS_SHARE * 0.5;
        if *got != was && !borderline {
            let way = if *got < was { "better" } else { "worse" };
            let why = format!(
                "{} → {} ({way}; {:.1}% of pixels differ)",
                was.word(),
                got.word(),
                share * 100.0
            );
            if let Some(pair) = pair_of(case) {
                report.add(case, &why, &pair, visible);
            }
            moved.push(format!("{case}: {why}"));
        }
    }
    for case in want.keys().filter(|c| !grades.contains_key(**c)) {
        moved.push(format!("{case}: listed, but not a case"));
    }
    let count = |g: Grade| grades.values().filter(|(x, _)| *x == g).count();
    let pictures = report.finish();
    assert!(
        moved.is_empty(),
        "{} cases moved against {} (pass {}, noted {}, silent {}, refused {}, crashed {}):\n{}\n\
         If intended, regenerate with MASTIK_UPDATE_GOLDENS=1 and read the diff.{pictures}",
        moved.len(),
        list.display(),
        count(Grade::Pass),
        count(Grade::Noted),
        count(Grade::Silent),
        count(Grade::Refused),
        count(Grade::Crashed),
        moved.join("\n")
    );
}
