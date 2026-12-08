//! The library's drawing helpers: labels, card grounds and covers, the star, the
//! mosaic's cells, the chips a card wears, and the kit and colour readings they need.

use super::*;

/// The small grey word above a field — *Project name*, *Base folder*, *Autosave*.
///
/// A caption over the field, unlike the nudge pair, whose two-character labels fit a
/// [`ui::value_field`] prefix. Allocated at exactly the galley's height for
/// `ui::section`'s reason: a `ui.horizontal` would add `interact_size.y` slack.
pub(crate) fn field_label(ui: &mut egui::Ui, text: &str) {
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), FIELD_LABEL_H),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.label(
                egui::RichText::new(text)
                    .size(ui::CAPTION_PT)
                    .color(theme::text::dim()),
            );
        },
    );
    ui.add_space(FIELD_LABEL_GAP);
}

/// A [`ui::whole_row`] holding a count — seconds of autosave, days of trash,
/// undo steps — from 0, which means *off*, to `max`, at the usual scrub rate for a
/// long range. Returns whether it is being scrubbed.
pub(super) fn whole_count(
    ui: &mut egui::Ui,
    label: &str,
    unit: &'static str,
    tooltip: &str,
    value: &mut u64,
    max: u64,
) -> bool {
    let mut v = *value as f64;
    let scrubbing = ui::whole_row(ui, label, unit, tooltip, &mut v, (0.0, max as f64), 0.5);
    *value = v as u64;
    scrubbing
}

/// A section heading in the sidebar and over the *Recent* grids: an eyebrow.
pub(super) fn section_label(ui: &mut egui::Ui, text: &str) {
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 20.0), egui::Sense::empty());
    ui::paint_eyebrow(
        ui.painter(),
        egui::pos2(rect.left() + 12.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        text,
    );
}

/// A library card's ground and hairline, the file, project and continue cards
/// alike: the full accent for the keyboard's cursor (`picked`), the muted
/// `accent_700()` under the pointer (`lit`), since the two can coexist.
pub(super) fn card_ground(p: &egui::Painter, rect: egui::Rect, picked: bool, lit: bool) {
    let corner = egui::CornerRadius::same(9);
    p.rect_filled(rect, corner, color::card());
    let ink = match (picked, lit) {
        (true, _) => color::accent(),
        (false, true) => color::accent_700(),
        (false, false) => color::card_border(),
    };
    p.rect_stroke(
        rect,
        corner,
        egui::Stroke::new(1.0, ink),
        egui::StrokeKind::Inside,
    );
}

/// A cover drawn into `plate` less `inset` all round, centred: fitted, never
/// filled, since bleeding to the edges would show square corners over a rounded
/// plate, and never scaled up past its own pixels.
pub(super) fn fit_cover(
    p: &egui::Painter,
    texture: &egui::TextureHandle,
    plate: egui::Rect,
    inset: f32,
) {
    let size = texture.resolution_vec2();
    let room = plate.shrink(inset);
    let scale = (room.width() / size.x).min(room.height() / size.y).min(1.0);
    p.image(
        texture.id(),
        egui::Rect::from_center_size(room.center(), size * scale),
        egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
        egui::Color32::WHITE,
    );
}

/// The bar under a card's cover while the pointer steps it through its pages:
/// one segment per page across the cover's foot, the one showing in the accent.
pub(super) fn page_bar(p: &egui::Painter, thumb: egui::Rect, pages: usize, on: usize) {
    const INSET: f32 = 10.0;
    const GAP: f32 = 3.0;
    const H: f32 = 3.0;
    let span = thumb.width() - INSET * 2.0;
    let seg = (span - GAP * (pages as f32 - 1.0)) / pages as f32;
    for i in 0..pages {
        let x = thumb.left() + INSET + i as f32 * (seg + GAP);
        let r =
            egui::Rect::from_min_size(egui::pos2(x, thumb.bottom() - 8.0 - H), egui::vec2(seg, H));
        let ink = match i == on {
            true => color::accent(),
            false => theme::color::text_a(60),
        };
        p.rect_filled(r, egui::CornerRadius::same(2), ink);
    }
}

/// The air a [`day_label`] adds above itself, past the gap the rows before it
/// end in, so a heading reads as starting a group rather than ending the last.
const DAY_LABEL_TOP: f32 = 5.0;

/// A day heading over a date sort's group: a [`section_label`]'s eyebrow, and
/// beside *Today* and *Yesterday* their date, dim, as the version history's day
/// headings carry it. It keeps [`DAY_LABEL_TOP`] clear above itself, in the grid
/// and the list alike.
pub(super) fn day_label(ui: &mut egui::Ui, bucket: clock::DayBucket) {
    ui.add_space(DAY_LABEL_TOP);
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 20.0), egui::Sense::empty());
    let p = ui.painter();
    let head = ui::paint_eyebrow(
        p,
        egui::pos2(rect.left() + 12.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        bucket.label(),
    );
    if let Some(date) = bucket.date(clock::local_day(clock::now())) {
        p.text(
            egui::pos2(head.right() + 7.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            date,
            egui::FontId::proportional(ui::CAPTION_PT),
            theme::text::faint(),
        );
    }
}

/// The circumradius of the star a starred card wears.
pub(super) const STAR_R: f32 = 7.5;
/// How far in the valleys between a star's arms sit, as a fraction of [`STAR_R`];
/// near 0.35 the arms are needles, past 0.6 the shape is a pentagon with dents.
const STAR_INNER: f32 = 0.5;
/// The fillet at every corner, as a fraction of [`STAR_R`]; see [`star_shape`].
const STAR_ROUND: f32 = 0.16;

/// The *New file in {project}* card's corner radius, shared by the fill and the
/// dashed outline so the ground does not curve away under a square outline.
pub(super) const GHOST_R: f32 = 9.0;

/// Where each of a project mosaic's `n` cells goes inside `rect`.
///
/// The first cell takes a column at full height; the rest fill the following
/// columns two at a time, top then bottom; a column holding only one cell runs full
/// height. All columns are equal width.
pub(super) fn mosaic_cells(n: usize, rect: egui::Rect) -> Vec<egui::Rect> {
    if n == 0 {
        return Vec::new();
    }
    let cols = 1 + (n - 1).div_ceil(2);
    let cell_w = (rect.width() - MOSAIC_GAP * (cols - 1) as f32) / cols as f32;
    let half_h = (rect.height() - MOSAIC_GAP) / 2.0;
    (0..n)
        .map(|i| {
            let col = if i == 0 { 0 } else { 1 + (i - 1) / 2 };
            // The lower cell of column `col` is index `2 * col`; if the list stops
            // short of it, that column's one cell takes the whole height.
            let alone = col == 0 || 2 * col >= n;
            let lower = i > 0 && (i - 1) % 2 == 1;
            let (y, h) = match (alone, lower) {
                (true, _) => (rect.top(), rect.height()),
                (false, true) => (rect.top() + half_h + MOSAIC_GAP, half_h),
                (false, false) => (rect.top(), half_h),
            };
            egui::Rect::from_min_size(
                egui::pos2(rect.left() + col as f32 * (cell_w + MOSAIC_GAP), y),
                egui::vec2(cell_w, h),
            )
        })
        .collect()
}

/// The outline of a rounded rectangle as a closed polyline, for dashing along.
///
/// `per_corner` is how many segments each quarter-turn is sampled at; the first point
/// is repeated at the end to close it. `Shape::dashed_line` carries its dash phase
/// across the whole polyline, which this relies on.
pub(super) fn rounded_rect_path(rect: egui::Rect, r: f32, per_corner: usize) -> Vec<egui::Pos2> {
    use std::f32::consts::{FRAC_PI_2, PI};
    let r = r.min(rect.width() / 2.0).min(rect.height() / 2.0);
    let mut pts = Vec::with_capacity(per_corner * 4 + 6);
    // Clockwise from just past the top-left corner so the dash phase never doubles back.
    pts.push(rect.left_top() + egui::vec2(r, 0.0));
    for (centre, from) in [
        (rect.right_top() + egui::vec2(-r, r), -FRAC_PI_2),
        (rect.right_bottom() + egui::vec2(-r, -r), 0.0),
        (rect.left_bottom() + egui::vec2(r, -r), FRAC_PI_2),
        (rect.left_top() + egui::vec2(r, r), PI),
    ] {
        for i in 0..=per_corner {
            let a = from + FRAC_PI_2 * i as f32 / per_corner as f32;
            pts.push(centre + egui::vec2(a.cos(), a.sin()) * r);
        }
    }
    pts.push(pts[0]);
    pts
}

/// A filled five-pointed star, as a polygon.
///
/// Drawn because the icon font has no filled star; a `star-fill` glyph would
/// replace it. [`STAR_INNER`] sets the arm fatness and
/// [`STAR_ROUND`] fillets every vertex so no needle remains at 15pt.
pub(super) fn star_shape(centre: egui::Pos2, r: f32, fill: egui::Color32) -> egui::Shape {
    const POINTS: usize = 5;
    let corner = |i: usize| {
        let radius = if i.is_multiple_of(2) {
            r
        } else {
            r * STAR_INNER
        };
        // Half a step per vertex, starting at −90° so a point is at the top.
        let a = -std::f32::consts::FRAC_PI_2 + std::f32::consts::PI * i as f32 / POINTS as f32;
        centre + egui::vec2(a.cos(), a.sin()) * radius
    };
    let n = POINTS * 2;
    let mut pts = Vec::with_capacity(n * 4);
    for i in 0..n {
        let (prev, here, next) = (corner((i + n - 1) % n), corner(i), corner((i + 1) % n));
        // The fillet is capped at half the shorter edge, or the outline crosses itself.
        let (a, b) = (prev - here, next - here);
        let cut = (r * STAR_ROUND).min(a.length() / 2.0).min(b.length() / 2.0);
        let (from, to) = (here + a.normalized() * cut, here + b.normalized() * cut);
        // Three points along a quadratic through the corner; the mid one avoids a bevel.
        for t in [0.0, 0.5, 1.0] {
            let u = 1.0 - t;
            pts.push(
                ((from.to_vec2() * u + here.to_vec2() * t) * u
                    + (here.to_vec2() * u + to.to_vec2() * t) * t)
                    .to_pos2(),
            );
        }
    }
    // Not convex, but star-shaped about its centre, which is all the triangle fan needs.
    egui::Shape::convex_polygon(pts, fill, egui::Stroke::NONE)
}

/// *Delete project* — an icon button; its click removes something with no trash.
///
/// The tooltip is attached here so a caller cannot drop it: it is the only thing
/// saying *project* rather than *file*. An ordinary [`FieldButton::Off`] face: the
/// click only opens the confirm card, whose footer carries the danger.
pub(super) fn delete_project_button(ui: &mut egui::Ui) -> egui::Response {
    ui::field_button_sized(
        ui,
        icon::TRASH,
        egui::vec2(DELETE_W, HEADER_CONTROL_H),
        FieldButton::Off,
    )
    .on_hover_text("Delete project")
}

/// The pill a [`Mark`] wears on a card or row, drawn rather than a tooltip so it is
/// visible while scanning. Returns the rect it took, for laying the row out after it.
pub(super) fn mark_chip(
    ui: &egui::Ui,
    at: egui::Pos2,
    align: egui::Align2,
    mark: Mark,
) -> egui::Rect {
    let rect = align.anchor_size(at, mark_chip_size(ui, mark));
    let color = theme::color::on_scrim(|| mark.color());
    let p = ui.painter();
    // The black pass first: over arbitrary artwork a translucent tint alone could vanish.
    p.rect_filled(rect, egui::CornerRadius::same(4), theme::color::SCRIM);
    p.rect_filled(
        rect,
        egui::CornerRadius::same(4),
        color.gamma_multiply(0.26),
    );
    p.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        mark.label(),
        egui::FontId::proportional(MARK_PT),
        color,
    );
    rect
}

/// Whether a library file is a kit that is sharing — the *Kits* filter's and the
/// file menu's question. A mark that stopped sharing is not one, nor is
/// a conflict copy unless it is the kit's only file left.
pub(super) fn is_kit(lib: &crate::library::state::Library, entry: &Entry) -> bool {
    marks_kit(entry) && stands_for_its_kit(lib, entry)
}

/// Whether `entry` is the file that stands for the kit id it carries —
/// `kits::index::kit_file`'s answer, the picker's. A file with no kit mark stands
/// for none and may become one, unless it is a conflict copy.
pub(super) fn stands_for_its_kit(lib: &crate::library::state::Library, entry: &Entry) -> bool {
    let (Some(id), Some(_)) = (entry.meta.id.as_deref(), entry.meta.kit.as_ref()) else {
        return lib.conflict(entry).is_none();
    };
    crate::kits::index::kit_file(lib, id).is_some_and(|k| k.path == entry.path)
}

/// Whether a file carries a sharing kit mark — the card's *Kit* chip, which a
/// conflict copy of a kit wears beside its conflict mark.
pub(super) fn marks_kit(entry: &Entry) -> bool {
    entry
        .meta
        .kit
        .as_ref()
        .is_some_and(mastik_core::meta::KitMark::is_shared)
}

/// The *Kit* chip on a card's cover, its bottom-left at `at`: the package glyph and
/// the word. Returns its rect. A dark pass sits under the ground, for [`mark_chip`]'s
/// reason.
pub(super) fn kit_chip(ui: &egui::Ui, at: egui::Pos2) -> egui::Rect {
    const H: f32 = 20.0;
    const PAD: f32 = 7.0;
    const GAP: f32 = 5.0;
    const GLYPH: f32 = 11.0;
    let ink = theme::color::on_scrim(|| theme::color::text_a(179)); // text-ink: on the cover scrim
    let word = ui.ctx().fonts_mut(|f| {
        f.layout_no_wrap(
            "Kit".into(),
            egui::FontId::proportional(ui::CAPTION_PT),
            ink,
        )
    });
    let w = PAD + GLYPH + GAP + word.size().x + PAD;
    let rect = egui::Align2::LEFT_BOTTOM.anchor_size(at, egui::vec2(w, H));
    let p = ui.painter();
    let r = egui::CornerRadius::same(5);
    p.rect_filled(rect, r, theme::color::SCRIM);
    p.rect_filled(rect, r, theme::color::on_scrim(|| theme::color::text_a(20)));
    p.text(
        egui::pos2(rect.left() + PAD + GLYPH / 2.0, rect.center().y),
        egui::Align2::CENTER_CENTER,
        icon::PACKAGE,
        theme::icon_font(GLYPH),
        ink,
    );
    p.galley(
        egui::pos2(
            rect.left() + PAD + GLYPH + GAP,
            rect.center().y - word.size().y / 2.0,
        ),
        word,
        ink,
    );
    rect
}

/// The chip a card or row wears for its state in this window.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum StateChip {
    /// Open in a tab, so a click brings that tab forward rather than opening the
    /// document again. Accent.
    Open,
    /// Imported here and not opened since. Green.
    New,
}

impl StateChip {
    fn word(self) -> &'static str {
        match self {
            Self::Open => "Open",
            Self::New => "New",
        }
    }

    /// *Open* leads with its tab glyph; *New* is the word alone.
    fn glyph(self) -> Option<&'static str> {
        match self {
            Self::Open => Some(icon::BROWSERS),
            Self::New => None,
        }
    }

    /// The width the glyph and its gap take before the word.
    fn lead(self) -> f32 {
        self.glyph().map_or(0.0, |_| OPEN_GLYPH + OPEN_GAP)
    }

    /// Ink, ground and hairline.
    fn colors(self) -> (egui::Color32, egui::Color32, egui::Color32) {
        match self {
            Self::Open => (
                color::accent_100(),
                color::accent_900(),
                color::accent().gamma_multiply(0.45),
            ),
            Self::New => (
                theme::color::saved_100(),
                theme::color::saved_900(),
                theme::color::saved().gamma_multiply(0.45),
            ),
        }
    }
}

/// The chip `chip`, anchored at `at` by `align`. A document open in a tab wears
/// *Open*, which outranks *New*.
pub(super) fn open_chip(
    ui: &egui::Ui,
    chip: StateChip,
    at: egui::Pos2,
    align: egui::Align2,
) -> egui::Rect {
    let (ink, ground, line) = chip.colors();
    let word = open_word(ui, chip);
    let rect = align.anchor_size(at, open_chip_size(ui, chip));
    let p = ui.painter();
    let r = egui::CornerRadius::same(4);
    p.rect_filled(rect, r, ground);
    p.rect_stroke(
        rect,
        r,
        egui::Stroke::new(1.0, line),
        egui::StrokeKind::Inside,
    );
    if let Some(glyph) = chip.glyph() {
        p.text(
            egui::pos2(rect.left() + OPEN_PAD + OPEN_GLYPH / 2.0, rect.center().y),
            egui::Align2::CENTER_CENTER,
            glyph,
            theme::icon_font(OPEN_GLYPH),
            ink,
        );
    }
    p.galley(
        egui::pos2(
            rect.left() + OPEN_PAD + chip.lead(),
            rect.center().y - word.size().y / 2.0,
        ),
        word,
        ink,
    );
    rect
}

const OPEN_PAD: f32 = 7.0;
const OPEN_GAP: f32 = 4.0;
const OPEN_GLYPH: f32 = 11.0;

/// A state chip's word, laid out once for both its size and its drawing.
fn open_word(ui: &egui::Ui, chip: StateChip) -> std::sync::Arc<egui::Galley> {
    ui.ctx().fonts_mut(|f| {
        f.layout_no_wrap(
            chip.word().into(),
            egui::FontId::proportional(ui::CAPTION_PT),
            chip.colors().0,
        )
    })
}

/// How much room [`open_chip`] needs; the list view takes it out of the *Name*
/// column before eliding.
pub(super) fn open_chip_size(ui: &egui::Ui, chip: StateChip) -> egui::Vec2 {
    egui::vec2(
        OPEN_PAD + chip.lead() + open_word(ui, chip).size().x + OPEN_PAD,
        18.0,
    )
}

/// What a card or a row can be marked with — at most one, most severe first
/// ([`MastikApp::mark_of`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Mark {
    /// This build cannot load the file.
    ///
    /// The card's *Open* stays live over this mark: the file is often merely written
    /// by a newer build, so the mark warns and the click is still the user's.
    Unreadable,
    /// A sync client's copy.
    Conflict,
}

impl Mark {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Unreadable => "UNREADABLE",
            Self::Conflict => "CONFLICT",
        }
    }

    /// Amber for a conflict (nothing is broken, the user picks which to keep), red
    /// for a file this build cannot open.
    fn color(self) -> egui::Color32 {
        match self {
            Self::Unreadable => theme::color::danger(),
            Self::Conflict => theme::color::warn(),
        }
    }
}

const MARK_PT: f32 = ui::EYEBROW_PT;

/// How much room [`mark_chip`] needs.
///
/// Measured per mark: the list view takes it out of the *Name* column before eliding.
pub(super) fn mark_chip_size(ui: &egui::Ui, mark: Mark) -> egui::Vec2 {
    ui.ctx()
        .fonts_mut(|f| {
            f.layout_no_wrap(
                mark.label().to_owned(),
                egui::FontId::proportional(MARK_PT),
                mark.color(),
            )
        })
        .size()
        + egui::vec2(10.0, 5.0)
}

/// Parse a `#rrggbb` from `projects.json` into a colour, falling back to the
/// accent on a malformed value (the file is hand-editable).
///
/// The guard checks bytes are hex digits, not only length, so a non-ASCII value
/// cannot reach the parse.
pub(crate) fn swatch(hex: &str) -> egui::Color32 {
    let h = hex.trim_start_matches('#');
    if h.len() != 6 || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
        return color::accent();
    }
    match u32::from_str_radix(h, 16) {
        Ok(v) => egui::Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8),
        Err(_) => color::accent(),
    }
}

/// Cut a string to fit `max_w`, with an ellipsis. Hand-rolled because cards and
/// rows paint text with `Painter::text` into an allocated box.
pub(super) fn elide(ctx: &egui::Context, text: &str, size: f32, max_w: f32) -> String {
    let width = |s: &str| {
        ctx.fonts_mut(|f| {
            f.layout_no_wrap(
                s.to_owned(),
                egui::FontId::proportional(size),
                theme::text::strong(),
            )
        })
        .size()
        .x
    };
    if max_w <= 0.0 || width(text) <= max_w {
        return text.to_string();
    }
    let mut cut = text.to_string();
    while !cut.is_empty() && width(&format!("{cut}…")) > max_w {
        cut.pop();
    }
    format!("{cut}…")
}
