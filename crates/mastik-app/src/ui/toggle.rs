//! Tick boxes, toggle rows, segmented controls and switches.

use super::*;

/// The side of a [`paint_tick_box`].
pub const TICK_BOX: f32 = 14.0;

/// How a list row whose box is unticked fades its ink: still legible, plainly
/// left out (tokens import's rows, Colour review's skipped members).
pub const UNTICKED_FADE: f32 = 0.7;

/// The box of a [`tick_box`], centred on `at`, for a list row that carries one
/// (tokens import's, Colour review's): the accent with a check when `on`, else a
/// ring that brightens under the pointer.
pub fn paint_tick_box(p: &egui::Painter, at: egui::Pos2, on: bool, hovered: bool) {
    let tick = egui::Rect::from_center_size(at, egui::vec2(TICK_BOX, TICK_BOX));
    if on {
        p.rect_filled(tick, 3.0, color::accent());
        p.text(
            tick.center(),
            egui::Align2::CENTER_CENTER,
            icon::CHECK,
            theme::icon_font(10.0),
            color::accent_ink(),
        );
    } else {
        let ring = match hovered {
            true => color::text_a(140),
            false => color::text_a(90),
        };
        p.rect_stroke(
            tick,
            3.0,
            egui::Stroke::new(1.0, ring),
            egui::StrokeKind::Inside,
        );
    }
}

/// A tick box, its label and an optional faint note after it, one
/// [`MENU_ROW_H`] row whose whole width is the target and a tab stop.
pub fn tick_box(ui: &mut egui::Ui, label: &str, note: &str, on: &mut bool) -> egui::Response {
    /// The box, and the gaps after it and after the label.
    const BOX: f32 = TICK_BOX;
    const GAP: f32 = TICK_LABEL_X - TICK_BOX;
    const NOTE_GAP: f32 = 5.0;
    let font = egui::FontId::proportional(CONTROL_PT);
    let galley = ui.fonts_mut(|f| f.layout_no_wrap(label.to_owned(), font.clone(), color::text()));
    let note_g = ui.fonts_mut(|f| f.layout_no_wrap(note.to_owned(), font, theme::text::faint()));
    let (rect, resp) = ui.allocate_exact_size(
        egui::vec2(
            BOX + GAP + galley.size().x + NOTE_GAP + note_g.size().x,
            MENU_ROW_H,
        ),
        egui::Sense::click(),
    );
    let p = ui.painter();
    let tick = egui::Rect::from_min_size(
        egui::pos2(rect.left(), rect.center().y - BOX / 2.0),
        egui::vec2(BOX, BOX),
    );
    paint_tick_box(p, tick.center(), *on, resp.hovered());
    let x = tick.right() + GAP;
    let w = galley.size().x;
    p.galley(
        egui::pos2(x, rect.center().y - galley.size().y / 2.0),
        galley,
        color::text(),
    );
    p.galley(
        egui::pos2(x + w + NOTE_GAP, rect.center().y - note_g.size().y / 2.0),
        note_g,
        theme::text::faint(),
    );
    if resp.clicked() {
        *on = !*on;
    }
    resp
}

/// Where a [`tick_box`]'s label starts from the box's left edge: the box and the
/// gap after it.
pub const TICK_LABEL_X: f32 = TICK_BOX + 7.0;

/// A [`tick_box`] across a card's list (the import card's options): `count` faint
/// at the right end and, when given, `sub` wrapped faint under the label, lined up
/// with it. Answers the box's response; the caller flips `on` through it.
pub fn tick_box_row(
    ui: &mut egui::Ui,
    label: &str,
    count: &str,
    sub: &str,
    on: &mut bool,
) -> egui::Response {
    let w = ui.available_width();
    let row = ui.allocate_ui_with_layout(
        egui::vec2(w, MENU_ROW_H),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| tick_box(ui, label, "", on),
    );
    ui.painter().text(
        egui::pos2(row.response.rect.left() + w, row.response.rect.center().y),
        egui::Align2::RIGHT_CENTER,
        count,
        egui::FontId::proportional(SMALL_PT),
        theme::text::faint(),
    );
    if !sub.is_empty() {
        ui.horizontal(|ui| {
            ui.add_space(TICK_LABEL_X);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(sub)
                        .size(CAPTION_PT)
                        .color(theme::text::faint()),
                )
                .wrap(),
            );
        });
    }
    row.inner
}

/// What a [`tick_row`]'s box says.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tick {
    /// Ticked or not; the row is a click target and its caller flips it.
    Open(bool),
    /// Ticked and not the user's to change — what comes with the rest, as a kit
    /// update's variables do. Drawn faded.
    Fixed,
    /// Not offered: a dead box and dimmed words, its reason the row's tooltip
    /// (a locked layer in *Bind other uses*).
    Dead,
}

/// A [`tick_row`]'s leading mark: a glyph, or a colour's chip, or none, the
/// name then taking the mark's column.
#[derive(Clone, Copy, Debug)]
pub enum RowMark {
    None,
    Glyph(&'static str),
    Chip(egui::Color32),
}

/// What a [`tick_row`] shows on its right: a faint word, or two chips with an
/// arrow between (a colour's old → new).
#[derive(Clone, Debug)]
pub enum RowTail {
    None,
    Text(String),
    Chips(egui::Color32, egui::Color32),
}

/// A [`tick_row`]'s box in state `tick`, centred on `at`: a [`paint_tick_box`],
/// faded for [`Tick::Fixed`], an empty faint outline for [`Tick::Dead`]. For a
/// row that lays its own words out but takes the same box.
pub fn paint_tick(p: &egui::Painter, at: egui::Pos2, tick: Tick, hovered: bool) {
    match tick {
        Tick::Open(on) => paint_tick_box(p, at, on, hovered),
        Tick::Fixed => {
            let mut faded = p.clone();
            faded.multiply_opacity(TICK_FIXED_FADE);
            paint_tick_box(&faded, at, true, false);
        }
        Tick::Dead => {
            p.rect_stroke(
                egui::Rect::from_center_size(at, egui::vec2(TICK_BOX, TICK_BOX)),
                3.0,
                egui::Stroke::new(1.0, color::text_a(40)),
                egui::StrokeKind::Inside,
            );
        }
    }
}

/// How far a [`Tick::Fixed`] box fades, so it reads as settled rather than as
/// one more choice.
pub const TICK_FIXED_FADE: f32 = 0.45;

/// How far a [`Tick::Dead`] row's words fade: tokens import's kit rows' half,
/// fainter than an unticked row, since no click brings it in.
pub const TICK_DEAD_FADE: f32 = 0.5;

/// One row of a ticked list inside a popover (the kit update review, *Bind other
/// uses*): [`paint_tick_box`] at the menu's inset, a mark in the menu glyph's
/// column, the name at [`SMALL_PT`] and a faint tail on the right, one
/// [`MENU_ROW_H`] row of `w` with [`list_row_ground`] under the pointer. An
/// unticked row's words fade by [`UNTICKED_FADE`]. A name too long for the row is
/// cut with an ellipsis and leads the tooltip, before `tip`. The caller flips the
/// tick on the answer's click; only [`Tick::Open`] senses one.
pub fn tick_row(
    ui: &mut egui::Ui,
    w: f32,
    tick: Tick,
    mark: RowMark,
    name: &str,
    tail: RowTail,
    tip: Option<&str>,
) -> egui::Response {
    /// The menu's inset, before the box.
    const INSET: f32 = 8.0;
    /// The name's start: past the mark, which sits in the menu glyph's column.
    const NAME_X: f32 = MENU_LABEL_X + 16.0;
    let sense = match tick {
        Tick::Open(_) => egui::Sense::click(),
        _ => egui::Sense::hover(),
    };
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, MENU_ROW_H), sense);
    let hovered = resp.hovered() && matches!(tick, Tick::Open(_));
    list_row_ground(ui.painter(), rect, false, hovered);
    let y = rect.center().y;
    let at = egui::pos2(rect.left() + INSET + TICK_BOX / 2.0, y);
    let mut p = ui.painter().clone();
    paint_tick(&p, at, tick, hovered);
    match tick {
        Tick::Open(false) => p.multiply_opacity(UNTICKED_FADE),
        Tick::Dead => p.multiply_opacity(TICK_DEAD_FADE),
        _ => {}
    }
    let chip = |x: f32, c| {
        paint_colour_chip(
            &p,
            egui::Rect::from_center_size(egui::pos2(x + 5.0, y), egui::vec2(10.0, 10.0)),
            c,
        );
    };
    let mark_x = rect.left() + MENU_LABEL_X;
    let name_x = match mark {
        RowMark::None => mark_x,
        _ => rect.left() + NAME_X,
    };
    match mark {
        RowMark::None => {}
        RowMark::Chip(c) => chip(mark_x, c),
        RowMark::Glyph(g) => {
            p.text(
                egui::pos2(mark_x, y),
                egui::Align2::LEFT_CENTER,
                g,
                theme::icon_font(11.0),
                theme::text::dim(),
            );
        }
    }
    // The tail first, so the name is cut short of it rather than under it.
    let right = rect.right() - INSET;
    let tail_left = match tail {
        RowTail::None => right,
        RowTail::Text(t) => p
            .text(
                egui::pos2(right, y),
                egui::Align2::RIGHT_CENTER,
                t,
                egui::FontId::proportional(CAPTION_PT),
                theme::text::faint(),
            )
            .left(),
        RowTail::Chips(a, b) => {
            chip(right - 10.0, b);
            let arrow = p.text(
                egui::pos2(right - 14.0, y),
                egui::Align2::RIGHT_CENTER,
                icon::ARROW_RIGHT,
                theme::icon_font(10.0),
                theme::text::faint(),
            );
            chip(arrow.left() - 14.0, a);
            arrow.left() - 14.0
        }
    };
    let (galley, cut) = cut_line(
        &p,
        name,
        egui::FontId::proportional(SMALL_PT),
        color::text(),
        tail_left - 8.0 - name_x,
    );
    p.galley(
        egui::pos2(name_x, y - galley.size().y / 2.0),
        galley,
        color::text(),
    );
    match (cut, tip) {
        (true, Some(tip)) => resp.on_hover_text(format!("{name} · {tip}")),
        (true, None) => resp.on_hover_text(name),
        (false, Some(tip)) => resp.on_hover_text(tip),
        (false, None) => resp,
    }
}

/// The side of a [`field_toggle`]: a segment cell's height, so a toggle inside a
/// field lights as a [`segmented`] cell does.
pub const FIELD_TOGGLE: egui::Vec2 = egui::vec2(24.0, CONTROL_H - 6.0);

/// A switch that lives inside a text field (Find's and Batch rename's `Aa`, `.*`,
/// `Ab`): lit as a [`segmented`] cell is, with `text` at [`SMALL_PT`] (`mono` for the
/// regex dot-star). Flips `on` on a click; `tip` says what it matches.
pub fn field_toggle(
    ui: &mut egui::Ui,
    text: &str,
    tip: &str,
    on: &mut bool,
    mono: bool,
) -> egui::Response {
    let font = match mono {
        true => egui::FontId::monospace(SMALL_PT),
        false => egui::FontId::proportional(SMALL_PT),
    };
    let (rect, resp) = ui.allocate_exact_size(FIELD_TOGGLE, egui::Sense::click());
    segment_ground(ui.painter(), rect, *on, resp.hovered());
    let ink = match *on {
        true => color::text(),
        false => theme::text::dim(),
    };
    ui.painter()
        .text(rect.center(), egui::Align2::CENTER_CENTER, text, font, ink);
    let resp = resp.on_hover_text(tip);
    if resp.clicked() {
        *on = !*on;
    }
    resp
}

/// A full-width switch inside a popover: leading glyph, label, and a tick or a
/// dash pinned to the right (the Export settings card). [`button_face`]'s four
/// states rather than a checkbox, so the whole row is the target; off draws a dash,
/// since an empty right-hand column reads as unfinished loading.
pub fn toggle_row(
    ui: &mut egui::Ui,
    glyph: &str,
    label: &str,
    state: FieldButton,
    size: egui::Vec2,
) -> egui::Response {
    toggle_row_ticked(ui, glyph, label, state, state == FieldButton::On, size)
}

/// A [`toggle_row`] that is on and cannot be turned off here: dimmed, with its
/// tick. The caller owes it a tooltip saying why (an icon file's *Pad to square*).
pub fn toggle_row_held(
    ui: &mut egui::Ui,
    glyph: &str,
    label: &str,
    size: egui::Vec2,
) -> egui::Response {
    toggle_row_ticked(ui, glyph, label, FieldButton::Disabled, true, size)
}

/// The one implementation behind [`toggle_row`] and [`toggle_row_held`].
fn toggle_row_ticked(
    ui: &mut egui::Ui,
    glyph: &str,
    label: &str,
    state: FieldButton,
    ticked: bool,
    size: egui::Vec2,
) -> egui::Response {
    // A field's inset and glyph gap, so a toggle row's glyph and word line up
    // with the value fields stacked above and below it.
    const PAD_X: f32 = FIELD_PAD_X;
    const GAP: f32 = GLYPH_TEXT_GAP;
    let scale = Scale::of(size.y);
    let glyph_pt = scale.glyph_pt();
    let (rect, resp, fg) = button_face(ui, size, state);
    let p = ui.painter();
    p.text(
        egui::pos2(rect.left() + PAD_X + glyph_pt / 2.0, rect.center().y),
        egui::Align2::CENTER_CENTER,
        glyph,
        theme::icon_font(glyph_pt),
        fg,
    );
    p.text(
        egui::pos2(rect.left() + PAD_X + glyph_pt + GAP, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(scale.text_pt()),
        fg,
    );
    p.text(
        egui::pos2(rect.right() - PAD_X, rect.center().y),
        egui::Align2::RIGHT_CENTER,
        match ticked {
            true => icon::CHECK,
            false => icon::MINUS,
        },
        theme::icon_font(glyph_pt),
        fg,
    );
    resp
}

/// The hairline round a [`segmented`] track, and the width the cells give up to it
/// on every side; subtracted in one place and painted in another.
pub(super) const SEGMENT_BORDER: f32 = 1.0;

/// A segmented control: `n` equal cells in a recessed track, the selected one
/// raised. `paint` draws cell `i` into its rect (`selected` picks the contrast
/// tier), so cells can hold pictures. Returns the clicked index.
pub fn segmented(
    ui: &mut egui::Ui,
    width: f32,
    cell_h: f32,
    n: usize,
    selected: usize,
    paint: impl Fn(&egui::Painter, usize, egui::Rect, bool),
) -> Option<usize> {
    segmented_enabled(ui, width, cell_h, n, selected, |_| true, paint)
}

/// [`segmented`] with cells that can be **unavailable** rather than absent.
///
/// A disabled cell keeps its place and its label, takes no hover ground, no click
/// and no focus, so the row keeps its size (the picker's kind tabs). This is the
/// untipped form of [`segmented_tipped`].
pub fn segmented_enabled(
    ui: &mut egui::Ui,
    width: f32,
    cell_h: f32,
    n: usize,
    selected: usize,
    enabled: impl Fn(usize) -> bool,
    paint: impl Fn(&egui::Painter, usize, egui::Rect, bool),
) -> Option<usize> {
    segmented_tipped(ui, width, cell_h, n, selected, enabled, |_| "", paint)
}

/// [`segmented_enabled`] with a tooltip per cell: `tip(i)`, where an empty string
/// is none.
///
/// A disabled cell carries its tooltip too, saying why it cannot be picked.
#[expect(clippy::too_many_arguments)]
pub fn segmented_tipped(
    ui: &mut egui::Ui,
    width: f32,
    cell_h: f32,
    n: usize,
    selected: usize,
    enabled: impl Fn(usize) -> bool,
    tip: impl Fn(usize) -> &'static str,
    paint: impl Fn(&egui::Painter, usize, egui::Rect, bool),
) -> Option<usize> {
    segmented_marked(ui, width, cell_h, n, selected, enabled, tip, None, paint).0
}

/// [`segmented_tipped`] with an override mark ([`FieldMark`]); the second return
/// value is whether the mark's reset was clicked. The mark sits on the lit cell
/// (dot at rest, ↺ and the tooltip under the pointer); a click there is the reset.
/// Over a selection that disagrees no cell is lit: the dot sits at the track's top
/// right and the reset is the card header's.
#[expect(clippy::too_many_arguments)]
pub fn segmented_marked(
    ui: &mut egui::Ui,
    width: f32,
    cell_h: f32,
    n: usize,
    selected: usize,
    enabled: impl Fn(usize) -> bool,
    tip: impl Fn(usize) -> &'static str,
    mark: Option<FieldMark<'_>>,
    paint: impl Fn(&egui::Painter, usize, egui::Rect, bool),
) -> (Option<usize>, bool) {
    let laid = segment_track(ui, width, cell_h, n);
    segment_cells(ui, laid, n, selected, enabled, tip, mark, paint)
}

/// The room a [`segmented_words`] cell keeps each side of its word.
const SEGMENT_WORD_PAD: f32 = 6.0;

/// The least width a [`segmented_words`] track needs for every one of `words`
/// to fit its cell: a caller with a shorter spelling picks it when this is more
/// than it has.
pub fn segment_words_w(ui: &egui::Ui, words: &[&str]) -> f32 {
    let font = egui::FontId::proportional(SEGMENT_LABEL_PT);
    let inks: f32 = words
        .iter()
        .map(|w| {
            ui.fonts_mut(|f| f.layout_no_wrap((*w).to_owned(), font.clone(), egui::Color32::WHITE))
                .size()
                .x
                + 2.0 * SEGMENT_WORD_PAD
        })
        .sum();
    inks + SEGMENT_TRACK_GAP * words.len().saturating_sub(1) as f32
        + 2.0 * (SEGMENT_TRACK_PAD + SEGMENT_BORDER)
}

/// [`segmented_tipped`] whose cells are sized to their `words`, each in
/// [`segment_label`] (or [`segment_label_disabled`] while not `enabled`): every
/// cell is its word's width and an even share of what is left, so a long word
/// is not squeezed into the cell a short one needs (the Chart card's tabs).
pub fn segmented_words(
    ui: &mut egui::Ui,
    width: f32,
    cell_h: f32,
    words: &[&str],
    selected: usize,
    enabled: impl Fn(usize) -> bool,
    tip: impl Fn(usize) -> &'static str,
) -> Option<usize> {
    let font = egui::FontId::proportional(SEGMENT_LABEL_PT);
    let least: Vec<f32> = words
        .iter()
        .map(|w| {
            ui.fonts_mut(|f| f.layout_no_wrap((*w).to_owned(), font.clone(), egui::Color32::WHITE))
                .size()
                .x
                + 2.0 * SEGMENT_WORD_PAD
        })
        .collect();
    let laid = segment_track_sized(ui, width, cell_h, &least);
    let live = &enabled;
    segment_cells(
        ui,
        laid,
        words.len(),
        selected,
        live,
        tip,
        None,
        |p, i, r, on| match live(i) {
            true => segment_label(p, r, words[i], on),
            false => segment_label_disabled(p, r, words[i]),
        },
    )
    .0
}

/// The cells of a laid-out segmented track: their grounds, marks, pictures,
/// tips and clicks. The click and whether the mark's reset was pressed.
#[expect(clippy::too_many_arguments)]
fn segment_cells(
    ui: &mut egui::Ui,
    (track, cell): (egui::Rect, impl Fn(usize) -> egui::Rect),
    n: usize,
    selected: usize,
    enabled: impl Fn(usize) -> bool,
    tip: impl Fn(usize) -> &'static str,
    mark: Option<FieldMark<'_>>,
    paint: impl Fn(&egui::Painter, usize, egui::Rect, bool),
) -> (Option<usize>, bool) {
    let mut clicked = None;
    let mut reset = false;
    if mark.is_some() && selected >= n {
        override_dot(ui.painter(), track.right_top() + egui::vec2(-5.0, 5.0));
    }
    // Keyed by allocation order, not by place, so a cell keeps its focus and a held
    // press when the control moves on screen (a panel's scroll).
    let base = ui.auto_id_with(("seg", n));
    for i in 0..n {
        let rect = cell(i);
        let live = enabled(i);
        // A disabled cell senses hover only: `Sense::click()` is `FOCUSABLE`, a tab
        // stop that would swallow Return and Space.
        let resp = ui.interact(
            rect,
            base.with(i),
            match live {
                true => egui::Sense::click(),
                false => egui::Sense::hover(),
            },
        );
        let on = i == selected;
        segment_ground(ui.painter(), rect, on, live && resp.hovered());
        match mark {
            Some(m) if on => {
                if resp.hovered() {
                    segment_glyph(ui.painter(), rect, icon::ARROW_COUNTER_CLOCKWISE, true);
                } else {
                    paint(ui.painter(), i, rect, on);
                    override_dot(ui.painter(), rect.right_top() + egui::vec2(-4.0, 4.0));
                }
                let resp = refuse_tip(ui, resp.on_hover_text(m.tip));
                if resp.clicked() || mark_menu(&resp) {
                    reset = true;
                }
                continue;
            }
            _ => paint(ui.painter(), i, rect, on),
        }
        let words = tip(i);
        let resp = if words.is_empty() {
            resp
        } else {
            resp.on_hover_text(words)
        };
        let resp = refuse_tip(ui, resp);
        if live && resp.clicked() {
            clicked = Some(i);
        }
    }
    (clicked, reset)
}

/// Between two cells of a [`toggle_grid`], across and down: cells that each stand
/// on their own field ground need a gap their borders can read across, which the
/// 2pt inside a [`segmented`] track does not give.
const TOGGLE_GRID_GAP: f32 = 4.0;

/// A grid of independent toggles, `cols` to a line, `width` wide: each cell is a
/// [`segmented`] cell standing alone, raised when on, on the field ground with its
/// hairline when off. `tip(i)` is cell `i`'s tooltip, empty for none. Returns the
/// clicked index (the Export settings card's *Sizes*).
pub fn toggle_grid(
    ui: &mut egui::Ui,
    width: f32,
    cols: usize,
    labels: &[String],
    on: impl Fn(usize) -> bool,
    tip: impl Fn(usize) -> &'static str,
) -> Option<usize> {
    let cols = cols.max(1);
    let rows = labels.len().div_ceil(cols);
    let cell_w = (width - TOGGLE_GRID_GAP * (cols - 1) as f32) / cols as f32;
    let h = rows as f32 * SEGMENT_CELL_H + rows.saturating_sub(1) as f32 * TOGGLE_GRID_GAP;
    let (grid, _) = ui.allocate_exact_size(egui::vec2(width, h), egui::Sense::empty());
    let mut clicked = None;
    for (i, label) in labels.iter().enumerate() {
        let (r, c) = (i / cols, i % cols);
        let rect = egui::Rect::from_min_size(
            grid.min
                + egui::vec2(
                    c as f32 * (cell_w + TOGGLE_GRID_GAP),
                    r as f32 * (SEGMENT_CELL_H + TOGGLE_GRID_GAP),
                ),
            egui::vec2(cell_w, SEGMENT_CELL_H),
        );
        let resp = ui.interact(
            rect,
            ui.scope_id().with(("toggle-grid", i)),
            egui::Sense::click(),
        );
        let lit = on(i);
        let p = ui.painter();
        let radius = egui::CornerRadius::same(LIST_ROW_RADIUS);
        if !lit {
            p.rect_filled(rect, radius, color::field());
            p.rect_stroke(
                rect,
                radius,
                egui::Stroke::new(SEGMENT_BORDER, color::field_border()),
                egui::StrokeKind::Inside,
            );
        }
        segment_ground(p, rect, lit, resp.hovered());
        segment_label(p, rect, label, lit);
        let words = tip(i);
        let resp = match words.is_empty() {
            true => resp,
            false => resp.on_hover_text(words),
        };
        if resp.clicked() {
            clicked = Some(i);
        }
    }
    clicked
}

/// A segmented track's pad inside its hairline, and the gap between its cells.
const SEGMENT_TRACK_PAD: f32 = 2.0;
const SEGMENT_TRACK_GAP: f32 = 2.0;

/// [`segment_track`] whose cell `i` is at least `least[i]` wide, the room over
/// shared evenly; short of room, each gives up its share in proportion.
fn segment_track_sized(
    ui: &mut egui::Ui,
    width: f32,
    cell_h: f32,
    least: &[f32],
) -> (egui::Rect, impl Fn(usize) -> egui::Rect + use<>) {
    let (track, even) = segment_track(ui, width, cell_h, least.len());
    let n = least.len();
    let inner = track.shrink(SEGMENT_TRACK_PAD + SEGMENT_BORDER);
    let room = inner.width() - SEGMENT_TRACK_GAP * n.saturating_sub(1) as f32;
    let want: f32 = least.iter().sum();
    let widths: Vec<f32> = match want <= room {
        true => least
            .iter()
            .map(|w| w + (room - want) / n.max(1) as f32)
            .collect(),
        false => least.iter().map(|w| w * room / want.max(1.0)).collect(),
    };
    let mut cells = Vec::with_capacity(n);
    let mut x = inner.min.x;
    for (i, w) in widths.iter().enumerate() {
        let r = even(i);
        cells.push(egui::Rect::from_min_size(
            egui::pos2(x, r.min.y),
            egui::vec2(*w, r.height()),
        ));
        x += w + SEGMENT_TRACK_GAP;
    }
    let cell = move |i: usize| cells.get(i).copied().unwrap_or(egui::Rect::NOTHING);
    (track, cell)
}

/// A segmented track `width` wide around cells `cell_h` tall: allocates and paints
/// it, and returns it with the rect of each of its `n` cells.
fn segment_track(
    ui: &mut egui::Ui,
    width: f32,
    cell_h: f32,
    n: usize,
) -> (egui::Rect, impl Fn(usize) -> egui::Rect + use<>) {
    const PAD: f32 = SEGMENT_TRACK_PAD;
    const GAP: f32 = SEGMENT_TRACK_GAP;
    let (track, _) =
        ui.allocate_exact_size(egui::vec2(width, cell_h + PAD * 2.0), egui::Sense::empty());
    let r5 = egui::CornerRadius::same(BUTTON_R);
    let p = ui.painter();
    // The ground every control has: a track beside a field reads as one family.
    p.rect_filled(track, r5, color::field());
    p.rect_stroke(
        track,
        r5,
        egui::Stroke::new(SEGMENT_BORDER, color::field_border()),
        egui::StrokeKind::Inside,
    );
    // The hairline comes out of the cells: a 28pt control is `1 + 2 + 22 + 2 + 1`.
    let inner = track.shrink(PAD + SEGMENT_BORDER);
    let cell_w = (inner.width() - GAP * (n.saturating_sub(1)) as f32) / n.max(1) as f32;
    let cell = move |i: usize| {
        egui::Rect::from_min_size(
            egui::pos2(inner.min.x + i as f32 * (cell_w + GAP), inner.min.y),
            egui::vec2(cell_w, inner.height()),
        )
    };
    (track, cell)
}

/// A segmented cell's ground: raised when `on`, tinted under the pointer.
pub(super) fn segment_ground(painter: &egui::Painter, rect: egui::Rect, on: bool, hovered: bool) {
    if let Some(fill) = list_row_fill(on, hovered) {
        painter.rect_filled(rect, egui::CornerRadius::same(LIST_ROW_RADIUS), fill);
    }
}

/// A centred icon glyph for a [`segmented`] cell — the icon twin of
/// [`segment_label`], for the controls whose choices are pictures (alignment).
pub fn segment_glyph(painter: &egui::Painter, rect: egui::Rect, glyph: &str, on: bool) {
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        glyph,
        theme::icon_font(CONTROL_GLYPH_PT),
        segment_ink(on),
    );
}

/// A [`segment_glyph`] for a cell that is present but unavailable, in
/// [`theme::text::disabled()`] as [`segment_label_disabled`] is.
pub fn segment_glyph_disabled(painter: &egui::Painter, rect: egui::Rect, glyph: &str) {
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        glyph,
        theme::icon_font(CONTROL_GLYPH_PT),
        theme::text::disabled(),
    );
}

/// A [`segmented`] cell showing nothing but a dash: the mixed state, with no cell
/// raised, since blank would read as a bug and a raised first cell as a lie.
pub fn segment_mixed(painter: &egui::Painter, rect: egui::Rect) {
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        "–",
        egui::FontId::proportional(SMALL_PT),
        theme::text::faint(),
    );
}

// --- the switch ------------------------------------------------------------

/// The track a [`paint_switch`] paints, and so the space one claims in a row.
pub const SWITCH_SIZE: egui::Vec2 = egui::vec2(26.0, 16.0);
/// Empty ground the track keeps around its knob, on every side.
const SWITCH_PAD: f32 = 2.0;
/// How far a [`switch_row`]'s hover ground reaches past the row on each side.
const SWITCH_ROW_BLEED: f32 = 4.0;
/// The least air between a [`switch_row_noted`]'s note and its switch.
const SWITCH_NOTE_GAP: f32 = 12.0;
/// The height of a switch row in a card, a popover or a dialog, so a column of
/// switches (Settings, the type popover's feature list) reads as one control.
pub const SWITCH_ROW_H: f32 = 22.0;

/// A two-state toggle: a track with a knob at one end.
///
/// A rounded-rectangle knob in a rounded-rectangle track, not a pill: radii 5
/// outside, 3 inside. Painting, not a widget: the only caller wants it at the end
/// of a row whose whole width is the target (see [`switch_row`] and
/// [`icon_button_padded`]).
pub fn paint_switch(painter: &egui::Painter, rect: egui::Rect, on: bool, hot: bool) {
    let (track, knob) = match (on, hot) {
        (true, false) => (color::accent_600(), color::on_accent()),
        (true, true) => (color::accent(), color::on_accent()),
        (false, false) => (theme::color::text_a(33), theme::text::dim()),
        (false, true) => (theme::color::text_a(46), theme::text::muted()),
    };
    painter.rect_filled(rect, egui::CornerRadius::same(5), track);
    let d = rect.height() - SWITCH_PAD * 2.0;
    let x = if on {
        rect.right() - SWITCH_PAD - d
    } else {
        rect.left() + SWITCH_PAD
    };
    painter.rect_filled(
        egui::Rect::from_min_size(egui::pos2(x, rect.top() + SWITCH_PAD), egui::vec2(d, d)),
        egui::CornerRadius::same(3),
        knob,
    );
}

/// Type size of a [`switch_row`]'s label, shared with the typography panel's
/// n-way `cvXX` row, which sits in the same column.
pub const SWITCH_ROW_LABEL_PT: f32 = SMALL_PT;

/// The ink of a toggle-list row's label: [`theme::text::strong()`] when the row is
/// on, [`theme::text::muted()`] when it is off. A row that is not a switch still
/// owes the two tiers (see [`switch_row`]).
pub fn switch_row_ink(on: bool) -> egui::Color32 {
    if on {
        theme::text::strong()
    } else {
        theme::text::muted()
    }
}

/// A [`switch_row`]'s label painted in `rect`, at its left edge, centred down
/// it, in the row's size and its [`switch_row_ink`] for `on`: for a row in a
/// column of switch rows that ends in another control. Answers the label's rect.
pub fn paint_switch_row_label(
    p: &egui::Painter,
    rect: egui::Rect,
    label: &str,
    on: bool,
) -> egui::Rect {
    paint_switch_row_label_cut(p, rect, label, on, f32::INFINITY)
}

/// [`paint_switch_row_label`] cut with an ellipsis at `max_w`, on one line.
pub fn paint_switch_row_label_cut(
    p: &egui::Painter,
    rect: egui::Rect,
    label: &str,
    on: bool,
    max_w: f32,
) -> egui::Rect {
    let ink = switch_row_ink(on);
    let font = egui::FontId::proportional(SWITCH_ROW_LABEL_PT);
    let (galley, _) = cut_line(p, label, font, ink, max_w);
    let at = egui::pos2(rect.left(), rect.center().y - galley.size().y / 2.0);
    let r = egui::Rect::from_min_size(at, galley.size());
    p.galley(at, galley, ink);
    r
}

/// A row of a toggle list: a label, and a [`paint_switch`] against the right margin.
///
/// Returns the row's response, so `clicked()` is the toggle and a hover tooltip
/// attaches to the row itself. The row is the target, not the switch (see
/// [`icon_button_padded`]). The label dims when the feature is off, as
/// [`menu_check`]'s does.
pub fn switch_row(ui: &mut egui::Ui, label: &str, on: bool) -> egui::Response {
    switch_row_inner(ui, label, Some(on), SWITCH_ROW_H, false, None, 0.0)
}

/// A [`switch_row`] at a field's height rather than [`SWITCH_ROW_H`], for a
/// switch standing among value fields (the page card's *Draft*, the paint's
/// *Multicolour*, the player's rows).
pub fn switch_row_h(ui: &mut egui::Ui, label: &str, on: bool, height: f32) -> egui::Response {
    switch_row_inner(ui, label, Some(on), height, false, None, 0.0)
}

/// A [`switch_row`] with a faint `note` after its label — a count of what the
/// switch would act on, kept while it is off so the reader sees what is left.
pub fn switch_row_noted(ui: &mut egui::Ui, label: &str, note: &str, on: bool) -> egui::Response {
    switch_row_inner(ui, label, Some(on), SWITCH_ROW_H, false, Some(note), 0.0)
}

/// A [`switch_row`] whose value an instance overrides: the dot after the label.
/// No ↺, since the reset is the toggle itself.
pub fn switch_row_marked(
    ui: &mut egui::Ui,
    label: &str,
    on: bool,
    height: f32,
    marked: bool,
) -> egui::Response {
    switch_row_inner(ui, label, Some(on), height, marked, None, 0.0)
}

/// A [`switch_row`] over a selection whose runs disagree: the word "Mixed" where
/// the switch would be.
///
/// The word rather than a third knob state: a knob painted at the first run's
/// value would read as a claim the next click makes true. The row stays live:
/// clicking is how a mixed range is resolved.
pub fn switch_row_mixed(ui: &mut egui::Ui, label: &str) -> egui::Response {
    switch_row_inner(ui, label, None, SWITCH_ROW_H, false, None, 0.0)
}

/// The one implementation behind [`switch_row`] and [`switch_row_mixed`].
///
/// `on: None` is the runs disagree. One function so the two rows of one column
/// cannot come apart. `slot_w` above zero keeps that much before the switch
/// ([`switch_row_sampled`]) and cuts the label short of it.
fn switch_row_inner(
    ui: &mut egui::Ui,
    label: &str,
    on: Option<bool>,
    height: f32,
    marked: bool,
    note: Option<&str>,
    slot_w: f32,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), height),
        egui::Sense::click(),
    );
    if resp.hovered() {
        // Wider than the row: the label is flush with the content edge, so the
        // ground borrows the card's padding.
        ui.painter().rect_filled(
            rect.expand2(egui::vec2(SWITCH_ROW_BLEED, 0.0)),
            egui::CornerRadius::same(5),
            theme::color::hover(),
        );
    }
    let inner = rect;
    // A mixed row takes the off tier: the feature is not on for the range.
    let words = match slot_w > 0.0 {
        false => paint_switch_row_label(ui.painter(), inner, label, on.unwrap_or(false)),
        true => {
            let room = inner.width() - SWITCH_SIZE.x - SWITCH_NOTE_GAP - slot_w - SWITCH_NOTE_GAP;
            paint_switch_row_label_cut(ui.painter(), inner, label, on.unwrap_or(false), room)
        }
    };
    if marked {
        override_dot(ui.painter(), words.right_top() + egui::vec2(4.0, 3.0));
    }
    // Cut with an ellipsis short of the switch; the whole note is the tooltip.
    let mut note_cut = false;
    if let Some(note) = note {
        let x = words.right() + 6.0;
        let (galley, cut) = cut_line(
            ui.painter(),
            note,
            egui::FontId::proportional(SWITCH_ROW_LABEL_PT),
            theme::text::faint(),
            inner.right() - SWITCH_SIZE.x - SWITCH_NOTE_GAP - x,
        );
        note_cut = cut;
        ui.painter().galley(
            egui::pos2(x, inner.center().y - galley.size().y / 2.0),
            galley,
            theme::text::faint(),
        );
    }
    match on {
        Some(on) => paint_switch(
            ui.painter(),
            egui::Rect::from_min_size(
                egui::pos2(
                    inner.right() - SWITCH_SIZE.x,
                    inner.center().y - SWITCH_SIZE.y / 2.0,
                ),
                SWITCH_SIZE,
            ),
            on,
            resp.hovered(),
        ),
        None => {
            ui.painter().text(
                egui::pos2(inner.right(), inner.center().y),
                egui::Align2::RIGHT_CENTER,
                MIXED_WORD,
                egui::FontId::proportional(SEGMENT_LABEL_PT),
                theme::text::faint(),
            );
        }
    }
    let resp = match (note_cut, note) {
        (true, Some(note)) => resp.on_hover_text(note),
        _ => resp,
    };
    refuse_tip(ui, resp)
}

/// What a control says when the selection disagrees with itself, one spelling so
/// no panel says "mixed" or "—" instead.
pub const MIXED_WORD: &str = "Mixed";

/// Type size of a [`segment_label`]. Named because a cell clips nothing, so
/// whether a label fits is a question a test can ask only with this number.
pub const SEGMENT_LABEL_PT: f32 = CAPTION_PT;

/// Centred text for a [`segmented`] cell.
pub fn segment_label(painter: &egui::Painter, rect: egui::Rect, text: &str, on: bool) {
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        text,
        egui::FontId::proportional(SEGMENT_LABEL_PT),
        if on {
            color::text()
        } else {
            theme::text::dim()
        },
    );
}

/// How wide a [`segmented`] track of [`SEGMENT_CELL_H`] must be for its `n` cells
/// to come out square: each cell gives up the hairline top and bottom, and the
/// track adds its 2pt pad and hairline each side and 2pt between cells.
pub const fn segmented_square_w(n: usize) -> f32 {
    segmented_square_w_at(n, SEGMENT_CELL_H)
}

/// [`segmented_square_w`] for a track `cell_h` tall, such as a preview tile's
/// corner controls at [`TOOLBAR_CELL_H`].
pub const fn segmented_square_w_at(n: usize, cell_h: f32) -> f32 {
    let cell = cell_h - 2.0 * SEGMENT_BORDER;
    cell * n as f32 + 2.0 * (n as f32 - 1.0) + 2.0 * (2.0 + SEGMENT_BORDER)
}

/// A [`segment_label`] followed, when `marked`, by a [`SEGMENT_MARK_R`] dot in
/// `accent_400`, the pair centred together: a tab holding edits not yet saved
/// (Settings' strip). Not the override mark, which is neutral and carries a reset;
/// this one carries nothing.
pub fn segment_label_marked(
    painter: &egui::Painter,
    rect: egui::Rect,
    text: &str,
    on: bool,
    marked: bool,
) {
    if !marked {
        return segment_label(painter, rect, text, on);
    }
    let ink = if on {
        color::text()
    } else {
        theme::text::dim()
    };
    let galley = painter.layout_no_wrap(
        text.to_owned(),
        egui::FontId::proportional(SEGMENT_LABEL_PT),
        ink,
    );
    let mark_w = SEGMENT_MARK_GAP + 2.0 * SEGMENT_MARK_R;
    let left = rect.center().x - (galley.size().x + mark_w) / 2.0;
    let at = egui::pos2(left, rect.center().y - galley.size().y / 2.0);
    let right = left + galley.size().x;
    painter.galley(at, galley, ink);
    let dot = egui::pos2(right + SEGMENT_MARK_GAP + SEGMENT_MARK_R, rect.center().y);
    painter.circle_filled(dot, SEGMENT_MARK_R, color::accent_400());
}

/// The radius of [`segment_label_marked`]'s dot, and its gap after the label.
pub const SEGMENT_MARK_R: f32 = 2.5;
const SEGMENT_MARK_GAP: f32 = 5.0;

/// A [`segment_label`] for a cell that is present but unavailable — see
/// [`segmented_enabled`]. [`theme::text::disabled()`], not the resting tier, or the
/// cell would look merely unselected.
pub fn segment_label_disabled(painter: &egui::Painter, rect: egui::Rect, text: &str) {
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        text,
        egui::FontId::proportional(SEGMENT_LABEL_PT),
        theme::text::disabled(),
    );
}

/// The ink of a [`segmented`] cell's picture, by the cell's state: what
/// [`segment_label`] and [`segment_glyph`] draw in, for a cell painted as a shape.
pub fn segment_ink(on: bool) -> egui::Color32 {
    if on {
        color::text()
    } else {
        theme::text::dim()
    }
}

/// [`segment_ink`] for a cell that may not apply: [`theme::text::disabled()`]
/// unless `live`, but a picked cell keeps the lit ink, so the track still says
/// what is stored.
pub fn segment_ink_live(on: bool, live: bool) -> egui::Color32 {
    match live || on {
        true => segment_ink(on),
        false => theme::text::disabled(),
    }
}

/// A [`switch_row`] (or, with `on: None`, a [`switch_row_mixed`]) keeping a
/// `slot_w`-wide slot before the switch for the caller to paint a sample in; the
/// label is cut with an ellipsis short of it. Answers the row and the slot.
pub fn switch_row_sampled(
    ui: &mut egui::Ui,
    label: &str,
    on: Option<bool>,
    height: f32,
    slot_w: f32,
) -> (egui::Response, egui::Rect) {
    let resp = switch_row_inner(ui, label, on, height, false, None, slot_w);
    let r = resp.rect;
    let right = r.right() - SWITCH_SIZE.x - SWITCH_NOTE_GAP;
    let slot = egui::Rect::from_min_max(
        egui::pos2(right - slot_w, r.top()),
        egui::pos2(right, r.bottom()),
    );
    (resp, slot)
}

#[cfg(test)]
mod segment_border_tests {
    use super::*;

    /// A `segmented` track wears the field hairline and its cells sit inside it.
    ///
    /// flip: dropping the `rect_stroke` → fails at `hairline`. Leaving `inner` at `track.shrink(PAD)` → fails on the cell's height (24 against 22), not its position.
    #[test]
    fn a_segmented_track_wears_the_fields_hairline_and_its_cells_sit_inside_it() {
        const CELL_H: f32 = 24.0;
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let out = ctx.run_ui(Default::default(), |ui| {
            segmented(ui, 120.0, CELL_H, 3, 0, |_, _, _, _| {});
        });

        let rects: Vec<&egui::epaint::RectShape> = out
            .shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                egui::Shape::Rect(r) => Some(r),
                _ => None,
            })
            .collect();
        // The track is the only rect `CELL_H + 4` tall.
        let track = rects
            .iter()
            .find(|r| (r.rect.height() - (CELL_H + 4.0)).abs() < 0.01)
            .map(|r| r.rect)
            .expect("a track");
        let hairline = rects
            .iter()
            .find(|r| r.rect == track && r.stroke.width > 0.0)
            .expect("the track's hairline");
        assert_eq!(
            hairline.stroke.width, SEGMENT_BORDER,
            "the hairline is {}pt where every other border in the chrome is {SEGMENT_BORDER}",
            hairline.stroke.width
        );
        assert_eq!(
            hairline.stroke.color,
            theme::color::field_border(),
            "the hairline every other control wears, so a track beside a field \
             reads as one family"
        );

        // The raised cell is `1 + 2` in from the track at both ends.
        let cell = rects
            .iter()
            .find(|r| r.rect.height() < track.height() && r.fill != egui::Color32::TRANSPARENT)
            .map(|r| r.rect)
            .expect("the selected cell");
        assert!(
            (cell.height() - (CELL_H - 2.0)).abs() < 0.01,
            "the cell paints {}pt inside a {}pt track, which leaves it lying on \
             the hairline rather than inside it",
            cell.height(),
            track.height()
        );
        assert!(
            (cell.min.x - (track.min.x + 3.0)).abs() < 0.01,
            "the first cell starts {}pt in from the track, not the border's 1 plus \
             the padding's 2",
            cell.min.x - track.min.x
        );
    }
}

#[cfg(test)]
mod segmented_disabled_tests {
    //! What a disabled segmented cell claims.

    use super::*;

    /// A focused cell keeps its focus when its control moves down the panel.
    /// flip: `segment_cells` keying a cell by its track's place → fails at "kept".
    #[test]
    fn a_focused_cell_keeps_its_focus_when_the_control_moves() {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let frame = |above: f32, events: Vec<egui::Event>| {
            let _ = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(300.0, 200.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    ui.add_space(above);
                    segmented_enabled(ui, 240.0, 24.0, 3, 0, |_| true, |_, _, _, _| {});
                },
            );
        };
        frame(0.0, Vec::new());
        let tab = egui::Event::Key {
            key: egui::Key::Tab,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        };
        frame(0.0, vec![tab]);
        let focused = ctx.memory(|m| m.focused());
        assert!(focused.is_some(), "fixture: Tab reached a cell");
        for _ in 0..3 {
            frame(30.0, Vec::new());
        }
        assert_eq!(ctx.memory(|m| m.focused()), focused, "kept");
    }

    /// Tabs through a three-cell segmented control with cell `disabled` unavailable and returns how many distinct widgets the keyboard reaches.
    fn tab_stops(disabled: usize) -> usize {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let mut seen: Vec<egui::Id> = Vec::new();
        let frame = |events: Vec<egui::Event>| {
            let _ = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(300.0, 120.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    segmented_enabled(ui, 240.0, 24.0, 3, 0, |i| i != disabled, |_, _, _, _| {});
                },
            );
        };
        frame(Vec::new());
        let tab = || egui::Event::Key {
            key: egui::Key::Tab,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        };
        // More presses than cells, so the order wraps and meets every stop.
        for _ in 0..6 {
            frame(vec![tab()]);
            if let Some(id) = ctx.memory(|m| m.focused())
                && !seen.contains(&id)
            {
                seen.push(id);
            }
        }
        seen.len()
    }

    /// A disabled segmented cell is not a tab stop (`Sense::click()` includes `FOCUSABLE`), while an all-enabled control keeps all three.
    ///
    /// flip: `Sense::click()` for every cell → fails the second assertion (3 against 2); `Sense::hover()` for every cell → fails the first (0 against 3).
    #[test]
    fn a_disabled_segmented_cell_is_not_a_tab_stop() {
        // 3 is out of range, so nothing is disabled: the control.
        assert_eq!(
            tab_stops(3),
            3,
            "the fixture: three live cells are three tab stops, or this test \
             cannot tell a fix from a control that reaches nothing"
        );
        assert_eq!(
            tab_stops(1),
            2,
            "and a cell that refuses the click must not take the focus either — \
             Tab stopping there swallows Return for a control that does nothing"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A track `segmented_square_w_at` wide comes out with square cells at the
    /// toolbar's height and the field's, for two cells and for three.
    /// flip: `segmented_square_w_at` ignoring `cell_h` → fails at the toolbar's.
    #[test]
    fn a_square_track_has_square_cells_at_any_height() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        for cell_h in [TOOLBAR_CELL_H, SEGMENT_CELL_H] {
            for n in [2, 3] {
                let cells = std::cell::RefCell::new(Vec::new());
                let _ = ctx.run_ui(Default::default(), |ui| {
                    let w = segmented_square_w_at(n, cell_h);
                    segmented(ui, w, cell_h, n, 0, |_, _, r, _| cells.borrow_mut().push(r));
                });
                let cells = cells.into_inner();
                assert_eq!(cells.len(), n, "fixture: every cell painted");
                for r in cells {
                    assert!(
                        (r.width() - r.height()).abs() < 0.01,
                        "{n} at {cell_h}: {r:?}"
                    );
                }
            }
        }
    }

    /// A note too long for its row stops short of the switch, cut with an
    /// ellipsis.
    /// flip: paint `switch_row_inner`'s note uncut → fails at "clear of the switch".
    #[test]
    fn a_long_switch_note_stops_short_of_the_switch() {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let note = "CC BY 4.0 · each icon keeps its credit";
        let mut row = egui::Rect::NOTHING;
        let mut out = None;
        for _ in 0..2 {
            out = Some(ctx.run_ui(Default::default(), |ui| {
                ui.set_width(220.0);
                row = switch_row_noted(ui, "Font Awesome Free", note, false).rect;
            }));
        }
        let (pos, size) = out
            .expect("ran")
            .shapes
            .iter()
            .find_map(|c| match &c.shape {
                egui::Shape::Text(t) if t.galley.text().starts_with("CC BY") => {
                    Some((t.pos, t.galley.size()))
                }
                _ => None,
            })
            .expect("the note is drawn");
        let switch = row.right() - SWITCH_SIZE.x;
        assert!(
            pos.x + size.x < switch,
            "clear of the switch: ends at {:.1}, switch at {switch:.1}",
            pos.x + size.x
        );
    }

    /// A `tick_row` name too long for the row is elided and ends short of the tail.
    /// flip: `tick_row`'s name laid out with no `max_width` → fails at "elided".
    #[test]
    fn a_long_tick_row_name_is_elided_short_of_its_tail() {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let long = "Forms/Inputs/Text field/With leading icon/Error state/Large";
        let tail = "12 instances";
        let out = ctx.run_ui(Default::default(), |ui| {
            let _ = tick_row(
                ui,
                240.0,
                Tick::Open(true),
                RowMark::Glyph(theme::icon::HEXAGON_FILL),
                long,
                RowTail::Text(tail.into()),
                None,
            );
        });
        let texts: Vec<&egui::epaint::TextShape> = out
            .shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Text(t) => Some(t),
                _ => None,
            })
            .collect();
        let name = texts
            .iter()
            .find(|t| t.galley.job.text == long)
            .expect("the row paints its name");
        let tail = texts
            .iter()
            .find(|t| t.galley.job.text == tail)
            .expect("the row paints its tail");
        assert!(name.galley.elided, "the name was laid out in full");
        assert!(
            name.pos.x + name.galley.size().x <= tail.pos.x,
            "the name's ink runs under the tail"
        );
    }
}
