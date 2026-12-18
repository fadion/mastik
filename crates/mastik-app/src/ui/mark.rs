//! Painted marks: pills, dashes, rules and hairlines, the loading pulse, level bars, the
//! layer chip, the grip, spinners and squiggles, the logo and the other small painted marks.

use super::*;

/// The air around a [`canvas_pill`]'s word.
pub const PILL_PAD: egui::Vec2 = egui::vec2(7.0, 3.0);

/// The ink a [`canvas_pill`] on `hue` takes: each canvas mark's own.
pub fn pill_ink(hue: egui::Color32) -> egui::Color32 {
    if hue == color::COMPONENT {
        color::COMPONENT_INK
    } else if hue == color::MEASURE {
        color::MEASURE_INK
    } else if hue == color::LEAP_INK {
        // A group's leap label: the two leap inks swapped.
        color::leap()
    } else if hue == color::leap() {
        color::LEAP_INK
    } else {
        color::BADGE_INK
    }
}

/// The outline of `r` in dashes, 4 on and 3 off ([`Dash::Outline`]): something on the canvas that
/// is not a layer (Compare's moved box, a video still preparing).
pub fn dashed_rect(painter: &egui::Painter, r: egui::Rect, stroke: egui::Stroke) {
    let pts = [
        r.left_top(),
        r.right_top(),
        r.right_bottom(),
        r.left_bottom(),
        r.left_top(),
    ];
    dashed_poly(painter, &pts, stroke, Dash::Outline);
}

/// The dash rhythms the canvas draws with, in screen points; a dashed line over
/// the canvas takes one of these by what it is, never its own.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Dash {
    /// 4 on, 3 off: an outline — a group's or entered instance's boundary, a
    /// slice, Clone's source ring, a dashed rect.
    Outline,
    /// 3 on, 3 off: a run a gesture has not committed — the lasso's closing run,
    /// the knife's cut, a text's guide extension.
    Trace,
    /// 6 on, 4 off: a long reference line across the canvas — a mirror axis, a
    /// prototype connection's run.
    Axis,
}

impl Dash {
    /// The dash and the gap after it.
    pub const fn on_off(self) -> (f32, f32) {
        match self {
            Self::Outline => (4.0, 3.0),
            Self::Trace => (3.0, 3.0),
            Self::Axis => (6.0, 4.0),
        }
    }
}

/// The polyline `pts` dashed in `dash`'s rhythm; a closed outline repeats its
/// first point at the end.
pub fn dashed_poly(painter: &egui::Painter, pts: &[egui::Pos2], stroke: egui::Stroke, dash: Dash) {
    let (on, off) = dash.on_off();
    painter.extend(egui::Shape::dashed_line(pts, stroke, on, off));
}

/// The size a [`canvas_pill`] saying `text` takes, for a caller that places it
/// by its size.
pub fn canvas_pill_size(painter: &egui::Painter, text: &str) -> egui::Vec2 {
    let font = egui::FontId::proportional(BADGE_PT);
    let g = painter.layout_no_wrap(text.to_owned(), font, egui::Color32::PLACEHOLDER);
    g.size() + PILL_PAD * 2.0
}

/// A word on a coloured pill over the canvas (the size badge, a measure, a
/// spacing value, the pivot's name, the crop's *Done*, the drop label):
/// [`BADGE_PT`] in [`pill_ink`] on `hue`, [`PILL_PAD`] around it, 4pt corners,
/// placed at `at` by `align`. Answers its rect.
pub fn canvas_pill(
    painter: &egui::Painter,
    at: egui::Pos2,
    align: egui::Align2,
    text: &str,
    hue: egui::Color32,
) -> egui::Rect {
    canvas_pill_padded(painter, at, align, text, hue, PILL_PAD)
}

/// A clickable canvas pill's ground: `hue`, lifted by a white wash while
/// `hovered` (the crop's *Done*, prototype mode's flow chips). White, as the hue
/// is a strong one with no darker tier to step to.
pub fn pill_hue(hue: egui::Color32, hovered: bool) -> egui::Color32 {
    match hovered {
        true => hue.blend(egui::Color32::from_white_alpha(26)),
        false => hue,
    }
}

/// [`canvas_pill`] with its own air, for a pill that has to stay narrower
/// than the rest (a measure's label, which sits on the line it measures).
pub fn canvas_pill_padded(
    painter: &egui::Painter,
    at: egui::Pos2,
    align: egui::Align2,
    text: &str,
    hue: egui::Color32,
    pad: egui::Vec2,
) -> egui::Rect {
    canvas_pill_led(painter, at, align, text, hue, pad, 0)
}

/// [`canvas_pill_padded`] with its first `lead` characters faded: a leap label
/// showing which of its letters are already typed.
pub fn canvas_pill_led(
    painter: &egui::Painter,
    at: egui::Pos2,
    align: egui::Align2,
    text: &str,
    hue: egui::Color32,
    pad: egui::Vec2,
    lead: usize,
) -> egui::Rect {
    let (rect, shapes) = pill_shapes(painter, at, align, text, hue, pad, lead);
    painter.extend(shapes);
    rect
}

/// The shapes [`canvas_pill_led`] paints, and its rect, for a caller that must
/// put them under something drawn later (the command bar's field puts its pills
/// under the caret).
pub fn pill_shapes(
    painter: &egui::Painter,
    at: egui::Pos2,
    align: egui::Align2,
    text: &str,
    hue: egui::Color32,
    pad: egui::Vec2,
    lead: usize,
) -> (egui::Rect, [egui::Shape; 2]) {
    let ink = pill_ink(hue);
    let font = egui::FontId::proportional(BADGE_PT);
    let g = if lead == 0 {
        painter.layout_no_wrap(text.to_owned(), font, ink)
    } else {
        let split = text.char_indices().nth(lead).map_or(text.len(), |(i, _)| i);
        let mut job = egui::text::LayoutJob::default();
        for (part, c) in [
            (&text[..split], ink.gamma_multiply(PILL_LEAD_FADE)),
            (&text[split..], ink),
        ] {
            job.append(part, 0.0, egui::TextFormat::simple(font.clone(), c));
        }
        painter.layout_job(job)
    };
    let rect = align.anchor_size(at, g.size() + pad * 2.0);
    let ground = egui::Shape::rect_filled(rect, egui::CornerRadius::same(4), hue);
    (rect, [ground, egui::Shape::galley(rect.min + pad, g, ink)])
}

/// Between a [`canvas_pill_glyph`]'s glyph and its words.
const PILL_GLYPH_GAP: f32 = 4.0;

/// The size a [`canvas_pill_glyph`] saying `glyph` and `text` takes, for a
/// caller that lays its pills out before painting them.
pub fn canvas_pill_glyph_size(ctx: &egui::Context, glyph: &str, text: &str) -> egui::Vec2 {
    let (g, t) = ctx.fonts_mut(|f| {
        (
            f.layout_no_wrap(
                glyph.into(),
                theme::icon_font(BADGE_PT),
                egui::Color32::WHITE,
            )
            .size(),
            f.layout_no_wrap(
                text.into(),
                egui::FontId::proportional(BADGE_PT),
                egui::Color32::WHITE,
            )
            .size(),
        )
    });
    egui::vec2(g.x + PILL_GLYPH_GAP + t.x, g.y.max(t.y)) + PILL_PAD * 2.0
}

/// A [`canvas_pill`] led by `glyph`, filling `rect` (sized by
/// [`canvas_pill_glyph_size`]): a prototype flow's chip over its start frame.
pub fn canvas_pill_glyph(
    painter: &egui::Painter,
    rect: egui::Rect,
    glyph: &str,
    text: &str,
    hue: egui::Color32,
) {
    let ink = pill_ink(hue);
    painter.rect_filled(rect, egui::CornerRadius::same(4), hue);
    let g = painter.layout_no_wrap(glyph.to_owned(), theme::icon_font(BADGE_PT), ink);
    let at = egui::pos2(rect.left() + PILL_PAD.x, rect.center().y - g.size().y / 2.0);
    let gw = g.size().x;
    painter.galley(at, g, ink);
    let t = painter.layout_no_wrap(text.to_owned(), egui::FontId::proportional(BADGE_PT), ink);
    let at = egui::pos2(
        at.x + gw + PILL_GLYPH_GAP,
        rect.center().y - t.size().y / 2.0,
    );
    painter.galley(at, t, ink);
}

/// How strongly [`canvas_pill_led`] draws its typed lead: enough to read, plainly
/// behind the letters still to type.
const PILL_LEAD_FADE: f32 = 0.4;

/// The "heard you, working on it" pulse, as an opacity `t` seconds after the
/// click: down to 50% over [`PULSE_RAMP`], held for [`PULSE_HOLD`], back to
/// whole, held, and again. It starts on a ramp so a quick load barely flickers.
pub(crate) fn pulse_alpha(t: f32) -> f32 {
    let period = 2.0 * (PULSE_RAMP + PULSE_HOLD);
    let t = t.max(0.0) % period;
    let ease = |x: f32| x * x * (3.0 - 2.0 * x);
    let low = 0.5;
    if t < PULSE_RAMP {
        1.0 - (1.0 - low) * ease(t / PULSE_RAMP)
    } else if t < PULSE_RAMP + PULSE_HOLD {
        low
    } else if t < 2.0 * PULSE_RAMP + PULSE_HOLD {
        low + (1.0 - low) * ease((t - PULSE_RAMP - PULSE_HOLD) / PULSE_RAMP)
    } else {
        1.0
    }
}

/// [`pulse_alpha`]'s fade, in seconds.
pub(crate) const PULSE_RAMP: f32 = 0.3;
/// [`pulse_alpha`]'s rest between fades, in seconds.
pub(crate) const PULSE_HOLD: f32 = 0.2;

/// A [`layer_chip`]'s height: [`MENU_ROW_H`], a row's height, so a chip reads
/// as a thing that can be pointed at rather than a tag.
pub const CHIP_H: f32 = MENU_ROW_H;

/// What a [`layer_chip`] shows.
#[derive(Default)]
pub struct LayerChip<'a> {
    pub name: &'a str,
    /// The chip's number, which its layer's lit ask button carries too.
    pub number: Option<usize>,
    /// The layer is gone: struck through, faint, not sent.
    pub gone: bool,
    /// Offers a × that removes it.
    pub removable: bool,
    /// Lit: its layer is outlined on the canvas.
    pub lit: bool,
    /// The assistant's scope, which stays when a question is sent: an outline
    /// in place of the wash that marks what leaves with it, round ends and
    /// [`icon::SCOPE_FRAME`].
    pub scope: bool,
    /// Faint words after the name: the page a scope's frame is on.
    pub aside: Option<&'a str>,
}

/// What a [`layer_chip`] was asked.
pub struct LayerChipOut {
    pub resp: egui::Response,
    /// The chip or its × is under the pointer.
    pub hovered: bool,
    pub removed: bool,
}

/// A layer attached in the assistant: above the composer or in a question. The
/// accent wash, [`CHIP_H`] tall, the frame glyph, the name, its number when it
/// has one, and a [`close_button`]-sized × when removable.
pub fn layer_chip(ui: &mut egui::Ui, chip: LayerChip<'_>) -> LayerChipOut {
    const PAD: f32 = 8.0;
    const GAP: f32 = 5.0;
    const X_W: f32 = CLOSE_BUTTON_W;
    const X_INSET: f32 = 3.0;
    /// Air between the name and the ×'s box.
    const X_GAP: f32 = 2.0;
    /// The × sits this far under the chip's centre, level with the name's ink.
    const X_DROP: f32 = 1.0;
    let pt = SMALL_PT;
    let font = egui::FontId::proportional(pt);
    let label = match chip.number {
        Some(n) => format!("{n} · {}", chip.name),
        None => chip.name.to_owned(),
    };
    let (ground, ink) = match (chip.gone, chip.scope) {
        (true, false) => (color::field(), theme::text::faint()),
        (true, true) => (egui::Color32::TRANSPARENT, theme::text::faint()),
        (false, false) => (color::accent_a(46), color::accent_100()),
        (false, true) => (egui::Color32::TRANSPARENT, color::accent_100()),
    };
    let radius = match chip.scope {
        true => CHIP_H / 2.0,
        false => 4.0,
    };
    let glyph = match chip.scope {
        true => icon::SCOPE_FRAME,
        false => icon::FRAME,
    };
    let glyph_w = SMALL_PT;
    // The × stands in the trailing inset, its box [`X_INSET`] from the edge.
    let tail = if chip.removable {
        X_GAP + X_W + X_INSET
    } else {
        PAD
    };
    // A name too long for the row is cut with an ellipsis, as a menu row's is,
    // and the chip says it whole on hover; it never widens what holds it. The
    // room is a whole row's, so a wrapping row moves a chip down before cutting.
    let room = (ui.max_rect().width() - PAD - glyph_w - GAP - tail).max(0.0);
    let mut job = egui::text::LayoutJob::single_section(
        label.clone(),
        egui::TextFormat::simple(font.clone(), ink),
    );
    if let Some(aside) = chip.aside {
        job.append(
            &format!(" · {aside}"),
            0.0,
            egui::TextFormat::simple(font, theme::text::faint()),
        );
    }
    job.wrap = egui::text::TextWrapping {
        max_width: room,
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('…'),
    };
    let galley = ui.painter().layout_job(job);
    let cut = galley.elided;
    let w = PAD + glyph_w + GAP + galley.size().x + tail;
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, CHIP_H), egui::Sense::click());
    let resp = match cut {
        true => resp.on_hover_text(label),
        false => resp,
    };
    // The × sits on the chip and takes its hover, so the chip counts as
    // hovered while either is.
    let x = chip.removable.then(|| {
        let xr = egui::Rect::from_center_size(
            egui::pos2(rect.right() - X_INSET - X_W / 2.0, rect.center().y + X_DROP),
            egui::vec2(X_W, X_W),
        );
        (xr, ui.interact(xr, resp.id.with("x"), egui::Sense::click()))
    });
    let hovered = resp.hovered() || x.as_ref().is_some_and(|(_, r)| r.hovered());
    let p = ui.painter();
    let lit = chip.lit || (hovered && !chip.gone);
    // A scope at rest wears a softer outline, which hover brings to full.
    let ground = match chip.scope && lit {
        true => color::accent_a(20),
        false => ground,
    };
    p.rect_filled(rect, radius, ground);
    let outline = match (lit, chip.scope, chip.gone) {
        (true, ..) => Some(color::accent_300()),
        (false, true, false) => Some(color::accent_300().gamma_multiply(0.55)),
        (false, true, true) => Some(color::field_border()),
        (false, false, _) => None,
    };
    if let Some(c) = outline {
        p.rect_stroke(
            rect,
            radius,
            egui::Stroke::new(1.0, c),
            egui::StrokeKind::Inside,
        );
    }
    p.text(
        egui::pos2(rect.left() + PAD + glyph_w / 2.0, rect.center().y),
        egui::Align2::CENTER_CENTER,
        glyph,
        theme::icon_font(SMALL_PT),
        ink,
    );
    let text_at = egui::pos2(
        rect.left() + PAD + glyph_w + GAP,
        rect.center().y - galley.size().y / 2.0,
    );
    let text_w = galley.size().x;
    p.galley(text_at, galley, ink);
    if chip.gone {
        let y = rect.center().y;
        p.hline(
            text_at.x..=text_at.x + text_w,
            y,
            egui::Stroke::new(1.0, ink),
        );
    }
    let mut removed = false;
    if let Some((xr, xresp)) = x {
        let x_ink = match xresp.hovered() {
            true => color::text(),
            false => color::accent_300(),
        };
        ui.painter().text(
            xr.center(),
            egui::Align2::CENTER_CENTER,
            icon::X,
            theme::icon_font(CLOSE_GLYPH_PT),
            x_ink,
        );
        removed = xresp.on_hover_text("Remove").clicked();
    }
    LayerChipOut {
        resp,
        hovered,
        removed,
    }
}

/// Height of a [`level_bar`]: a reading, thinner than any control.
pub const LEVEL_BAR_H: f32 = 5.0;

/// How far above and below its ink a [`level_bar`] takes the pointer, since
/// [`LEVEL_BAR_H`] is too thin to aim at.
pub const LEVEL_BAR_HOVER_PAD: f32 = 6.0;

/// Where [`level_ink`] reaches amber.
const LEVEL_AMBER: f32 = 0.6;

/// Where [`level_ink`] is red: the share a level bar's reader is warned from.
pub const LEVEL_RED: f32 = 0.85;

/// The ink of a level bar filled to `share`: [`color::saved`] toward
/// [`color::warn`] until [`LEVEL_AMBER`], on toward [`color::danger`], red
/// from [`LEVEL_RED`]. One colour for the whole fill, so the bar's colour is
/// its level at a glance.
pub fn level_ink(share: f32) -> egui::Color32 {
    let s = share.clamp(0.0, 1.0);
    match s {
        _ if s >= LEVEL_RED => color::danger(),
        _ if s >= LEVEL_AMBER => color::warn().lerp_to_gamma(
            color::danger(),
            (s - LEVEL_AMBER) / (LEVEL_RED - LEVEL_AMBER),
        ),
        _ => color::saved().lerp_to_gamma(color::warn(), s / LEVEL_AMBER),
    }
}

/// A level bar `width` wide and [`LEVEL_BAR_H`] tall on the field hairline's ink,
/// its ends fully round, filled from the left to `share` (`0..=1`; at 0 the
/// track alone). A fill thinner than its height is drawn that wide, so 1% still
/// shows. Senses hover only, as `id`, [`LEVEL_BAR_HOVER_PAD`] past its ink; the
/// caller hangs the numbers on the response.
pub fn level_bar(ui: &mut egui::Ui, id: egui::Id, width: f32, share: f32) -> egui::Response {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, LEVEL_BAR_H), egui::Sense::empty());
    let ppp = ui.ctx().pixels_per_point();
    let snap = |v: f32| (v * ppp).round() / ppp;
    let rect = egui::Rect::from_min_max(
        egui::pos2(snap(rect.min.x), snap(rect.min.y)),
        egui::pos2(snap(rect.max.x), snap(rect.min.y) + LEVEL_BAR_H),
    );
    let round = egui::CornerRadius::same((LEVEL_BAR_H / 2.0).round() as u8);
    let p = ui.painter();
    p.rect_filled(rect, round, color::field_border());
    if share > 0.0 {
        let w = snap((rect.width() * share.min(1.0)).max(LEVEL_BAR_H));
        let ink = egui::Rect::from_min_size(rect.min, egui::vec2(w, LEVEL_BAR_H));
        p.rect_filled(ink, round, level_ink(share));
    }
    let band = rect.expand2(egui::vec2(0.0, LEVEL_BAR_HOVER_PAD));
    ui.interact(band, id, egui::Sense::hover())
}

/// A [`level_bar`] split into `parts`, each a share of the whole (`0..=1`) in
/// its own ink, laid end to end from the left with the round ends kept on the
/// track: what a total is made of, as the prototype export's size is.
pub fn level_bar_parts(
    ui: &mut egui::Ui,
    width: f32,
    parts: &[(f32, egui::Color32)],
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, LEVEL_BAR_H), egui::Sense::hover());
    let ppp = ui.ctx().pixels_per_point();
    let snap = |v: f32| (v * ppp).round() / ppp;
    let rect = egui::Rect::from_min_max(
        egui::pos2(snap(rect.min.x), snap(rect.min.y)),
        egui::pos2(snap(rect.max.x), snap(rect.min.y) + LEVEL_BAR_H),
    );
    let round = egui::CornerRadius::same((LEVEL_BAR_H / 2.0).round() as u8);
    let p = ui.painter_at(rect);
    p.rect_filled(rect, round, color::field_border());
    // Each part a square slice, the whole clipped to the track's round ends.
    let mut x = rect.left();
    let mut ends = Vec::new();
    for (share, ink) in parts {
        let w = rect.width() * share.clamp(0.0, 1.0);
        if w <= 0.0 {
            continue;
        }
        let r =
            egui::Rect::from_min_size(egui::pos2(snap(x), rect.top()), egui::vec2(w, LEVEL_BAR_H));
        ends.push((r, *ink));
        x += w;
    }
    let (first, last) = (0, ends.len().saturating_sub(1));
    for (i, (r, ink)) in ends.iter().enumerate() {
        let mut corners = egui::CornerRadius::ZERO;
        if i == first {
            (corners.nw, corners.sw) = (round.nw, round.sw);
        }
        if i == last && (r.right() - rect.right()).abs() < 0.5 {
            (corners.ne, corners.se) = (round.ne, round.se);
        }
        p.rect_filled(*r, corners, *ink);
    }
    resp
}

/// The side of a [`level_bar_legend`] entry's chip: the cap height of its
/// [`CAPTION_PT`] words.
pub const LEGEND_CHIP: f32 = 8.0;

/// The legend under a [`level_bar_parts`]: each part's chip in its ink, then
/// its words at [`CAPTION_PT`] in `text::faint()`, entries wrapping across the
/// width [`CARD_COL_GAP`] apart.
pub fn level_bar_legend(ui: &mut egui::Ui, parts: &[(String, egui::Color32)]) {
    /// Between a chip and its words.
    const CHIP_GAP: f32 = 5.0;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = CARD_COL_GAP;
        for (words, ink) in parts {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = CHIP_GAP;
                let (r, _) = ui.allocate_exact_size(
                    egui::vec2(LEGEND_CHIP, LEGEND_CHIP),
                    egui::Sense::hover(),
                );
                ui.painter().rect_filled(r, LEVEL_BAR_H / 2.0, *ink);
                ui.label(
                    egui::RichText::new(words)
                        .size(CAPTION_PT)
                        .color(theme::text::faint()),
                );
            });
        }
    });
}

/// The drag grip on a reorderable row: a six-dot glyph, sensing drag rather than
/// click, pulled back into the field's left margin by 3px. `enabled: false` (a
/// list of one) draws the identical glyph and does not drag, so the row does not
/// jump as paints are added.
///
/// The hit target is the whole left end of the field, `row_h` tall and reaching
/// back through [`FIELD_PAD_X`] to the hairline. It stops at the glyph's right
/// edge and leaves the 9pt gap to the colour chip, which is used on every paint.
pub fn grip(ui: &mut egui::Ui, enabled: bool, row_h: f32) -> egui::Response {
    // Always allocated so the chip lands in the same place; it senses nothing,
    // the press is read from the wider rect below (see [`icon_button_padded`]).
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(11.0, 20.0), egui::Sense::empty());
    let resp = if enabled {
        let hit = egui::Rect::from_min_max(
            egui::pos2(
                rect.left() - FIELD_PAD_X - FIELD_BORDER_H / 2.0,
                rect.center().y - row_h / 2.0,
            ),
            egui::pos2(rect.right(), rect.center().y + row_h / 2.0),
        );
        // The bare flag: `Sense::drag()` adds `FOCUSABLE`, a tab stop no key can use.
        ui.interact(hit, resp.id.with("grab"), egui::Sense::DRAG)
    } else {
        resp
    };
    let live = enabled && (resp.hovered() || resp.dragged());
    let fg = if live {
        theme::text::muted()
    } else {
        theme::text::faint()
    };
    ui.painter().text(
        rect.center() - egui::vec2(3.0, 0.0),
        egui::Align2::CENTER_CENTER,
        icon::DOTS_SIX_VERTICAL,
        theme::icon_font(14.0),
        fg,
    );
    if live {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
    }
    if enabled {
        return resp.on_hover_text("Drag to reorder");
    }
    resp
}

/// While a row is carried by its [`grip`] (a press still down), or a grid
/// track chip by itself: the closed hand, as the open one shows over a grip,
/// and a repaint, so what is carried follows the pointer. Every list that
/// reorders by dragging asks it each frame of the carry.
pub fn carry_cursor(ctx: &egui::Context) {
    ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
    ctx.request_repaint();
}

/// Whether a hairline `width` points wide wants its centre on a pixel centre
/// rather than a pixel edge, at this display scale.
///
/// An odd device width covers whole pixels only when centred on one, an even one
/// only on the boundary between two; the parity is `floor(width × ppp)`.
pub fn hairline_on_pixel_centre(ppp: f32, width: f32) -> bool {
    (width * ppp).floor() as i32 % 2 == 1
}

/// A hairline's coordinate snapped to the nearest grid position of the right
/// parity, so it covers whole physical pixels and stays inside its column
/// (within half a device pixel). Used by [`rule`], [`popup_rule`],
/// `ui::section` and the canvas guides.
///
/// The two arms are not interchangeable: `floor + 0.5` is the nearest pixel centre
/// and `round` the nearest edge, each up to a whole pixel out for the other's
/// parity. A line exactly on a pixel edge is a tie the odd arm breaks rightward by
/// [`HAIRLINE_TIE`], so float noise cannot flip it; the pixel grid's
/// `grid_ink::on_line` breaks it the same way.
pub fn hairline_in_column(centre: f32, ppp: f32, width: f32) -> f32 {
    let device = centre * ppp;
    match hairline_on_pixel_centre(ppp, width) {
        true => ((device + HAIRLINE_TIE).floor() + 0.5) / ppp,
        false => device.round() / ppp,
    }
}

/// How far past a pixel edge, in device pixels, a line on it is counted: more
/// than the float noise a screen position carries, far less than anything seen.
/// The pixel grid's own, so the grid and a guide on one unit share a pixel.
pub const HAIRLINE_TIE: f32 = mastik_render::grid_ink::TIE;

/// The 1px rule the Align row uses to part its three groups, allocated at the
/// row's full height and painted 16px tall (a `Separator` would claim the whole
/// remaining width), snapped by [`hairline_in_column`].
pub fn rule(ui: &mut egui::Ui, row_h: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(1.0, row_h), egui::Sense::empty());
    let half = 8.0_f32.min(row_h * 0.5);
    let ppp = ui.ctx().pixels_per_point();
    let x = hairline_in_column(rect.center().x, ppp, 1.0);
    ui.painter().line_segment(
        [
            egui::pos2(x, rect.center().y - half),
            egui::pos2(x, rect.center().y + half),
        ],
        egui::Stroke::new(1.0, sep_ink()),
    );
}

/// Paint a locked layer's filled lock ([`theme::icon::LOCK_SIMPLE_FILL`]) centred
/// on `center` and turned by `rot`, so a mark can follow a rotated frame. `size` is
/// the em size the glyph is set at.
pub fn paint_lock_filled(
    painter: &egui::Painter,
    center: egui::Pos2,
    size: f32,
    color: egui::Color32,
    rot: f32,
) {
    paint_glyph_centred(
        painter,
        theme::icon::LOCK_SIMPLE_FILL,
        center,
        size,
        color,
        rot,
    );
}

/// Paint a main component's filled hexagon ([`theme::icon::HEXAGON_FILL`]) centred
/// on `center`, where [`theme::icon::HEXAGON`] would sit at the same `size`.
pub fn paint_hexagon_filled(
    painter: &egui::Painter,
    center: egui::Pos2,
    size: f32,
    color: egui::Color32,
) {
    paint_glyph_centred(painter, theme::icon::HEXAGON_FILL, center, size, color, 0.0);
}

/// Set one icon glyph with the middle of its em box on `center`, turned by `rot`
/// about that point. Every icon is drawn centred in its em box, so its ink is
/// centred there too.
pub(crate) fn paint_glyph_centred(
    painter: &egui::Painter,
    glyph: &str,
    center: egui::Pos2,
    size: f32,
    color: egui::Color32,
    rot: f32,
) {
    let galley = painter.layout_no_wrap(glyph.to_owned(), theme::icon_font(size), color);
    let pos = center - egui::emath::Rot2::from_angle(rot) * (galley.size() / 2.0);
    painter.add(egui::epaint::TextShape::new(pos, galley, color).with_angle(rot));
}

/// The loading spinner: [`icon::CIRCLE_NOTCH`] turning about `center`, one turn a
/// second at egui time `now`. The caller asks for the frames that turn it.
pub fn paint_spinner(
    painter: &egui::Painter,
    center: egui::Pos2,
    size: f32,
    color: egui::Color32,
    now: f64,
) {
    let angle = (now * std::f64::consts::TAU % std::f64::consts::TAU) as f32;
    paint_glyph_centred(painter, icon::CIRCLE_NOTCH, center, size, color, angle);
}

/// A spelling squiggle from `a` to `b` in screen points: a zigzag of a fixed
/// size whatever the zoom, so it reads as chrome, not as the text's own ink.
pub fn paint_squiggle(painter: &egui::Painter, a: egui::Pos2, b: egui::Pos2) {
    paint_squiggle_in(painter, a, b, color::danger());
}

/// [`paint_squiggle`] in `ink`: the script editor's warnings are amber.
pub fn paint_squiggle_in(
    painter: &egui::Painter,
    a: egui::Pos2,
    b: egui::Pos2,
    ink: egui::Color32,
) {
    const STEP: f32 = 2.0;
    const RISE: f32 = 1.5;
    let along = b - a;
    let len = along.length();
    if len < STEP {
        return;
    }
    let dir = along / len;
    let up = egui::vec2(dir.y, -dir.x) * RISE;
    let n = (len / STEP) as usize;
    let points: Vec<egui::Pos2> = (0..=n)
        .map(|i| a + dir * (i as f32 * STEP) + if i % 2 == 0 { -up } else { up } * 0.5)
        .collect();
    painter.add(egui::Shape::line(points, egui::Stroke::new(1.0, ink)));
}

/// [`paint_spinner`] laid out as a widget: a `size` square, turning, with the
/// frames it needs asked for.
pub fn spinner(ui: &mut egui::Ui, size: f32, color: egui::Color32) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    let now = ui.input(|i| i.time);
    paint_spinner(ui.painter(), rect.center(), size, color, now);
    ui.ctx().request_repaint();
    resp
}

/// The app's mark, `icons/icon-64.png`, compiled in for the top bars: 64 pixels
/// for a mark drawn at 26 points, so a 2× display still has artwork to sample.
static LOGO_PNG: &[u8] = include_bytes!("../../../../icons/icon-64.png");

/// The app's mark, painted into `rect`, with a rounded hover fill behind it when
/// `lit`.
///
/// The texture is uploaded on the first call and kept in egui's memory, shared by
/// both screens.
pub(crate) fn logo(ui: &egui::Ui, rect: egui::Rect, lit: bool) {
    let id = egui::Id::unique("mastik-logo");
    // Read into a local: two `Context` accessors nested deadlock (CLAUDE.md).
    let cached = ui.ctx().data(|d| d.get_temp::<egui::TextureHandle>(id));
    let texture = cached.unwrap_or_else(|| {
        let icon = eframe::icon_data::from_png_bytes(LOGO_PNG)
            .expect("the bundled logo is not a valid PNG");
        let image = egui::ColorImage::from_rgba_unmultiplied(
            [icon.width as usize, icon.height as usize],
            &icon.rgba,
        );
        let options =
            egui::TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear));
        let handle = ui.ctx().load_texture("mastik-logo", image, options);
        ui.ctx().data_mut(|d| d.insert_temp(id, handle.clone()));
        handle
    });
    if lit {
        ui.painter().rect_filled(
            rect.expand(3.0),
            egui::CornerRadius::same(7),
            color::hover(),
        );
    }
    let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
    ui.painter()
        .image(texture.id(), rect, uv, egui::Color32::WHITE);
}

#[cfg(test)]
mod pulse_tests {
    use super::{PULSE_HOLD, PULSE_RAMP, pulse_alpha};

    /// `pulse_alpha` runs whole, down to half, held, back to whole, held, repeating.
    #[test]
    fn the_pulse_dips_to_half_holds_and_comes_back() {
        let e = 0.01;
        assert_eq!(pulse_alpha(0.0), 1.0, "whole at the click");
        assert!(pulse_alpha(PULSE_RAMP * 0.5) < 1.0 && pulse_alpha(PULSE_RAMP * 0.5) > 0.5);
        assert_eq!(pulse_alpha(PULSE_RAMP + e), 0.5, "held at half");
        assert_eq!(pulse_alpha(PULSE_RAMP + PULSE_HOLD - e), 0.5);
        let back = 2.0 * PULSE_RAMP + PULSE_HOLD;
        assert!(pulse_alpha(back - PULSE_RAMP * 0.5) > 0.5, "coming back");
        assert_eq!(pulse_alpha(back + e), 1.0, "held whole");
        let period = 2.0 * (PULSE_RAMP + PULSE_HOLD);
        assert_eq!(pulse_alpha(period + PULSE_RAMP + e), 0.5, "and again");
    }
}

#[cfg(test)]
mod logo_tests {
    //! Plain backticks in this module's prose: `cargo doc` cannot see a `cfg(test)` module.
    use super::*;

    /// The mark is the 64px artwork with a transparent ground, and its texture is uploaded once.
    ///
    /// flip: dropping the `insert_temp` that keeps the handle → fails "the texture is kept".
    #[test]
    fn the_logo_is_the_64px_mark_and_uploads_once() {
        let icon = eframe::icon_data::from_png_bytes(LOGO_PNG).unwrap();
        assert_eq!((icon.width, icon.height), (64, 64));
        let alpha_at = |x: usize, y: usize| icon.rgba[(y * 64 + x) * 4 + 3];
        assert_eq!(alpha_at(0, 0), 0, "a transparent corner");
        assert_eq!(alpha_at(32, 32), 0, "the m's middle stem is cut out");
        assert_eq!(alpha_at(7, 37), 255, "solid ink on the drop");

        let ctx = crate::theme::test_context();
        let rect = egui::Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(26.0, 26.0));
        let mut ids = Vec::new();
        for _ in 0..3 {
            let _ = ctx.run_ui(Default::default(), |ui| {
                logo(ui, rect, false);
                ids.push(
                    ui.ctx()
                        .data(|d| {
                            d.get_temp::<egui::TextureHandle>(egui::Id::unique("mastik-logo"))
                        })
                        .map(|t| t.id()),
                );
            });
        }
        assert!(ids[0].is_some(), "the texture is kept");
        assert!(ids.iter().all(|i| *i == ids[0]), "and reused: {ids:?}");
    }
}

#[cfg(test)]
mod level_bar_tests {
    use super::*;

    /// One level bar drawn in a 600-tall column: the column's cursor before and
    /// after, the response's rect, and the painted rects in paint order.
    fn drawn(share: f32) -> (f32, f32, egui::Rect, Vec<(egui::Rect, egui::Color32)>) {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let (mut before, mut after, mut band) = (0.0, 0.0, egui::Rect::NOTHING);
        let out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(400.0, 600.0),
                )),
                ..Default::default()
            },
            |ui| {
                ui.set_min_height(600.0);
                before = ui.cursor().top();
                band = level_bar(ui, egui::Id::unique("probe-level-bar"), 376.0, share).rect;
                after = ui.cursor().top();
            },
        );
        let rects = out
            .shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                egui::Shape::Rect(r) => Some((r.rect, r.fill)),
                _ => None,
            })
            .collect();
        (before, after, band, rects)
    }

    /// A level bar takes its 5 and no more of a tall column, and senses 6 past
    /// it above and below; its fill is the level's ink over the full track.
    /// flip: `level_bar` allocating `ui.available_size()` → fails at "takes its height".
    #[test]
    fn a_level_bar_takes_its_height_and_fills_to_its_share() {
        let (before, after, band, rects) = drawn(0.35);
        let spacing = 6.0; // the theme's item spacing, after the bar
        assert!(
            (after - before - LEVEL_BAR_H - spacing).abs() < 0.51,
            "takes its height: {} from a 600 column",
            after - before
        );
        assert!(
            (band.height() - LEVEL_BAR_H - 2.0 * LEVEL_BAR_HOVER_PAD).abs() < 0.01,
            "senses past its ink: {band:?}"
        );
        assert_eq!(rects.len(), 2, "the track, then the fill: {rects:?}");
        assert!((rects[0].0.width() - 376.0).abs() < 0.51, "{rects:?}");
        assert!(
            (rects[1].0.width() - 376.0 * 0.35).abs() < 0.51,
            "{rects:?}"
        );
        assert_eq!(rects[1].1, level_ink(0.35));
    }

    /// A sliver of a share is still drawn its height wide; a share of 0 is the
    /// track alone.
    #[test]
    fn a_level_bars_sliver_and_empty() {
        let (.., rects) = drawn(0.001);
        assert!((rects[1].0.width() - LEVEL_BAR_H).abs() < 0.51, "{rects:?}");
        let (.., rects) = drawn(0.0);
        assert_eq!(rects.len(), 1);
    }

    /// The level's ink: green when empty, amber at 60%, red from 85% on.
    #[test]
    fn the_level_ink_runs_green_to_red() {
        assert_eq!(level_ink(0.0), color::saved());
        assert_eq!(level_ink(LEVEL_AMBER), color::warn());
        assert_eq!(level_ink(LEVEL_RED), color::danger());
        assert_eq!(level_ink(1.4), color::danger());
        assert_ne!(level_ink(0.3), color::saved(), "mixed between stops");
    }
}

#[cfg(test)]
mod hairline_tests {
    //! The device-pixel snap the chrome's three rules share.

    use super::*;

    /// How much of each device pixel a `width`-point line centred at `at` covers (a copy of the helper in `rulers.rs`).
    fn coverage(at: f32, ppp: f32, width: f32) -> Vec<f32> {
        let centre = at * ppp;
        let (lo, hi) = (centre - width * ppp / 2.0, centre + width * ppp / 2.0);
        let mut out = Vec::new();
        let mut p = lo.floor();
        while p < hi - 1e-6 {
            out.push((p + 1.0).min(hi) - p.max(lo));
            p += 1.0;
        }
        out
    }

    /// A 1pt hairline covers whole device pixels at an even integer scale; fractional scales give the best a fractional width can.
    ///
    /// flip: `hairline_on_pixel_centre` forced to `true` → fails at ppp 2.0 (`[0.5, 1.0, 0.5]` against `[1.0, 1.0]`) and at no other scale.
    #[test]
    fn a_hairline_covers_whole_pixels_wherever_the_scale_allows_it() {
        for (ppp, want) in [
            (1.0f32, vec![1.0f32]),
            (1.25, vec![0.125, 1.0, 0.125]),
            (1.5, vec![0.25, 1.0, 0.25]),
            (1.75, vec![0.375, 1.0, 0.375]),
            (2.0, vec![1.0, 1.0]),
            (3.0, vec![1.0, 1.0, 1.0]),
        ] {
            let got = coverage(hairline_in_column(100.3, ppp, 1.0), ppp, 1.0);
            assert_eq!(got.len(), want.len(), "at ppp {ppp}: {got:?}");
            for (g, w) in got.iter().zip(&want) {
                assert!((g - w).abs() < 1e-4, "at ppp {ppp}: {got:?} want {want:?}");
            }
        }
    }

    /// The snap never moves a rule more than half a device pixel from its column's centre.
    ///
    /// flip: odd arm as `(round + 0.5)` → fails at ppp 1.0 (1.0pt drift); even arm as `floor` → fails at ppp 2.0 (0.4975pt against 0.25).
    #[test]
    fn the_snap_never_pushes_a_rule_out_of_its_own_column() {
        for ppp in [1.0f32, 1.25, 1.5, 1.75, 2.0, 3.0] {
            let mut worst = 0.0f32;
            for k in 0..400 {
                let centre = 100.0 + k as f32 / 400.0;
                worst = worst.max((hairline_in_column(centre, ppp, 1.0) - centre).abs());
            }
            assert!(
                worst <= 0.5 / ppp + 1e-4,
                "at ppp {ppp} the snap moved a 1pt rule {worst:.4}pt from its centre, \
                 where half a device pixel is {:.4}pt — so it is drifting further out \
                 of its own column than the grid costs",
                0.5 / ppp
            );
        }
    }

    /// `ui::rule` paints its `LineSegment` on the snapped coordinate at 200%; the arithmetic tests above would pass beside a call site with its own copy.
    #[test]
    fn the_align_rows_divider_paints_on_the_snapped_coordinate() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        ctx.set_pixels_per_point(2.0);
        let out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(400.0, 200.0),
                )),
                ..Default::default()
            },
            |ui| {
                ui.horizontal(|ui| {
                    ui.add_space(10.3);
                    rule(ui, 24.0);
                });
            },
        );
        let segments: Vec<[egui::Pos2; 2]> = out
            .shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::LineSegment { points, .. } => Some(*points),
                _ => None,
            })
            .collect();
        assert_eq!(segments.len(), 1, "one rule, one segment: {segments:?}");
        let [a, b] = segments[0];
        assert!(
            (a.x - b.x).abs() < 1e-6,
            "the divider is vertical: {a:?} {b:?}"
        );
        assert!(
            (a.x * 2.0 - (a.x * 2.0).round()).abs() < 1e-4,
            "at 200% a 2-device-pixel line must land on a pixel edge; it painted at \
             x = {} (device {})",
            a.x,
            a.x * 2.0
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The filled lock and hexagon land centred on the point they are given, the
    /// lock also when turned with a rotated frame.
    ///
    /// flip: `paint_glyph_centred` placing the galley's corner on `center` → fails
    /// at the centring assertion.
    #[test]
    fn the_filled_marks_centre_on_their_point() {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let centre = egui::pos2(40.0, 30.0);
        for (name, rot) in [
            ("lock", 0.0),
            ("lock", std::f32::consts::FRAC_PI_2),
            ("hexagon", 0.0),
        ] {
            let out = ctx.run_ui(Default::default(), |ui| {
                let p = ui.painter();
                if name == "lock" {
                    paint_lock_filled(p, centre, 16.0, egui::Color32::WHITE, rot);
                } else {
                    paint_hexagon_filled(p, centre, 16.0, egui::Color32::WHITE);
                }
            });
            let texts: Vec<_> = out
                .shapes
                .iter()
                .filter_map(|c| match &c.shape {
                    egui::Shape::Text(t) => Some(t),
                    _ => None,
                })
                .collect();
            assert_eq!(texts.len(), 1, "{name}: one glyph");
            let at = texts[0].visual_bounding_rect().center();
            assert!(
                at.distance(centre) < 1.0,
                "{name} at {rot} lands at {at:?}, not on {centre:?}"
            );
        }
    }

    /// A rule's hairline sits on the device-pixel grid its width needs, within half a pixel of its column's centre, at several scales.
    #[test]
    fn a_rules_hairline_lands_on_a_pixel_inside_its_own_column() {
        for ppp in [1.0_f32, 1.25, 1.5, 2.0] {
            let ctx = crate::theme::test_context();
            crate::theme::install(&ctx);
            ctx.set_pixels_per_point(ppp);
            let _ = ctx.run_ui(Default::default(), |_| {});

            // A fractional origin: start the row with something of non-integer width.
            let mut column = egui::Rect::NOTHING;
            let out = ctx.run_ui(Default::default(), |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    menu_head(ui, egui::RichText::new("100%").size(11.5), 5.0, false);
                    column = ui.scope(|ui| rule(ui, 16.0)).response.rect;
                });
            });
            let painted: Vec<f32> = out
                .shapes
                .iter()
                .filter_map(|c| match &c.shape {
                    egui::Shape::LineSegment { points, .. } if points[0].x == points[1].x => {
                        Some(points[0].x)
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(painted.len(), 1, "{ppp}x: expected one hairline");
            let x = painted[0];

            let device = x * ppp;
            let want_centre = hairline_on_pixel_centre(ppp, 1.0);
            let off = match want_centre {
                true => (device - device.floor() - 0.5).abs(),
                false => (device - device.round()).abs(),
            };
            assert!(
                off < 1e-3,
                "{ppp}x: a 1pt line is {} device pixels, so it wants a pixel {}; \
                 the hairline at {x} is {device} in device space",
                (1.0 * ppp).floor(),
                if want_centre { "centre" } else { "edge" }
            );
            let drift = (x - column.center().x).abs();
            assert!(
                drift <= 0.5 / ppp + 1e-3,
                "{ppp}x: hairline at {x} is {drift} from the centre of {column:?}, \
                 more than the half-pixel the grid costs"
            );
        }
    }
}
