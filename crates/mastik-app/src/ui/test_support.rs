//! Helpers the `ui` tests share, here so no child keeps a copy of its own.
//!
//! Plain backticks in this module's prose: `cargo doc` cannot see a `cfg(test)` module.

use crate::theme::{self, color};
use eframe::egui;

/// The centre of every override dot a frame painted (2-pt muted circle, also the
/// layers panel's row dot).
pub(crate) fn painted_override_dots(out: &egui::FullOutput) -> Vec<egui::Pos2> {
    fn walk(shape: &egui::Shape, out: &mut Vec<egui::Pos2>) {
        match shape {
            egui::Shape::Circle(c) if c.radius == 2.0 && c.fill == theme::text::muted() => {
                out.push(c.center);
            }
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
            _ => {}
        }
    }
    let mut v = Vec::new();
    for s in &out.shapes {
        walk(&s.shape, &mut v);
    }
    v
}

/// The rect of the first text shape `out` painted whose text is `want`, where the
/// tessellator draws it: its position rounded to the pixel grid. A `TextEdit`
/// rounds its own line before it paints and a label is rounded only here, so text
/// is compared as drawn.
pub(crate) fn drawn_text(out: &egui::FullOutput, want: &str) -> egui::Rect {
    out.shapes
        .iter()
        .find_map(|cs| match &cs.shape {
            egui::Shape::Text(t) if t.galley.text() == want => {
                let at = egui::emath::GuiRounding::round_to_pixels(t.pos, out.pixels_per_point);
                Some(t.galley.rect.translate(at.to_vec2()))
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("{want:?} is drawn"))
}

/// Where a line `h` tall centred on `y` is drawn: its top rounded to the pixel
/// grid at `ppp`, as `drawn_text` reads it. The centre of that line.
pub(crate) fn drawn_centre(y: f32, h: f32, ppp: f32) -> f32 {
    ((y - h / 2.0) * ppp).round() / ppp + h / 2.0
}

/// A primary-button press (`pressed`) or release at `pos`.
pub(crate) fn press(pos: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    }
}

/// The inspector card's content width: a 284px card less `CARD_MARGIN_X` either side.
pub(crate) const CARD: f32 = 284.0 - super::CARD_MARGIN_X * 2.0;
/// The gap between the fields of an inspector row.
pub(crate) const GAP: f32 = 7.0;
/// The height of an inspector row's fields.
pub(crate) const H: f32 = 28.0;

/// Every field ground laid out by `body` in a `CARD`-wide column, left to right.
pub(crate) fn grounds(mut body: impl FnMut(&mut egui::Ui)) -> Vec<egui::Rect> {
    let ctx = crate::theme::test_context();
    crate::theme::install(&ctx);
    let _ = ctx.run_ui(Default::default(), |_| {});
    let out = ctx.run_ui(Default::default(), |ui| {
        ui.set_max_width(CARD);
        ui.set_min_width(CARD);
        body(ui);
    });
    let mut rects: Vec<egui::Rect> = out
        .shapes
        .iter()
        .filter_map(|c| match &c.shape {
            egui::Shape::Rect(r) if r.fill == color::field() => Some(r.rect),
            _ => None,
        })
        .collect();
    rects.sort_by(|a, b| a.min.x.total_cmp(&b.min.x));
    rects
}
