//! The canvas's label and handle painters: the readout pill beside the pointer,
//! the pill along a spacing band, the round handle, and the measure pill's air.

use crate::overlays::spacing::BandKind;
use crate::theme::color;
use eframe::egui;

/// The air around a measure's label pill, tighter than `ui::PILL_PAD`: the
/// pill sits centred on the line it measures, so a short gap stays readable.
pub const PILL_PAD: egui::Vec2 = egui::vec2(4.0, 2.0);

/// The pill drawn along the band under the pointer, in screen points.
const PILL_LEN: f32 = 12.0;
const PILL_THICK: f32 = 3.0;

/// The pill at a band's middle: lying along the band, across the
/// direction it drags.
pub(crate) fn paint_pill(
    painter: &egui::Painter,
    quad: [egui::Pos2; 4],
    kind: BandKind,
    hue: egui::Color32,
) {
    let centre = egui::pos2(
        quad.iter().map(|p| p.x).sum::<f32>() / 4.0,
        quad.iter().map(|p| p.y).sum::<f32>() / 4.0,
    );
    let size = match kind.horizontal() {
        true => egui::vec2(PILL_THICK, PILL_LEN),
        false => egui::vec2(PILL_LEN, PILL_THICK),
    };
    painter.rect_filled(
        egui::Rect::from_center_size(centre, size),
        egui::CornerRadius::same((PILL_THICK / 2.0).round() as u8),
        hue,
    );
}

/// The value label beside the pointer, a [`crate::ui::canvas_pill`]'s type, air
/// and ink; `var` a bound slot's variable, as a capsule after the word, which is
/// why it is painted here. The gradient handles' readout too.
pub(crate) fn paint_label(
    painter: &egui::Painter,
    at: egui::Pos2,
    text: &str,
    var: Option<&str>,
    hue: egui::Color32,
) {
    const PAD: egui::Vec2 = crate::ui::PILL_PAD;
    let ink = crate::ui::pill_ink(hue);
    let font = egui::FontId::proportional(crate::ui::BADGE_PT);
    let word = painter.layout_no_wrap(text.to_owned(), font.clone(), ink);
    let cap = var.map(|v| painter.layout_no_wrap(v.to_owned(), font, ink));
    let cap_w = cap.as_ref().map_or(0.0, |g| g.size().x + 10.0);
    let size = egui::vec2(word.size().x + cap_w, word.size().y) + PAD * 2.0;
    let box_ = egui::Rect::from_min_size(at + egui::vec2(14.0, 14.0), size);
    painter.rect_filled(box_, egui::CornerRadius::same(4), hue);
    let word_w = word.size().x;
    painter.galley(box_.min + PAD, word, ink);
    if let Some(g) = cap {
        let r = egui::Rect::from_min_size(
            box_.min + PAD + egui::vec2(word_w + 6.0, -1.0),
            g.size() + egui::vec2(8.0, 2.0),
        );
        painter.rect_filled(
            r,
            egui::CornerRadius::same((r.height() / 2.0) as u8),
            ink.gamma_multiply(0.18),
        );
        painter.galley(r.min + egui::vec2(4.0, 1.0), g, ink);
    }
}

/// A round handle on the canvas, `r` across its middle: the handle white ringed
/// in the selection blue at rest, the two swapped while `taken` (held, or the
/// one a click would take). A shape's dots, warp's handles, a centre dot and
/// prototype mode's knobs all wear it.
pub(crate) fn paint_dot_handle(painter: &egui::Painter, at: egui::Pos2, r: f32, taken: bool) {
    let (fill, ring) = match taken {
        true => (color::SELECT, color::POINT),
        false => (color::POINT, color::SELECT),
    };
    painter.circle(at, r, fill, egui::Stroke::new(1.5, ring));
}

#[cfg(test)]
mod tests {
    use super::*;
    use mastik_core::measure::label;

    /// The label pill stays narrow enough to centre on its own line: a measure
    /// shorter than the pill is covered by its label and only the end ticks show,
    /// a fine trade only while that is a tight gap. The bounds are for
    /// `ui::BADGE_PT` with `PILL_PAD`; re-check them if either moves.
    #[test]
    fn the_label_pill_is_narrow_enough_to_centre_on_its_own_line() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        // One pass so the fonts exist to lay out with.
        let _ = ctx.run_ui(Default::default(), |_| {});

        let width = |text: &str| {
            ctx.fonts_mut(|f| {
                f.layout_no_wrap(
                    text.to_owned(),
                    egui::FontId::proportional(crate::ui::BADGE_PT),
                    egui::Color32::WHITE,
                )
                .size()
                .x
            }) + 2.0 * super::PILL_PAD.x
        };

        let two = width(&label(40.0));
        assert!((18.0..=23.0).contains(&two), "a two-digit pill is {two}px");
        // The widest labels a whole and a fractional number produce.
        let four = width(&label(1200.0));
        let frac = width(&label(40.25));
        assert!(four <= 32.0, "a four-digit pill is {four}px");
        assert!(frac <= 38.0, "a fractional pill is {frac}px");
        // One digit is the tight case, carried by the ticks.
        let one = width(&label(8.0));
        assert!(one <= 15.0, "a one-digit pill is {one}px");
    }
}
