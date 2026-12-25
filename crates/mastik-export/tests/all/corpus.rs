//! What the import corpora share (`svg_suite`, `pdf_corpus`, `figma_corpus`): how
//! a case is graded against the picture another renderer drew of it, and the
//! checked-in list of grades the run is held to.
//!
//! A list names every case that does not pass, with its grade, how much of it
//! differs and what the import reported. A run fails when any of those moves either
//! way, so the list can only be tightened: a fix that makes a case pass removes its
//! line. `MASTIK_UPDATE_GOLDENS=1` rewrites the list; read what moved before
//! committing it.

use crate::report::{Pair, Report};
use mastik_core::image::{ImageEntry, ImageFormat, ImageId, ImageSink, ImageSource};
use std::collections::BTreeMap;
use std::path::Path;

/// A pixel differs visibly when a premultiplied channel moves by more than
/// this; antialiasing moves edges by more, but only along them.
const VISIBLE: u8 = 48;

/// The most of a case's pixels that may differ visibly for it to pass.
const PASS_SHARE: f64 = 0.01;

/// A pixel in a flat area differs faintly when a premultiplied channel moves by more
/// than this: two renderers draw one flat area within a few levels of each other.
const FAINT: u8 = 8;

/// The most of a case's pixels that may differ faintly for it to pass.
const PASS_FAINT_SHARE: f64 = 0.02;

/// How far a listed case's shares may drift, in points of a percent, before it has
/// moved: more than two machines' rasterizers differ by.
const DRIFT: f64 = 3.0;

/// How much of two pictures differs, as shares of their pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Difference {
    pub visible: f64,
    /// Visibly or faintly, so never less than `visible`.
    pub faint: f64,
}

impl Difference {
    /// A case with no picture of ours to compare.
    pub const WHOLE: Self = Self {
        visible: 1.0,
        faint: 1.0,
    };

    /// Between `a` and `b`, both straight RGBA8, `width` pixels wide.
    pub fn between(a: &[u8], b: &[u8], width: usize) -> Self {
        assert_eq!(a.len(), b.len(), "two pictures of one size");
        let share = |differs: Vec<bool>| {
            differs.iter().filter(|d| **d).count() as f64 / differs.len().max(1) as f64
        };
        let (visible, faint) = (visible(a, b, width), faint(a, b, width));
        let either = visible.iter().zip(&faint).map(|(v, f)| *v || *f).collect();
        Self {
            visible: share(visible),
            faint: share(either),
        }
    }

    /// Whether both shares are within the pass's, each limit times `slack`.
    fn within(self, slack: f64) -> bool {
        self.visible <= PASS_SHARE * slack && self.faint <= PASS_FAINT_SHARE * slack
    }

    pub fn passes(self) -> bool {
        self.within(1.0)
    }

    /// Both shares in whole percent, as a list writes them.
    fn percents(self) -> [f64; 2] {
        [self.visible, self.faint].map(|s| (s * 100.0).round())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Grade {
    /// Drawn alike, within the tolerance.
    Pass,
    /// Drawn differently, and the import says what it skipped or approximated.
    Noted,
    /// Drawn differently with no note: a reader bug, or a missing note.
    Silent,
    /// Drawn, but on no box the other picture's size fits, so not compared.
    Unframed,
    /// The import returned an error.
    Refused,
    /// The import or the render panicked.
    Crashed,
}

const GRADES: [Grade; 6] = [
    Grade::Pass,
    Grade::Noted,
    Grade::Silent,
    Grade::Unframed,
    Grade::Refused,
    Grade::Crashed,
];

impl Grade {
    pub fn word(self) -> &'static str {
        match self {
            Grade::Pass => "pass",
            Grade::Noted => "noted",
            Grade::Silent => "silent",
            Grade::Unframed => "unframed",
            Grade::Refused => "refused",
            Grade::Crashed => "crashed",
        }
    }
}

/// How one case graded.
#[derive(Clone, Debug)]
pub struct Graded {
    pub grade: Grade,
    pub difference: Difference,
    /// What the import reported skipped or approximated.
    pub notes: Vec<String>,
}

impl Graded {
    /// A drawn case, `notes` being what its import reported.
    pub fn drawn(difference: Difference, notes: Vec<String>) -> Self {
        let grade = match (difference.passes(), notes.is_empty()) {
            (true, _) => Grade::Pass,
            (false, false) => Grade::Noted,
            (false, true) => Grade::Silent,
        };
        Self {
            grade,
            difference,
            notes,
        }
    }

    /// A case with nothing to compare, `grade` saying why.
    pub fn undrawn(grade: Grade) -> Self {
        Self {
            grade,
            difference: Difference::WHOLE,
            notes: Vec::new(),
        }
    }

    /// The case's line in a list: `<grade> <visible>% <faint>% <case> | <notes>`.
    fn line(&self, case: &str) -> String {
        let [visible, faint] = self.difference.percents();
        let mut line = format!("{} {visible}% {faint}% {case}", self.grade.word());
        if !self.notes.is_empty() {
            line.push_str(" | ");
            line.push_str(&self.notes.join("; "));
        }
        line
    }
}

/// A list's line, read back.
struct Listed<'a> {
    case: &'a str,
    grade: Grade,
    percents: [f64; 2],
    notes: &'a str,
}

fn listed(line: &str) -> Listed<'_> {
    let read = || {
        let (word, rest) = line.split_once(' ')?;
        let (visible, rest) = rest.split_once("% ")?;
        let (faint, rest) = rest.split_once("% ")?;
        let (case, notes) = rest.split_once(" | ").unwrap_or((rest, ""));
        Some(Listed {
            case,
            grade: GRADES.into_iter().find(|g| g.word() == word)?,
            percents: [visible.parse().ok()?, faint.parse().ok()?],
            notes,
        })
    };
    read().unwrap_or_else(|| panic!("`<grade> <visible>% <faint>% <case> | <notes>`: {line}"))
}

/// Why `got` is not what the list says of it, or `None` when it is. A case
/// the list does not name passed.
fn moved(got: &Graded, want: Option<&Listed>) -> Option<String> {
    let was = want.map_or(Grade::Pass, |w| w.grade);
    let percent = |s: f64| s * 100.0;
    let shares = format!(
        "{:.1}% of pixels differ, {:.1}% faintly",
        percent(got.difference.visible),
        percent(got.difference.faint)
    );
    if got.grade != was {
        // A case near the line may land either side of it on another machine's
        // rasterizer, so it has not moved.
        let drawn = |g: Grade| matches!(g, Grade::Noted | Grade::Silent);
        let crossed =
            (got.grade == Grade::Pass && drawn(was)) || (was == Grade::Pass && drawn(got.grade));
        if crossed && got.difference.within(1.5) && !got.difference.within(0.5) {
            return None;
        }
        let way = if got.grade < was { "better" } else { "worse" };
        return Some(format!(
            "{} → {} ({way}; {shares})",
            was.word(),
            got.grade.word()
        ));
    }
    let want = want?;
    let drifts = [got.difference.visible, got.difference.faint]
        .into_iter()
        .zip(want.percents)
        .map(|(now, then)| percent(now) - then)
        .find(|d| d.abs() > DRIFT);
    if let Some(d) = drifts {
        let way = if d < 0.0 { "better" } else { "worse" };
        let [visible, faint] = want.percents;
        return Some(format!(
            "still {}, {way} ({shares}; listed {visible}% and {faint}%)",
            was.word()
        ));
    }
    let notes = got.notes.join("; ");
    (notes != want.notes).then(|| {
        format!(
            "still {}, but reported \"{notes}\" where the list says \"{}\"",
            was.word(),
            want.notes
        )
    })
}

/// Which pixels differ visibly between `a` and `b`, both straight RGBA8, `width`
/// pixels wide. A pixel differs when no pixel of the other picture within one
/// step of it (its 3×3 neighbourhood) is within `VISIBLE` on every premultiplied
/// channel, either way round: two rasterizers place an antialiased edge up to a
/// pixel apart, and a moved or missing shape moves far more than a pixel.
pub fn visible(a: &[u8], b: &[u8], width: usize) -> Vec<bool> {
    let (a, b) = (premultiplied(a), premultiplied(b));
    let matched = |from: &[[u8; 4]], to: &[[u8; 4]], i: usize| {
        around(i, width, to.len()).any(|j| near(&from[i], &to[j], VISIBLE))
    };
    (0..a.len())
        .map(|i| !matched(&a, &b, i) || !matched(&b, &a, i))
        .collect()
}

/// Which pixels differ faintly between `a` and `b`: ones inside a flat area in both
/// pictures (within `FAINT` of all their neighbours) more than `FAINT` apart. An
/// antialiased edge is flat in neither, so this sees a pale layer that is missing
/// and not how two rasterizers cover an edge.
fn faint(a: &[u8], b: &[u8], width: usize) -> Vec<bool> {
    let (a, b) = (premultiplied(a), premultiplied(b));
    let flat =
        |p: &[[u8; 4]], i: usize| around(i, width, p.len()).all(|j| near(&p[i], &p[j], FAINT));
    (0..a.len())
        .map(|i| !near(&a[i], &b[i], FAINT) && flat(&a, i) && flat(&b, i))
        .collect()
}

/// Whether every channel of `p` and `q` is within `tolerance`.
fn near(p: &[u8; 4], q: &[u8; 4], tolerance: u8) -> bool {
    p.iter().zip(q).all(|(m, n)| m.abs_diff(*n) <= tolerance)
}

/// Pixel `i` and its neighbours, in a picture `width` wide of `len` pixels.
fn around(i: usize, width: usize, len: usize) -> impl Iterator<Item = usize> {
    let (x, y, height) = (i % width, i / width, len / width);
    (y.saturating_sub(1)..=(y + 1).min(height - 1)).flat_map(move |yy| {
        (x.saturating_sub(1)..=(x + 1).min(width - 1)).map(move |xx| yy * width + xx)
    })
}

/// Straight RGBA8 as premultiplied pixels.
fn premultiplied(rgba: &[u8]) -> Vec<[u8; 4]> {
    let pre = |p: &[u8; 4]| {
        let a = u16::from(p[3]);
        [
            ((u16::from(p[0]) * a + 127) / 255) as u8,
            ((u16::from(p[1]) * a + 127) / 255) as u8,
            ((u16::from(p[2]) * a + 127) / 255) as u8,
            p[3],
        ]
    };
    rgba.as_chunks::<4>().0.iter().map(pre).collect()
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

/// Holds `grades` to the list at `list`, or rewrites the list under
/// `MASTIK_UPDATE_GOLDENS=1`. `header` heads a rewritten list. A case that moved is
/// shown on the failure page `report`, by the pictures `pair_of` answers for it
/// (none for a case that was not drawn).
pub fn hold_to_list(
    grades: &BTreeMap<String, Graded>,
    list: &Path,
    header: &str,
    report: &str,
    pair_of: impl Fn(&str) -> Option<Pair>,
) {
    let mut report = Report::new(report);
    if std::env::var("MASTIK_UPDATE_GOLDENS").is_ok_and(|v| v == "1") {
        let mut out = String::from(header);
        for (case, got) in grades.iter().filter(|(_, g)| g.grade != Grade::Pass) {
            out.push_str(&got.line(case));
            out.push('\n');
        }
        std::fs::write(list, out).expect("write the list");
        return;
    }
    let text = std::fs::read_to_string(list).unwrap_or_default();
    let want: BTreeMap<&str, Listed> = text
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .map(listed)
        .map(|l| (l.case, l))
        .collect();
    let mut all = Vec::new();
    for (case, got) in grades {
        if let Some(why) = moved(got, want.get(case.as_str())) {
            if let Some(pair) = pair_of(case) {
                report.add(case, &why, &pair, visible);
            }
            all.push(format!("{case}: {why}"));
        }
    }
    for case in want.keys().filter(|c| !grades.contains_key(**c)) {
        all.push(format!("{case}: listed, but not a case"));
    }
    let counts: Vec<String> = GRADES
        .iter()
        .map(|g| {
            let n = grades.values().filter(|x| x.grade == *g).count();
            format!("{} {n}", g.word())
        })
        .collect();
    let pictures = report.finish();
    assert!(
        all.is_empty(),
        "{} cases moved against {} ({}):\n{}\n\
         If intended, regenerate with MASTIK_UPDATE_GOLDENS=1 and read the diff.{pictures}",
        all.len(),
        list.display(),
        counts.join(", "),
        all.join("\n")
    );
}

/// A flat fill too faint to differ visibly still fails a case when it is missing,
/// and an edge moved by a pixel does not.
/// flip: `Difference::within` not asking `faint` → fails at the missing fill.
#[test]
fn a_faint_layer_that_is_missing_does_not_pass() {
    const W: usize = 40;
    let picture = |alpha_at: &dyn Fn(usize) -> u8| -> Vec<u8> {
        (0..W * W)
            .flat_map(|i| [0, 0, 0, alpha_at(i % W)])
            .collect()
    };
    let nothing = picture(&|_| 0);
    let faint = picture(&|x| if x < 20 { 26 } else { 0 });
    let missing = Difference::between(&faint, &nothing, W);
    assert_eq!((missing.visible, missing.faint > 0.4), (0.0, true));
    assert!(!missing.passes(), "half the picture at 10%");
    let edge = |at: usize| picture(&|x| if x < at { 255 } else { 0 });
    assert!(Difference::between(&edge(20), &edge(21), W).passes());
}

/// A listed case that gets worse without changing grade has moved, and so has one
/// whose notes change; one within the drift has not.
/// flip: `moved` answering `None` for an unchanged grade → fails at the drift.
#[test]
fn a_listed_case_is_held_to_its_share_and_notes() {
    let got = |visible: f64, note: &str| {
        let difference = Difference {
            visible,
            faint: 0.5,
        };
        Graded::drawn(difference, vec![note.to_owned()])
    };
    let line = got(0.10, "pattern").line("a/b.svg");
    let want = listed(&line);
    assert_eq!(line, "noted 10% 50% a/b.svg | pattern");
    assert_eq!(moved(&got(0.12, "pattern"), Some(&want)), None, "drift");
    assert!(moved(&got(0.20, "pattern"), Some(&want)).is_some(), "worse");
    assert!(
        moved(&got(0.02, "pattern"), Some(&want)).is_some(),
        "better"
    );
    assert!(moved(&got(0.10, "filter"), Some(&want)).is_some(), "note");
}
