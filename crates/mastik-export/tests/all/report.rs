//! The pictures behind a failed picture test: what was expected, what was drawn
//! and where they differ, as one HTML page under `target/tmp/failures/<name>/`.
//! CI uploads that folder from a red run.

use image::{Rgba, RgbaImage};
use std::path::{Path, PathBuf};

/// The picture a case is held to and the one drawn of it.
#[derive(Clone)]
pub struct Pair {
    pub expected: RgbaImage,
    pub actual: RgbaImage,
}

impl Pair {
    /// From straight RGBA8 bytes, both `width` pixels wide.
    pub fn of(expected: &[u8], actual: &[u8], width: usize) -> Self {
        let picture = |p: &[u8]| {
            let height = p.len() / 4 / width.max(1);
            RgbaImage::from_raw(width as u32, height as u32, p.to_vec()).expect("whole rows")
        };
        Self {
            expected: picture(expected),
            actual: picture(actual),
        }
    }
}

/// `actual` as a faint grey ghost with every pixel `differs` names in red.
fn marked(actual: &RgbaImage, differs: &[bool]) -> RgbaImage {
    let mut out = actual.clone();
    for (p, off) in out.pixels_mut().zip(differs) {
        let [r, g, b, a] = p.0.map(u32::from);
        // On white, then a quarter of the way there from its grey.
        let grey = (r * 299 + g * 587 + b * 114) / 1000;
        let ghost = 255 - (255 - grey) * a / 255 / 4;
        *p = match off {
            true => Rgba([230, 0, 40, 255]),
            false => Rgba([ghost as u8, ghost as u8, ghost as u8, 255]),
        };
    }
    out
}

fn escaped(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// A failed test's page as it is built, one section per failed case.
pub struct Report {
    dir: PathBuf,
    sections: Vec<String>,
}

impl Report {
    /// An empty report named `name`, any earlier run's removed, so a page on disk
    /// is always the last run's.
    pub fn new(name: &str) -> Self {
        Self::at(
            Path::new(env!("CARGO_TARGET_TMPDIR"))
                .join("failures")
                .join(name),
        )
    }

    fn at(dir: PathBuf) -> Self {
        let _ = std::fs::remove_dir_all(&dir);
        Self {
            dir,
            sections: Vec::new(),
        }
    }

    /// Adds a case: `why` it failed and its pictures. `differs` answers each
    /// pixel of a pair of one size; a pair of two sizes gets no difference.
    pub fn add(
        &mut self,
        case: &str,
        why: &str,
        pair: &Pair,
        differs: impl FnOnce(&[u8], &[u8], usize) -> Vec<bool>,
    ) {
        let (want, got) = (&pair.expected, &pair.actual);
        let mut shown = vec![("expected", want.clone()), ("actual", got.clone())];
        if want.dimensions() == got.dimensions() {
            let off = differs(want.as_raw(), got.as_raw(), want.width() as usize);
            shown.push(("difference", marked(got, &off)));
        }
        std::fs::create_dir_all(&self.dir).expect("the report's folder");
        let n = self.sections.len() + 1;
        let figures: String = shown
            .iter()
            .map(|(what, picture)| {
                let file = format!("{n}-{what}.png");
                let (w, h) = picture.dimensions();
                let png = mastik_export::png::encode_rgba8(picture.as_raw(), w, h);
                std::fs::write(self.dir.join(&file), png).expect("write a picture");
                format!(
                    "<figure><img src=\"{file}\"><figcaption>{what}, {w} × {h}</figcaption></figure>"
                )
            })
            .collect();
        self.sections.push(format!(
            "<section><h2>{}</h2><p>{}</p><div>{figures}</div></section>\n",
            escaped(case),
            escaped(why)
        ));
    }

    /// Writes the page and answers the line a failure message ends with; empty
    /// when no case had pictures.
    pub fn finish(self) -> String {
        if self.sections.is_empty() {
            return String::new();
        }
        let page = self.dir.join("index.html");
        let html = format!(
            "<!doctype html><meta charset=\"utf-8\"><title>Picture failures</title>\n\
             <style>body{{font:14px system-ui;margin:24px;background:#fff;color:#111}}\
             h2{{font-size:15px;margin:32px 0 4px}}p{{margin:0 0 8px}}\
             div{{display:flex;flex-wrap:wrap;gap:16px}}figure{{margin:0}}\
             img{{max-width:100%;border:1px solid #ccc;\
             background:repeating-conic-gradient(#ddd 0 25%,#fff 0 50%) 0 0/16px 16px}}</style>\n{}",
            self.sections.concat()
        );
        std::fs::write(&page, html).expect("write the page");
        format!("\nThe pictures are at {}.", page.display())
    }
}

/// A case's page holds its three pictures, the difference red only where the
/// two differ, and a new report of the same name starts empty.
/// flip: `marked` with its two arms swapped → fails at the red pixel.
#[test]
fn a_report_shows_where_two_pictures_differ() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("report-test");
    let white = [255u8; 16];
    let mut moved = white;
    moved[4..8].copy_from_slice(&[0, 0, 0, 255]);
    let mut report = Report::at(dir.clone());
    report.add(
        "a <case>",
        "it moved",
        &Pair::of(&white, &moved, 2),
        |a, b, _| a.chunks(4).zip(b.chunks(4)).map(|(p, q)| p != q).collect(),
    );
    assert!(report.finish().contains("index.html"));

    let html = std::fs::read_to_string(dir.join("index.html")).unwrap();
    assert!(html.contains("a &lt;case&gt;") && html.contains("it moved"));
    for what in ["expected", "actual", "difference"] {
        assert!(html.contains(&format!("1-{what}.png")), "{what}");
    }
    let diff = image::open(dir.join("1-difference.png"))
        .unwrap()
        .to_rgba8();
    assert_eq!(diff.get_pixel(1, 0).0, [230, 0, 40, 255], "the moved pixel");
    assert_eq!(diff.get_pixel(0, 0).0, [255; 4], "a still one");

    assert_eq!(Report::at(dir.clone()).finish(), "", "nothing to show");
    assert!(!dir.exists(), "the earlier page is gone");
}
