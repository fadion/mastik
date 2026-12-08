//! The row kit of the keyboard lists on a canvas card: the command palette's, the
//! command bar's, the script editor's lists and the library search's labels. A
//! row is a glyph column, a label with the query lit and a caption note; the card
//! ends in a [`footer_line`].

use crate::theme::{self, color};
use eframe::egui;
use std::ops::Range;

/// The field's height, the command bar's too.
pub(crate) const FIELD_H: f32 = 42.0;
/// A list row's height, the command bar's too.
pub(crate) const ROW_H: f32 = 30.0;
/// Between two list rows.
pub(crate) const ROW_GAP: f32 = 1.0;
/// A section label's height ([`section_label`]).
pub(crate) const SECTION_H: f32 = 24.0;
/// The footer's height, shared with the cheatsheet's and the command bar's.
pub(crate) const FOOTER_H: f32 = 30.0;
/// How far the footer's text sits above the footer's centre.
const FOOTER_TEXT_LIFT: f32 = 1.0;
/// The footer's text inset from the card's edges.
pub(crate) const FOOTER_INSET: f32 = 14.0;
/// A footer glyph's size (the command bar's error mark).
const FOOTER_GLYPH_PT: f32 = 13.0;
/// The list's inset inside the card, the command bar's too.
pub(crate) const PAD: f32 = 6.0;
/// A row's glyph centre, from the row's left edge.
pub(crate) const ROW_GLYPH_X: f32 = 8.0 + 8.0;
/// Where a row's label starts, from the row's left edge: past the glyph column.
pub(crate) const ROW_LABEL_X: f32 = 8.0 + 16.0 + 10.0;
/// A row's glyph size.
const ROW_GLYPH_PT: f32 = 15.0;
/// Between a row's label and its note, and before a chord chip.
const ROW_NOTE_GAP: f32 = 12.0;
/// The narrowest note worth showing cut: below this a row drops its note.
const ROW_NOTE_MIN: f32 = 40.0;
/// A list row's corner.
const ROW_RADIUS: u8 = 5;

/// The highlighted row's ground: the accent at 18%.
pub(crate) fn highlight_fill() -> egui::Color32 {
    color::accent_a(46)
}

/// A section's eyebrow, sat 5pt above the section's first row.
pub(crate) fn section_label(ui: &mut egui::Ui, title: &str) {
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), SECTION_H),
        egui::Sense::empty(),
    );
    crate::ui::paint_eyebrow(
        ui.painter(),
        egui::pos2(rect.left() + 8.0, rect.bottom() - 5.0),
        egui::Align2::LEFT_BOTTOM,
        title,
    );
}

/// `text` with `hits` in `hit`, for one row's label: one line, cut with an
/// ellipsis at the width [`row_texts`] gives it.
pub(crate) fn lit_label(
    text: &str,
    hits: &[Range<usize>],
    font: egui::FontId,
    base: egui::Color32,
    hit: egui::Color32,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let plain = egui::TextFormat::simple(font.clone(), base);
    let lit = egui::TextFormat::simple(font, hit);
    let mut at = 0;
    for r in hits {
        if r.start < at
            || r.end > text.len()
            || !text.is_char_boundary(r.start)
            || !text.is_char_boundary(r.end)
        {
            continue;
        }
        job.append(&text[at..r.start], 0.0, plain.clone());
        job.append(&text[r.clone()], 0.0, lit.clone());
        at = r.end;
    }
    job.append(&text[at..], 0.0, plain);
    job.wrap = egui::text::TextWrapping {
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('…'),
        ..Default::default()
    };
    job
}

/// A list row's ground while it is the highlighted one: the accent wash, or a
/// neutral one on a row that cannot run. A row at rest has none.
pub(crate) fn row_ground(p: &egui::Painter, rect: egui::Rect, lit: bool, live: bool) {
    if lit {
        let fill = match live {
            true => highlight_fill(),
            false => theme::color::text_a(20),
        };
        p.rect_filled(rect, egui::CornerRadius::same(ROW_RADIUS), fill);
    }
}

/// A list row's glyph, centred in the glyph column.
pub(crate) fn row_glyph(p: &egui::Painter, rect: egui::Rect, glyph: &str, ink: egui::Color32) {
    p.text(
        egui::pos2(rect.left() + ROW_GLYPH_X, rect.center().y),
        egui::Align2::CENTER_CENTER,
        glyph,
        theme::icon_font(ROW_GLYPH_PT),
        ink,
    );
}

/// A list row's label from the label column, and its caption-size `note`
/// right-aligned against `right`. The label says what the row is, so it keeps
/// its whole width and the note is cut first; a note left less than
/// [`ROW_NOTE_MIN`] is dropped, and only a label wider than the row is cut.
pub(crate) fn row_texts(
    p: &egui::Painter,
    rect: egui::Rect,
    right: f32,
    mut label: egui::text::LayoutJob,
    note: Option<(&str, egui::Color32)>,
) {
    let label_x = rect.left() + ROW_LABEL_X;
    let y = rect.center().y;
    label.wrap.max_width = (right - label_x).max(0.0);
    let label = p.layout_job(label);
    let label_w = label.size().x;
    p.galley(
        egui::pos2(label_x, y - label.size().y / 2.0),
        label,
        color::text(),
    );
    let Some((note, ink)) = note.filter(|(n, _)| !n.is_empty()) else {
        return;
    };
    let room = right - (label_x + label_w + ROW_NOTE_GAP);
    if room < ROW_NOTE_MIN {
        return;
    }
    let mut job = egui::text::LayoutJob::single_section(
        note.to_owned(),
        egui::TextFormat::simple(egui::FontId::proportional(crate::ui::CAPTION_PT), ink),
    );
    job.wrap = egui::text::TextWrapping {
        max_width: room,
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('…'),
    };
    let g = p.layout_job(job);
    p.galley(egui::pos2(right - g.size().x, y - g.size().y / 2.0), g, ink);
}

/// [`row_texts`] for a row whose note is short and says something about the
/// row (the script list's *2 inputs*): the note keeps its width and the label
/// is cut to what is left, down to half the row. Answers whether the label was
/// cut, so the row can show it whole in a tooltip.
pub(crate) fn row_texts_note_kept(
    p: &egui::Painter,
    rect: egui::Rect,
    right: f32,
    label: egui::text::LayoutJob,
    note: Option<(&str, egui::Color32)>,
) -> bool {
    let label_x = rect.left() + ROW_LABEL_X;
    let note_w = note.filter(|(n, _)| !n.is_empty()).map_or(0.0, |(n, ink)| {
        p.layout_no_wrap(
            n.to_owned(),
            egui::FontId::proportional(crate::ui::CAPTION_PT),
            ink,
        )
        .size()
        .x + ROW_NOTE_GAP
    });
    let whole = right - label_x;
    let room = (whole - note_w).max(whole / 2.0);
    let full_w = p
        .layout_job(egui::text::LayoutJob {
            wrap: egui::text::TextWrapping::no_max_width(),
            ..label.clone()
        })
        .size()
        .x;
    row_texts(p, rect, label_x + room, label, None);
    if let Some((n, ink)) = note.filter(|(n, _)| !n.is_empty()) {
        let g = p.layout_no_wrap(
            n.to_owned(),
            egui::FontId::proportional(crate::ui::CAPTION_PT),
            ink,
        );
        if g.size().x <= whole - room - ROW_NOTE_GAP + 0.5 {
            p.galley(
                egui::pos2(right - g.size().x, rect.center().y - g.size().y / 2.0),
                g,
                ink,
            );
        }
    }
    full_w > room + 0.5
}

/// A list row's label face.
pub(crate) fn row_font() -> egui::FontId {
    egui::FontId::proportional(crate::ui::CONTROL_PT)
}

/// The caption face a footer and a row's note are set in.
pub(crate) fn caption_font() -> egui::FontId {
    egui::FontId::proportional(crate::ui::CAPTION_PT)
}

/// What one card footer says: a glyph, the left text and the right text.
pub(crate) struct FooterLine<'a> {
    /// A glyph before the left text, in its ink.
    pub(crate) glyph: Option<(&'a str, egui::Color32)>,
    /// The glyph is the loading spinner, turning, in its ink: work is under way.
    pub(crate) spinner: Option<egui::Color32>,
    /// The left text, its face and its ink: cut first when the two meet.
    pub(crate) left: (&'a str, egui::FontId, egui::Color32),
    /// The right text and its ink, in the caption face, kept whole.
    pub(crate) right: Option<(&'a str, egui::Color32)>,
}

impl Default for FooterLine<'_> {
    fn default() -> Self {
        Self {
            glyph: None,
            spinner: None,
            left: ("", caption_font(), theme::text::muted()),
            right: None,
        }
    }
}

/// A canvas card's footer, [`FOOTER_H`] tall and as wide as the card: the
/// palette's, the command bar's and its error caption. The right text is kept
/// whole up to half the footer, past which it is cut to one row (a value the
/// bar copies can be any length), and the left is cut to the room left.
pub(crate) fn footer_line(ui: &mut egui::Ui, line: FooterLine<'_>) {
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), FOOTER_H),
        egui::Sense::empty(),
    );
    let p = ui.painter();
    // The text's optical centre, a point above the box's.
    let y = rect.center().y - FOOTER_TEXT_LIFT;
    let mut right = rect.right() - FOOTER_INSET;
    if let Some((text, ink)) = line.right {
        let mut job = egui::text::LayoutJob::single_section(
            text.to_owned(),
            egui::TextFormat::simple(caption_font(), ink),
        );
        job.wrap = egui::text::TextWrapping {
            max_width: ((rect.width() - 2.0 * FOOTER_INSET) / 2.0).max(0.0),
            max_rows: 1,
            break_anywhere: true,
            overflow_character: Some('…'),
        };
        let g = p.layout_job(job);
        right -= g.size().x;
        p.galley(egui::pos2(right, y - g.size().y / 2.0), g, ink);
        right -= 16.0;
    }
    let mut left = rect.left() + FOOTER_INSET;
    if let Some((glyph, ink)) = line.glyph {
        p.text(
            egui::pos2(left, y),
            egui::Align2::LEFT_CENTER,
            glyph,
            theme::icon_font(FOOTER_GLYPH_PT),
            ink,
        );
        left += FOOTER_GLYPH_PT + 8.0;
    } else if let Some(ink) = line.spinner {
        let centre = egui::pos2(left + FOOTER_GLYPH_PT / 2.0, y);
        let now = ui.input(|i| i.time);
        crate::ui::paint_spinner(p, centre, FOOTER_GLYPH_PT, ink, now);
        ui.ctx().request_repaint();
        left += FOOTER_GLYPH_PT + 8.0;
    }
    let (text, font, ink) = line.left;
    let mut job =
        egui::text::LayoutJob::single_section(text.to_owned(), egui::TextFormat::simple(font, ink));
    job.wrap = egui::text::TextWrapping {
        max_width: (right - left).max(0.0),
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('…'),
    };
    let g = p.layout_job(job);
    p.galley(egui::pos2(left, y - g.size().y / 2.0), g, ink);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A footer's right text of any length or lines stays on one row inside
    /// the card, the left text still shown.
    /// flip: `footer_line` laying the right text out unwrapped → fails at
    /// "inside the card".
    #[test]
    fn a_long_right_text_stays_inside_the_footer() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let card = egui::Rect::from_min_size(egui::pos2(100.0, 100.0), egui::vec2(560.0, 200.0));
        let copied = format!("Enter copies {}\nand more", "x".repeat(400));
        let mut footer = egui::Rect::NOTHING;
        let out = ctx.run_ui(Default::default(), |ui| {
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(card));
            footer_line(
                &mut child,
                FooterLine {
                    left: ("sel.text", caption_font(), egui::Color32::WHITE),
                    right: Some((&copied, egui::Color32::WHITE)),
                    ..Default::default()
                },
            );
            footer = child.min_rect();
        });
        let texts: Vec<egui::Rect> = out
            .shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Text(t) => Some(t.galley.rect.translate(t.pos.to_vec2())),
                _ => None,
            })
            .collect();
        assert_eq!(texts.len(), 2, "fixture: both texts are drawn");
        for r in &texts {
            assert!(
                r.left() >= footer.left() && r.right() <= footer.right(),
                "inside the card: {r:?} in {footer:?}"
            );
            assert!(r.bottom() <= footer.bottom(), "one row: {r:?}");
        }
        assert!(
            texts.iter().all(|r| r.width() > 20.0),
            "the left text shows"
        );
    }
}
