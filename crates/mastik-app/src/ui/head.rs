//! Section and fold heads, eyebrows, labels, crumbs and word links.

use super::*;

/// An [`eyebrow`] painted rather than laid out, for a painter-drawn surface
/// (a canvas popup's section head, a list's group head): the same capitals,
/// size and ink. Answers the rect it inked.
pub fn paint_eyebrow(
    painter: &egui::Painter,
    at: egui::Pos2,
    align: egui::Align2,
    label: &str,
) -> egui::Rect {
    painter.text(
        at,
        align,
        label.to_uppercase(),
        egui::FontId::proportional(EYEBROW_PT),
        theme::text::faint(),
    )
}

/// The weight bold chrome text takes on Inter's `wght` axis.
pub const BOLD_WGHT: f32 = 600.0;

/// `text` in bold, by Inter's weight axis: egui's `strong()` only recolours. A
/// reply's speaker and its `**strong**` spans.
pub fn bold(text: egui::RichText) -> egui::RichText {
    text.variation("wght", BOLD_WGHT)
}

/// A small-caps section eyebrow (`LAYERS`, `TRANSFORM`, …).
pub fn eyebrow(label: &str) -> egui::RichText {
    egui::RichText::new(label.to_uppercase())
        .size(EYEBROW_PT)
        .color(theme::text::faint())
}

/// An [`eyebrow`]'s size, named for the popover sections that draw a marked one
/// by hand (`typography::section_marked`).
pub const EYEBROW_PT: f32 = 9.5;

/// A [`fold_head`]'s row height: the icon buttons beside it.
pub const FOLD_HEAD_H: f32 = 20.0;

/// How far a [`fold_head`]'s caret sits above the capitals' centre line, in
/// points. An optical correction: a chevron's weight is in its arms, so one
/// centred by its ink reads low beside the capitals.
pub const FOLD_CARET_LIFT: f32 = 2.0;

/// The gap between a fold head's caret and its eyebrow.
const FOLD_WORD_GAP: f32 = 6.0;

/// A pane fold head's caret, beside an eyebrow: a point above [`FOLD_CARET_PT`],
/// which sits beside a name, since the eyebrow's capitals stand taller.
pub const EYEBROW_CARET_PT: f32 = 12.0;

/// [`fold_head`]'s caret, open or shut, and its eyebrow, laid out in
/// `PLACEHOLDER` so the painter's colour is the one drawn.
fn fold_galleys(
    ui: &egui::Ui,
    label: &str,
    open: bool,
) -> (std::sync::Arc<egui::Galley>, std::sync::Arc<egui::Galley>) {
    let caret = if open {
        icon::CARET_DOWN
    } else {
        icon::CARET_RIGHT
    };
    let lay = |text: String, font| {
        ui.painter()
            .layout_no_wrap(text, font, egui::Color32::PLACEHOLDER)
    };
    (
        lay(caret.into(), theme::icon_font(EYEBROW_CARET_PT)),
        lay(label.to_uppercase(), egui::FontId::proportional(EYEBROW_PT)),
    )
}

/// A fold head's ink: brighter while its press target is hovered.
fn fold_ink(resp: &egui::Response) -> egui::Color32 {
    if resp.hovered() {
        theme::text::muted()
    } else {
        theme::text::faint()
    }
}

/// A pane section's fold header (Pages, Layers): [`section_head`]'s caret and
/// eyebrow, but one press target over just the two, which both brighten while it
/// is hovered. Answers the press and the eyebrow's baseline, for text set beside it.
///
/// Placed by ink, not by layout box: the eyebrow's capitals sit on the row's
/// centre line, and the caret [`FOLD_CARET_LIFT`] above it.
pub fn fold_head(ui: &mut egui::Ui, label: &str, open: bool) -> (egui::Response, f32) {
    let (glyph, word) = fold_galleys(ui, label, open);
    let word_x = glyph.size().x + FOLD_WORD_GAP;
    let size = egui::vec2(word_x + word.size().x, FOLD_HEAD_H);
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    let ink = fold_ink(&resp);
    let ppp = ui.ctx().pixels_per_point();
    // The galley's top that puts its ink's centre on the row's, on a pixel.
    let top = |g: &egui::Galley| {
        let ink = g.rows.first().map_or(g.rect, |r| {
            r.row.visuals.mesh_bounds.translate(r.pos.to_vec2())
        });
        ((rect.center().y - ink.center().y) * ppp).round() / ppp
    };
    let word_top = top(&word);
    let baseline = word_top + baseline_in(&word);
    let p = ui.painter();
    p.galley(
        egui::pos2(rect.left(), top(&glyph) - FOLD_CARET_LIFT),
        glyph,
        ink,
    );
    p.galley(egui::pos2(rect.left() + word_x, word_top), word, ink);
    (resp, baseline)
}

/// [`fold_head`] for a folded pane section that names its current value: `note`
/// after the eyebrow in the muted ink, on the eyebrow's baseline, and `tail` (a
/// count) dim at the row's right end. The note is cut short of the tail and of
/// `keep`, the room the row's own buttons take at its right, and says itself whole
/// on hover. Answers the head's press.
pub fn fold_head_noted(
    ui: &mut egui::Ui,
    label: &str,
    open: bool,
    note: &str,
    tail: Option<&str>,
    keep: f32,
) -> egui::Response {
    let (head, baseline) = fold_head(ui, label, open);
    let tail = tail.map(|t| {
        ui.painter().layout_no_wrap(
            t.to_owned(),
            egui::FontId::proportional(CAPTION_PT),
            theme::text::dim(),
        )
    });
    ui.add_space(FOLD_NOTE_GAP);
    let right = ui.max_rect().right() - keep;
    let tail_w = tail.as_ref().map_or(0.0, |t| t.size().x + FOLD_TAIL_GAP);
    let room = right - ui.cursor().left() - tail_w;
    let font = egui::FontId::proportional(CONTROL_PT);
    let (name, cut) = cut_line(ui.painter(), note, font, theme::text::muted(), room);
    let (rect, resp) =
        ui.allocate_exact_size(egui::vec2(name.size().x, FOLD_HEAD_H), egui::Sense::hover());
    say_whole_if_cut(resp, cut, note);
    let top = baseline - baseline_in(&name);
    ui.painter()
        .galley(egui::pos2(rect.left(), top), name, theme::text::muted());
    if let Some(tail) = tail {
        let top = baseline - baseline_in(&tail);
        ui.painter().galley(
            egui::pos2(right - tail.size().x, top),
            tail,
            theme::text::dim(),
        );
    }
    head
}

/// The gap between a [`fold_head_noted`]'s eyebrow and its note.
const FOLD_NOTE_GAP: f32 = 4.0;
/// The least gap between a [`fold_head_noted`]'s note and its tail.
const FOLD_TAIL_GAP: f32 = 8.0;

/// A section's fold head inside a card, which also divides it from the section
/// above: a hairline across the card's column, then the section's title in
/// sentence case at [`SMALL_PT`] in `text::strong`, with its caret at the row's
/// right end. A title, not an eyebrow, so a section ranks between its card's
/// eyebrow head and the eyebrow labels of the fields inside it. The whole row
/// is one press target; title and caret brighten while it is hovered.
///
/// The first section in its column has no hairline: the card's head above it
/// already parts the two. The title row gives back [`FOLD_ROW_TRIM`] under it,
/// which the next row's gap makes up, so a folded title sits evenly between
/// its hairline and the next.
///
/// A `count` above zero is drawn after the title as a card header's overrides
/// are ([`override_count`]): how many things the fold holds that are not at rest,
/// so a folded section is never silently changed.
pub fn fold_rule(ui: &mut egui::Ui, label: &str, open: bool, count: usize) -> egui::Response {
    fold_rule_noted(ui, label, open, count, None)
}

/// [`fold_rule`] with a short `note` after the title in the muted ink, where a
/// count would not say enough: the column a sort runs by.
pub fn fold_rule_noted(
    ui: &mut egui::Ui,
    label: &str,
    open: bool,
    count: usize,
    note: Option<&str>,
) -> egui::Response {
    // Nothing laid out above it in this column yet, or nothing since its card's
    // head ([`section_head_full`] notes where the body starts).
    let top = ui.cursor().top();
    let body_top = ui.data(|d| d.get_temp::<f32>(fold_first_id(ui)));
    let first = top <= ui.max_rect().top() + 0.5 || body_top.is_some_and(|y| (top - y).abs() < 0.5);
    let air = if first { 0.0 } else { FOLD_RULE_AIR };
    let (rect, resp) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), air + FOLD_HEAD_H - FOLD_ROW_TRIM),
        egui::Sense::click(),
    );
    let hovered = resp.hovered();
    let (title_ink, caret_ink) = match hovered {
        true => (theme::color::text(), theme::text::muted()),
        false => (theme::text::strong(), theme::text::faint()),
    };
    let ppp = ui.ctx().pixels_per_point();
    let p = ui.painter();
    if !first {
        let rule_y = hairline_in_column(rect.top() + 0.5, ppp, 1.0);
        p.line_segment(
            [
                egui::pos2(rect.left(), rule_y),
                egui::pos2(rect.right(), rule_y),
            ],
            egui::Stroke::new(1.0, theme::color::divider()),
        );
    }
    // The full-height row the title centres in; its last `FOLD_ROW_TRIM` lies
    // past the allocation.
    let row = egui::Rect::from_min_size(
        egui::pos2(rect.left(), rect.top() + air),
        egui::vec2(rect.width(), FOLD_HEAD_H),
    );
    // Cut short of the caret and of the count, so a layer's name in the title
    // never runs under either nor pushes the count off the card.
    let count_w = match count {
        0 => 0.0,
        n => {
            let digits = p.layout_no_wrap(
                n.to_string(),
                egui::FontId::proportional(CAPTION_PT),
                theme::text::muted(),
            );
            CARD_COL_GAP + OVERRIDE_COUNT_DIGITS + digits.size().x
        }
    };
    let room = row.right() - FOLD_CARET_PT - CARD_COL_GAP - count_w - row.left();
    let (word, cut) = cut_line(
        p,
        label,
        egui::FontId::proportional(SMALL_PT),
        title_ink,
        room,
    );
    let resp = say_whole_if_cut(resp, cut, label);
    let word_top = ((row.center().y - word.size().y / 2.0) * ppp).round() / ppp;
    let word_end = row.left() + word.size().x;
    p.galley(egui::pos2(row.left(), word_top), word, title_ink);
    if count > 0 {
        override_count(p, word_end + CARD_COL_GAP, row.center().y, count);
    } else if let Some(note) = note.filter(|n| !n.is_empty()) {
        // Short of the caret, so a long column name never runs under it.
        let room = row.right() - FOLD_CARET_PT - CARD_COL_GAP - (word_end + CARD_COL_GAP);
        let font = egui::FontId::proportional(SMALL_PT);
        let (galley, _) = cut_line(p, note, font, theme::text::muted(), room);
        let top = ((row.center().y - galley.size().y / 2.0) * ppp).round() / ppp;
        p.galley(
            egui::pos2(word_end + CARD_COL_GAP, top),
            galley,
            theme::text::muted(),
        );
    }
    let caret = if open {
        icon::CARET_DOWN
    } else {
        icon::CARET_RIGHT
    };
    p.text(
        egui::pos2(row.right(), row.center().y),
        egui::Align2::RIGHT_CENTER,
        caret,
        theme::icon_font(FOLD_CARET_PT),
        caret_ink,
    );
    resp
}

/// The air under a [`fold_rule`]'s hairline, above its title row.
const FOLD_RULE_AIR: f32 = 5.0;
/// What a [`fold_rule`]'s title row gives back under the title. A title centred
/// by its box rides high, its ink being capitals and x-height above the
/// baseline; with [`FOLD_RULE_AIR`] this sets a folded title's ink midway
/// between its hairline and the next.
const FOLD_ROW_TRIM: f32 = 4.0;

/// A fold's caret beside a name rather than an eyebrow — a group, a kit — its
/// left edge at `at`'s x and centred on its y. Answers the glyph's rect.
pub fn fold_caret(p: &egui::Painter, at: egui::Pos2, open: bool, ink: egui::Color32) -> egui::Rect {
    let caret = if open {
        icon::CARET_DOWN
    } else {
        icon::CARET_RIGHT
    };
    p.text(
        at,
        egui::Align2::LEFT_CENTER,
        caret,
        theme::icon_font(FOLD_CARET_PT),
        ink,
    )
}

/// A [`fold_caret`]'s size.
pub const FOLD_CARET_PT: f32 = 11.0;

/// A list's group head, as [`paint_fold_row`] draws it: a kit in the kit picker
/// and the update popover, a group in the variables browser, a page in Find and
/// Batch rename.
pub struct FoldRow<'a> {
    /// The fold's caret, when the group folds.
    pub open: Option<bool>,
    /// A glyph naming what kind of group it is (`PACKAGE`, `FILE`).
    pub glyph: Option<&'a str>,
    pub name: &'a str,
    pub name_pt: f32,
    pub name_ink: egui::Color32,
    /// A count right after the name (`12`, `3 of 12`).
    pub count: Option<&'a str>,
    /// A status at the row's right end (`v8 → v9`), which the name is cut short of.
    pub tail: Option<&'a str>,
}

/// Paints a [`FoldRow`] across `rect`, its first part `inset` in from the left;
/// the caller allocates the row, senses it and draws any ground under it. The
/// caret brightens while `hovered`. Answers whether the name was cut, for
/// [`say_whole_if_cut`], and where the name starts, for lines set under it.
pub fn paint_fold_row(
    p: &egui::Painter,
    rect: egui::Rect,
    inset: f32,
    row: &FoldRow<'_>,
    hovered: bool,
) -> (bool, f32) {
    let y = rect.center().y;
    let mut x = rect.left() + inset;
    if let Some(open) = row.open {
        let ink = match hovered {
            true => theme::text::muted(),
            false => theme::text::faint(),
        };
        fold_caret(p, egui::pos2(x, y), open, ink);
        x += FOLD_ROW_STEP;
    }
    if let Some(glyph) = row.glyph {
        let at = p.text(
            egui::pos2(x, y),
            egui::Align2::LEFT_CENTER,
            glyph,
            theme::icon_font(FOLD_ROW_GLYPH_PT),
            theme::text::muted(),
        );
        x = at.right() + FOLD_ROW_GLYPH_GAP;
    }
    let caption = egui::FontId::proportional(CAPTION_PT);
    let mut right = rect.right() - inset;
    if let Some(tail) = row.tail {
        let at = p.text(
            egui::pos2(right, y),
            egui::Align2::RIGHT_CENTER,
            tail,
            caption.clone(),
            theme::text::faint(),
        );
        right = at.left() - FOLD_TAIL_GAP;
    }
    let count = row
        .count
        .map(|c| p.layout_no_wrap(c.to_owned(), caption, theme::text::faint()));
    let count_w = count
        .as_ref()
        .map_or(0.0, |c| c.size().x + FOLD_ROW_COUNT_GAP);
    let font = egui::FontId::proportional(row.name_pt);
    let (name, cut) = cut_line(p, row.name, font, row.name_ink, right - count_w - x);
    let name_x = x;
    let name_end = x + name.size().x;
    p.galley(egui::pos2(x, y - name.size().y / 2.0), name, row.name_ink);
    if let Some(count) = count {
        let top = y - count.size().y / 2.0;
        p.galley(
            egui::pos2(name_end + FOLD_ROW_COUNT_GAP, top),
            count,
            theme::text::faint(),
        );
    }
    (cut, name_x)
}

/// A page's head over its layers in a list that groups them by page (Find,
/// Batch rename): the page glyph, its name, and how many rows follow at the right
/// end, `inset` in from the list's sides so the glyph stands over the rows'.
/// `h` is the list's own: a list scrolled by uniform rows makes it a row's height.
/// Not a press target.
pub fn page_group_head(ui: &mut egui::Ui, w: f32, h: f32, inset: f32, name: &str, count: usize) {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, h), egui::Sense::hover());
    let count = count.to_string();
    let row = FoldRow {
        open: None,
        glyph: Some(icon::FILE),
        name,
        name_pt: CAPTION_PT,
        name_ink: theme::text::dim(),
        count: None,
        tail: Some(&count),
    };
    let (cut, _) = paint_fold_row(ui.painter(), rect, inset, &row, false);
    say_whole_if_cut(resp, cut, name);
}

/// From a [`FoldRow`]'s caret to the part after it.
const FOLD_ROW_STEP: f32 = 17.0;
/// A [`FoldRow`]'s kind glyph: smaller than a control's, as it labels a row of text.
const FOLD_ROW_GLYPH_PT: f32 = 12.0;
/// From a [`FoldRow`]'s glyph to its name.
const FOLD_ROW_GLYPH_GAP: f32 = 6.0;
/// From a [`FoldRow`]'s name to its count.
const FOLD_ROW_COUNT_GAP: f32 = 6.0;

/// How far below a galley's top its first row's baseline sits.
pub fn baseline_in(galley: &egui::Galley) -> f32 {
    galley
        .rows
        .first()
        .and_then(|r| r.row.glyphs.first().map(|g| r.pos.y + g.pos.y))
        .unwrap_or(galley.size().y)
}

/// A label set on the baseline of `pt`-size text centred on the same row. egui
/// centres each label by its box, so words of two sizes side by side sit on
/// two baselines, a pixel apart at 2×: an action row's verb, target and timing.
/// `truncate` cuts it with `…` as `Label::truncate` does.
pub fn baseline_label(
    ui: &mut egui::Ui,
    text: egui::RichText,
    pt: f32,
    truncate: bool,
) -> egui::Response {
    let lay = |ui: &egui::Ui, t: egui::RichText| {
        egui::WidgetText::from(t).into_galley(
            ui,
            Some(egui::TextWrapMode::Extend),
            f32::INFINITY,
            egui::TextStyle::Body,
        )
    };
    let own = lay(ui, text.clone());
    let reference = lay(ui, egui::RichText::new("x").size(pt));
    // How far below the reference's baseline this one would sit, both centred.
    let drop = (baseline_in(&own) - own.size().y / 2.0)
        - (baseline_in(&reference) - reference.size().y / 2.0);
    let mut label = egui::Label::new(text).selectable(false);
    if truncate {
        label = label.truncate();
    }
    let (pos, galley, resp) = label.layout_in_ui(ui);
    if ui.is_rect_visible(resp.rect) {
        let ink = ui.visuals().text_color();
        ui.painter()
            .galley(pos - egui::vec2(0.0, drop), galley, ink);
    }
    resp
}

/// An inspector card — a surface-filled rounded box with padding.
///
/// Cards float over the canvas with no backdrop pane, so the ground is opaque and
/// carries a hairline and a drop shadow to read against any artwork.
pub fn card<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    card_at(ui, add).0
}

/// [`card`], plus the card's outer rect — what a caller needs to make the whole
/// card interactive (see [`crate::app::MastikApp::panel`]).
pub fn card_at<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> (R, egui::Rect) {
    let out = egui::Frame::NONE
        .fill(color::card())
        .stroke(egui::Stroke::new(
            1.0,
            theme::color::text_on(color::card(), 15),
        ))
        .shadow(CARD_SHADOW)
        .corner_radius(egui::CornerRadius::same(BUTTON_R))
        .inner_margin(egui::Margin::symmetric(CARD_MARGIN_X as i8, 12))
        .show(ui, |ui| {
            // A `Frame` shrink-wraps, so every card is told to span the column.
            ui.set_min_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = CARD_ROW_GAP;
            add(ui)
        });
    (out.inner, out.response.rect)
}

/// What the user clicked on a [`section_head`] row.
#[derive(Default, Clone, Copy)]
pub struct HeadClicks {
    /// The caret or label — collapse or expand the panel.
    pub toggled: bool,
    /// The optional right-hand action icon (`+` on Fill and Stroke).
    pub acted: bool,
    /// The card-level reset a header with overrides offers on hover.
    pub reset: bool,
    /// The box the action icon paints, not its padded hit target, for a `+` that
    /// opens a menu.
    pub action_rect: Option<egui::Rect>,
    /// The `⋯` of a style slot's card.
    pub more: bool,
    /// The box the `⋯` paints, for its menu to hang from.
    pub more_rect: Option<egui::Rect>,
    /// The header's [`HeadDrop`] was pressed.
    pub drop: bool,
    /// The box the [`HeadDrop`] paints, for its menu to hang from.
    pub drop_rect: Option<egui::Rect>,
}

/// A small dropdown on a header's right, its value and a caret: the Appearance
/// card's blend mode. Dim at the default and full strength otherwise, so a
/// changed value shows with the card closed.
#[derive(Clone, Copy)]
pub struct HeadDrop<'a> {
    pub text: &'a str,
    pub strong: bool,
    pub tooltip: &'a str,
}

/// A card's overrides, for its header: a dot and `count` at rest, and on hover a
/// card-level reset named `reset` (*Reset effects*); on a right-click, a menu of
/// that reset and `push` (*Push effects to main*).
#[derive(Clone, Copy)]
pub struct HeadOverrides<'a> {
    pub count: usize,
    pub reset: &'a str,
    pub push: &'a str,
}

/// The control on the right of a [`section_head`], if it has one.
///
/// `active` (a toggle such as Transform's crosshair stays tinted on) and `enabled`
/// (pressable; a control with nothing to act on stays in place) are independent,
/// so a one-shot can be inert ([`HeadAction::inert`]) and so can a toggle.
#[derive(Clone, Copy)]
pub struct HeadAction {
    pub glyph: &'static str,
    /// Accent-tinted while on. `false` for a one-shot action.
    pub active: bool,
    /// `false` dims the glyph and makes the click a no-op — for a control that
    /// has nothing to act on, which must say so rather than take the press.
    pub enabled: bool,
    pub tooltip: &'static str,
}

impl HeadAction {
    /// A one-shot action — the `+` that adds a paint.
    pub fn new(glyph: &'static str, tooltip: &'static str) -> Self {
        Self {
            glyph,
            active: false,
            enabled: true,
            tooltip,
        }
    }

    /// A one-shot action with nothing to act on: dimmed, inert, and still there so
    /// the panel does not jump. The tooltip carries the reason.
    pub fn inert(glyph: &'static str, tooltip: &'static str) -> Self {
        Self {
            glyph,
            active: false,
            enabled: false,
            tooltip,
        }
    }

    /// A switch that stays on.
    pub fn toggle(glyph: &'static str, active: bool, enabled: bool, tooltip: &'static str) -> Self {
        Self {
            glyph,
            active,
            enabled,
            tooltip,
        }
    }
}

/// A collapsible section header: caret + eyebrow, and an optional right-hand
/// action icon. The whole row toggles, except the action icon's corner. `sense`
/// is false when the caller senses something larger around this row (a collapsed
/// panel's whole card); overlapping targets would toggle twice.
pub fn section_head(
    ui: &mut egui::Ui,
    label: &str,
    open: bool,
    action: Option<HeadAction>,
    sense: bool,
) -> HeadClicks {
    section_head_badged(ui, label, open, action, None, sense)
}

/// [`section_head`] with an optional badge at the right-hand end, left of the
/// action icon: a small accent chip naming a state the card is in. Inert: the row
/// still toggles through it.
pub fn section_head_badged(
    ui: &mut egui::Ui,
    label: &str,
    open: bool,
    action: Option<HeadAction>,
    badge: Option<&str>,
    sense: bool,
) -> HeadClicks {
    section_head_full(ui, label, open, action, badge, None, false, None, sense)
}

/// The width a header's `⋯` takes from the toggle target beside it: its box and
/// the gap to the `+`.
pub const HEAD_MORE_W: f32 = HEAD_ACTION_W + HEAD_MORE_GAP;
/// The laid-out gap between a header's `+` and `⋯` boxes.
pub(super) const HEAD_MORE_GAP: f32 = 5.0;

/// The chip a header's reset takes on hover: its height, and its padding either
/// side of the glyph-and-word.
const HEAD_RESET_H: f32 = 18.0;
const HEAD_RESET_PAD: f32 = 6.0;

/// [`section_head_badged`] with the card's overrides: after the label, a 4-pt
/// neutral dot and the count; with the pointer over the header, a chip
/// (*↺ Reset effects*) whose click is [`HeadClicks::reset`]. The chip's slot is
/// reserved at rest, and registered after the toggle target so it takes the press.
/// `more` puts a `⋯` last at the right-hand end ([`HeadClicks::more`]); `drop`
/// puts a [`HeadDrop`] left of everything else there ([`HeadClicks::drop`]).
#[expect(clippy::too_many_arguments)]
pub fn section_head_full(
    ui: &mut egui::Ui,
    label: &str,
    open: bool,
    action: Option<HeadAction>,
    badge: Option<&str>,
    overrides: Option<HeadOverrides<'_>>,
    more: bool,
    drop: Option<HeadDrop<'_>>,
    sense: bool,
) -> HeadClicks {
    let mut clicks = HeadClicks::default();
    let overrides = overrides.filter(|o| o.count > 0);
    let mut chip: Option<egui::Rect> = None;
    let row = ui
        .horizontal(|ui| {
            // Scoped so the fold's pitch stops before the action icon.
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.x = FOLD_WORD_GAP;
                ui.label(theme::icon_text(
                    if open {
                        icon::CARET_DOWN
                    } else {
                        icon::CARET_RIGHT
                    },
                    EYEBROW_CARET_PT,
                    theme::text::faint(),
                ));
                ui.label(eyebrow(label));
                if let Some(o) = overrides {
                    let w = ui
                        .painter()
                        .layout_no_wrap(
                            o.reset.to_owned(),
                            egui::FontId::proportional(SMALL_PT),
                            theme::text::muted(),
                        )
                        .size()
                        .x
                        + 12.0
                        + 4.0
                        + HEAD_RESET_PAD * 2.0;
                    chip = Some(
                        ui.allocate_exact_size(egui::vec2(w, HEAD_RESET_H), egui::Sense::hover())
                            .0,
                    );
                }
            });

            if action.is_some() || badge.is_some() || more || drop.is_some() {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if more {
                        let pad = egui::Margin {
                            left: (HEAD_MORE_GAP / 2.0) as i8,
                            right: CARD_MARGIN_X as i8,
                            top: HEAD_ACTION_PAD as i8,
                            bottom: HEAD_ACTION_PAD as i8,
                        };
                        let resp = icon_button_padded(
                            ui,
                            icon::DOTS_THREE,
                            egui::Vec2::splat(HEAD_ACTION_W),
                            HEAD_ACTION_GLYPH_PT,
                            false,
                            true,
                            pad,
                        )
                        .on_hover_text("Styles");
                        clicks.more = resp.clicked();
                        clicks.more_rect = Some(resp.rect - pad);
                        // The pads allocate nothing, so the gap is laid out here.
                        ui.add_space(HEAD_MORE_GAP - ui.spacing().item_spacing.x);
                    }
                    if let Some(a) = action {
                        let pad = egui::Margin {
                            left: HEAD_ACTION_PAD as i8,
                            // The rest of the gap the `⋯`'s half left, so an odd
                            // gap is not rounded down a point.
                            right: if more {
                                (HEAD_MORE_GAP - (HEAD_MORE_GAP / 2.0).floor()) as i8
                            } else {
                                CARD_MARGIN_X as i8
                            },
                            top: HEAD_ACTION_PAD as i8,
                            bottom: HEAD_ACTION_PAD as i8,
                        };
                        let resp = icon_button_padded(
                            ui,
                            a.glyph,
                            egui::Vec2::splat(HEAD_ACTION_W),
                            HEAD_ACTION_GLYPH_PT,
                            a.active,
                            a.enabled,
                            pad,
                        )
                        .on_hover_text(a.tooltip);
                        clicks.acted = resp.clicked() && a.enabled;
                        // The painted box, so a menu hung from it sits where the ⋯'s does.
                        clicks.action_rect = Some(resp.rect - pad);
                    }
                    if let Some(word) = badge {
                        head_badge(ui, word);
                    }
                    if let Some(d) = drop {
                        let resp = head_drop(ui, d);
                        clicks.drop = resp.clicked();
                        clicks.drop_rect = Some(resp.rect);
                    }
                });
            }
        })
        .response;

    if sense {
        // `horizontal` shrink-wraps; stretch the target to the card's width.
        let mut hit = row.rect;
        hit.max.x = hit.max.x.max(ui.max_rect().right());
        if action.is_some() {
            // The action's left pad comes off so the targets meet, not overlap.
            hit.max.x -= HEAD_ACTION_W + HEAD_ACTION_PAD;
        }
        if more {
            hit.max.x -= if action.is_some() {
                HEAD_MORE_W
            } else {
                HEAD_ACTION_W + HEAD_ACTION_PAD
            };
        }
        // The drop is the leftmost of the right-hand controls, so the target
        // stops at it.
        if let Some(d) = clicks.drop_rect {
            hit.max.x = hit.max.x.min(d.left());
        }
        let head = ui.interact(
            hit,
            ui.scope_id().with(("section-head", label)),
            egui::Sense::click(),
        );
        clicks.toggled = head.clicked();
        // The chip's reset, and the push beside it, on a right-click: a push
        // reaches every instance, so it is never the chip's one click.
        if let Some(o) = overrides
            && reset_push_menu(&head, o.reset, o.push).is_some()
        {
            clicks.reset = true;
        }
    }
    if let (Some(o), Some(slot)) = (overrides, chip) {
        let mut over = row.rect;
        over.max.x = over.max.x.max(ui.max_rect().right());
        // Not when `sense` is false: the whole-card target would take the press.
        let hovered = sense && ui.rect_contains_pointer(over);
        // Registered whenever the head senses, so `Tab` reaches it; shown while the
        // pointer is over the head or the keyboard is on it.
        let target = sense.then(|| {
            ui.interact(
                slot,
                ui.scope_id().with(("section-reset", label)),
                egui::Sense::click(),
            )
        });
        let p = ui.painter();
        if let Some(target) = target.filter(|t| hovered || t.has_focus()) {
            let ground = if target.hovered() {
                color::hover()
            } else {
                color::field()
            };
            p.rect_filled(slot, 4.0, ground);
            let mid = slot.center().y;
            p.text(
                egui::pos2(slot.left() + HEAD_RESET_PAD + 6.0, mid),
                egui::Align2::CENTER_CENTER,
                icon::ARROW_COUNTER_CLOCKWISE,
                theme::icon_font(12.0),
                theme::text::muted(),
            );
            p.text(
                egui::pos2(slot.left() + HEAD_RESET_PAD + 16.0, mid),
                egui::Align2::LEFT_CENTER,
                o.reset,
                egui::FontId::proportional(SMALL_PT),
                theme::text::strong(),
            );
            if target.clicked() {
                clicks.reset = true;
                // The header's toggle sits under the chip; the reset is the press.
                clicks.toggled = false;
                // The chip goes with the overrides; the keyboard lands on the head.
                if target.has_focus() {
                    let head = ui.scope_id().with(("section-head", label));
                    ui.memory_mut(|m| m.request_focus(head));
                }
            }
        } else {
            override_count(p, slot.left(), slot.center().y, o.count);
        }
    }
    // Where the card's body starts, so a fold section opening it draws no rule.
    let body_top = ui.cursor().top();
    ui.data_mut(|d| d.insert_temp(fold_first_id(ui), body_top));
    clicks
}

/// The key under which a card head notes where its body starts, read by
/// [`fold_rule`].
fn fold_first_id(ui: &egui::Ui) -> egui::Id {
    ui.scope_id().with("fold-first-at")
}

/// The override mark: a 4-pt neutral dot centred at `at`, on a card header, beside
/// an overridden field's label, and in a list item's trailing slot. Neutral
/// because the accent means selected.
pub fn override_dot(p: &egui::Painter, at: egui::Pos2) {
    p.circle_filled(at, 2.0, theme::text::muted());
}

/// Where an [`override_count`]'s digits start, from its left edge, past the
/// dot; a fold title measures its room by it too.
const OVERRIDE_COUNT_DIGITS: f32 = 8.0;

/// An [`override_dot`] and `count` beside it, as a card header shows its
/// overrides and a [`fold_rule`] what its fold holds, from `left` and centred on
/// `mid_y`. Answers the right edge of the number.
pub fn override_count(p: &egui::Painter, left: f32, mid_y: f32, count: usize) -> f32 {
    override_dot(p, egui::pos2(left + 2.0, mid_y));
    p.text(
        egui::pos2(left + OVERRIDE_COUNT_DIGITS, mid_y),
        egui::Align2::LEFT_CENTER,
        count.to_string(),
        egui::FontId::proportional(CAPTION_PT),
        theme::text::muted(),
    )
    .right()
}

/// Which row of a [`reset_push_menu`] was picked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResetOrPush {
    Reset,
    Push,
}

/// The id [`request_push`] and [`take_push`] share.
fn push_request_id() -> egui::Id {
    egui::Id::unique("mastik-push-request")
}

/// Turn the reset a mark reports this frame into a **push**: a field mark's ↺
/// press and its menu's *Push to main* reach the caller as the same hit, and
/// the reset door asks [`take_push`] which one it was. One click per frame, so
/// the one door that commits this frame is the one the menu was on.
pub fn request_push(ctx: &egui::Context) {
    ctx.data_mut(|d| d.insert_temp(push_request_id(), true));
}

/// Whether this frame's reset was asked for as a push ([`request_push`]),
/// clearing the request.
pub fn take_push(ctx: &egui::Context) -> bool {
    ctx.data_mut(|d| d.remove_temp::<bool>(push_request_id()))
        .unwrap_or(false)
}

fn push_refusal_id() -> egui::Id {
    egui::Id::unique("mastik-push-refusal")
}

/// Say, for this frame's reset menus, why the selection cannot push to its
/// main (`None`: it can). Set before the cards are drawn; every *Push to main*
/// row then shows disabled with this reason, as the card's push rows do.
pub fn set_push_refusal(ctx: &egui::Context, why: Option<&'static str>) {
    ctx.data_mut(|d| d.insert_temp(push_refusal_id(), why));
}

/// [`set_push_refusal`]'s reason this frame.
pub fn push_refusal(ctx: &egui::Context) -> Option<&'static str> {
    ctx.data(|d| d.get_temp::<Option<&'static str>>(push_refusal_id()))
        .flatten()
}

/// The right-click menu of anything that resets one thing to its main: `reset`,
/// then `push`, the same thing written into the main (§5.3d). Each row wears its
/// glyph. Sized to its longest row; the push row disabled with
/// [`push_refusal`]'s reason when there is one.
pub fn reset_push_menu(resp: &egui::Response, reset: &str, push: &str) -> Option<ResetOrPush> {
    let refused = push_refusal(&resp.ctx);
    let mut picked = None;
    egui::Popup::context_menu(resp).show(|ui| {
        popup_rows(ui);
        let widest = [reset, push]
            .iter()
            .map(|t| {
                ui.painter()
                    .layout_no_wrap(
                        t.to_string(),
                        egui::FontId::proportional(SMALL_PT),
                        egui::Color32::WHITE,
                    )
                    .size()
                    .x
            })
            .fold(0.0, f32::max);
        ui.set_width((8.0 + 22.0 + widest + 16.0).ceil());
        if menu_item(ui, icon::ARROW_COUNTER_CLOCKWISE, reset, MENU_ROW_H).clicked() {
            picked = Some(ResetOrPush::Reset);
        }
        let row = MenuRow {
            enabled: refused.is_none(),
            ..MenuRow::new(icon::PUSH_TO_MAIN, push)
        };
        let resp = menu_row(ui, row, MENU_ROW_H);
        if let Some(why) = refused {
            resp.on_disabled_hover_text(why);
        } else if resp.clicked() {
            picked = Some(ResetOrPush::Push);
        }
    });
    if picked == Some(ResetOrPush::Push) {
        request_push(&resp.ctx);
    }
    picked
}

/// [`reset_push_menu`] for a field's override mark: *Reset to main* and *Push to
/// main*. Whether either was picked — the mark's hit, a push already requested.
pub(super) fn mark_menu(resp: &egui::Response) -> bool {
    reset_push_menu(resp, "Reset to main", "Push to main").is_some()
}

/// A [`section_head_badged`] badge: an 18-pt accent chip, accent 18% under
/// [`CAPTION_PT`] accent-100 text, 6 pt either side, a 4-pt corner. The player bar's count of
/// phones following wears it too, after its button.
pub fn head_badge(ui: &mut egui::Ui, word: &str) {
    let galley = ui.painter().layout_no_wrap(
        word.to_owned(),
        egui::FontId::proportional(CAPTION_PT),
        color::accent_100(),
    );
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(galley.size().x + 12.0, 18.0),
        egui::Sense::hover(),
    );
    ui.painter()
        .rect_filled(rect, 4.0, color::accent().gamma_multiply(0.18));
    ui.painter().galley(
        rect.center() - galley.size() / 2.0,
        galley,
        color::accent_100(),
    );
}

/// A [`HeadDrop`]: [`SMALL_PT`] text and a 10-pt caret 4 pt after it, muted at
/// the default and strong otherwise, one tier brighter under the pointer. A card's header
/// carries one (the blend mode); a popup row may too, its list a [`drop_list`].
pub fn head_drop(ui: &mut egui::Ui, d: HeadDrop<'_>) -> egui::Response {
    let font = egui::FontId::proportional(SMALL_PT);
    let text_w = ui
        .painter()
        .layout_no_wrap(d.text.to_owned(), font.clone(), theme::text::strong())
        .size()
        .x;
    let (rect, resp) =
        ui.allocate_exact_size(egui::vec2(text_w + 14.0, 18.0), egui::Sense::click());
    // Hover lifts the ink one tier from either, so a changed value answers it too.
    let ink = match (d.strong, resp.hovered()) {
        (true, true) => color::text(),
        (true, false) | (false, true) => theme::text::strong(),
        (false, false) => theme::text::muted(),
    };
    let p = ui.painter();
    let mid = rect.center().y;
    p.text(
        egui::pos2(rect.left(), mid),
        egui::Align2::LEFT_CENTER,
        d.text,
        font,
        ink,
    );
    p.text(
        egui::pos2(rect.right() - 5.0, mid),
        egui::Align2::CENTER_CENTER,
        icon::CARET_DOWN,
        theme::icon_font(10.0),
        ink,
    );
    resp.on_hover_text(d.tooltip)
}

/// A path of names at `pt` in `ink`, each step an [`icon::CARET_RIGHT`] in
/// `text::dim()` with [`CRUMB_GAP`] either side, then `tail` after ` · ` in
/// `text::dim()`: the timeline's scope, a Variants group's instance. One line,
/// cut with an ellipsis at the room the `Ui` has; cut, the whole is its tooltip.
pub fn crumb(
    ui: &mut egui::Ui,
    parts: &[&str],
    tail: Option<&str>,
    pt: f32,
    ink: egui::Color32,
) -> egui::Response {
    let mut job = crumb_job(parts, tail, pt, ink, ink);
    let whole = job.clone();
    job.wrap = egui::text::TextWrapping::truncate_at_width(ui.available_width().max(0.0));
    let galley = ui.fonts_mut(|f| f.layout_job(job));
    let (rect, resp) = ui.allocate_exact_size(galley.size(), egui::Sense::hover());
    let cut = galley.elided;
    ui.painter().galley(rect.min, galley, ink);
    match cut {
        true => resp.on_hover_text(whole),
        false => resp,
    }
}

/// A [`crumb`]'s line: `parts` in `ink`, the last in `last`, carets between in
/// `text::dim()`, and `tail` after a dot.
fn crumb_job(
    parts: &[&str],
    tail: Option<&str>,
    pt: f32,
    ink: egui::Color32,
    last: egui::Color32,
) -> egui::text::LayoutJob {
    let format = |font: egui::FontId, color| egui::TextFormat {
        font_id: font,
        color,
        valign: egui::Align::Center,
        ..Default::default()
    };
    let mut job = egui::text::LayoutJob::default();
    for (i, part) in parts.iter().enumerate() {
        if i > 0 {
            job.append(
                icon::CARET_RIGHT,
                CRUMB_GAP,
                format(theme::icon_font(pt - 1.0), theme::text::dim()),
            );
        }
        let lead = if i > 0 { CRUMB_GAP } else { 0.0 };
        let color = if i + 1 == parts.len() { last } else { ink };
        job.append(part, lead, format(egui::FontId::proportional(pt), color));
    }
    if let Some(tail) = tail {
        job.append(
            &format!(" · {tail}"),
            0.0,
            format(egui::FontId::proportional(pt), theme::text::dim()),
        );
    }
    job
}

/// [`crumb`] painted at `left_center` and cut at `width`, for a head laid out by
/// painter (the command bar's), its last step in `last` (where it stands).
/// Answers its rect and the whole path when it was cut, for the caller's
/// tooltip.
pub fn paint_crumb(
    p: &egui::Painter,
    left_center: egui::Pos2,
    width: f32,
    parts: &[&str],
    pt: f32,
    ink: egui::Color32,
    last: egui::Color32,
) -> (egui::Rect, Option<String>) {
    let mut job = crumb_job(parts, None, pt, ink, last);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(0.0));
    let galley = p.layout_job(job);
    let rect = egui::Align2::LEFT_CENTER.anchor_size(left_center, galley.size());
    let cut = galley.elided.then(|| parts.join(" › "));
    p.galley(rect.min, galley, ink);
    (rect, cut)
}

/// The air either side of a [`crumb`]'s caret.
const CRUMB_GAP: f32 = 4.0;

/// Between one labelled section and the next inside a popover: [`CARD_ROW_GAP`],
/// the pitch the inspector stacks every row at. A `popup_rule` parts sections
/// 1 pt wider: its 5 above, its hairline and its 4 below come to 10.
pub const POPOVER_SECTION_GAP: f32 = CARD_ROW_GAP;

/// Between a small-caps eyebrow and the control it names: tighter than
/// [`CARD_ROW_GAP`], so the label does not float between what it names and the
/// section above.
pub const SECTION_LABEL_GAP: f32 = 5.0;

/// The height of one [`labelled`] control: its eyebrow's line, the label gap
/// and a [`CONTROL_H`] control, for a grid that sizes its cells before drawing.
pub fn labelled_h(ui: &egui::Ui) -> f32 {
    let eyebrow = ui.fonts_mut(|f| f.row_height(&egui::FontId::proportional(EYEBROW_PT)));
    eyebrow + SECTION_LABEL_GAP + CONTROL_H
}

/// One labelled block: the eyebrow, then its controls at the card's own row pitch.
/// The eyebrow lights while the pointer is over the block ([`block_eyebrow`]).
///
/// The label gap and the control gap are two numbers, so they cannot be one
/// `item_spacing.y`.
pub fn labelled<R>(ui: &mut egui::Ui, label: &str, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    labelled_in(ui, label, None, add)
}

/// [`labelled`] whose eyebrow is [`eyebrow_lit`] when `lit`, and only then: the
/// section a popover's pinned picture is drawing.
pub fn labelled_lit<R>(
    ui: &mut egui::Ui,
    label: &str,
    lit: bool,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    labelled_in(ui, label, Some(lit), add)
}

/// [`labelled`] lit by `lit`, or under the pointer when `None`.
fn labelled_in<R>(
    ui: &mut egui::Ui,
    label: &str,
    lit: Option<bool>,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    labelled_with(ui, label, lit, None, add).1
}

/// What a labelled block's eyebrow carries at its right end: a word, or a
/// glyph button for an act a word would crowd (the flow popover's `+`).
#[derive(Clone, Copy)]
enum EyebrowAct<'a> {
    Word(&'a str),
    Glyph(&'a str),
}

/// An eyebrow's glyph act: a box the eyebrow's height, its hit reaching
/// [`EYEBROW_ACT_REACH`] past it, so it stands in the line without heightening it.
const EYEBROW_ACT_BOX: f32 = 14.0;
const EYEBROW_ACT_REACH: i8 = 4;

/// The one scaffold under every labelled block: the eyebrow, lit by `lit` or
/// under the pointer, with `act` — a word or a glyph, whether it is live, and
/// its tip — at its right end when given, then `add` at the card's row gap.
/// Answers the act's response and what `add` answered.
fn labelled_with<R>(
    ui: &mut egui::Ui,
    label: &str,
    lit: Option<bool>,
    act: Option<(EyebrowAct<'_>, bool, &str)>,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> (Option<egui::Response>, R) {
    ui.scope(|ui| {
        // Zero, so the eyebrow's gap is the `add_space` below alone.
        ui.spacing_mut().item_spacing.y = 0.0;
        let lit = lit.unwrap_or_else(|| block_hovered(ui));
        let resp = match act {
            None => {
                ui.label(eyebrow_lit(label, lit));
                None
            }
            Some((act, live, tip)) => {
                let w = ui.available_width();
                let row = ui.allocate_ui_with_layout(
                    egui::vec2(w, 0.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.label(eyebrow_lit(label, lit));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            match act {
                                EyebrowAct::Word(word) => {
                                    word_link_live(ui, word, live).on_hover_text(tip)
                                }
                                // Not live, only dimmed: the caller ignores its click.
                                EyebrowAct::Glyph(glyph) => icon_button_padded(
                                    ui,
                                    glyph,
                                    egui::Vec2::splat(EYEBROW_ACT_BOX),
                                    CLOSE_GLYPH_PT,
                                    false,
                                    live,
                                    egui::Margin::same(EYEBROW_ACT_REACH),
                                )
                                .on_hover_text(tip),
                            }
                        })
                        .inner
                    },
                );
                Some(row.inner)
            }
        };
        ui.add_space(SECTION_LABEL_GAP);
        let inner = ui
            .scope(|ui| {
                ui.spacing_mut().item_spacing.y = CARD_ROW_GAP;
                add(ui)
            })
            .inner;
        (resp, inner)
    })
    .inner
}

/// [`labelled`] with a [`word_link`] act at the eyebrow's right end, for a mode
/// of what the eyebrow heads (the grid map's *Paint areas*). Not `live`, the
/// word is drawn in the disabled ink and only tipped with why. Answers the act's
/// response and what `add` answered.
pub fn labelled_act<R>(
    ui: &mut egui::Ui,
    label: &str,
    act: &str,
    live: bool,
    tip: &str,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> (egui::Response, R) {
    let act = Some((EyebrowAct::Word(act), live, tip));
    let (resp, inner) = labelled_with(ui, label, None, act, add);
    (resp.expect("an act was given"), inner)
}

/// [`labelled_act`] whose act is a glyph button rather than a word: an add
/// (`+`) heading the list it adds to, as the flow popover's *As the flow
/// starts*. Not `live`, it is dimmed and tipped with why, and the caller
/// ignores its click.
pub fn labelled_glyph_act<R>(
    ui: &mut egui::Ui,
    label: &str,
    glyph: &str,
    live: bool,
    tip: &str,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> (egui::Response, R) {
    let act = Some((EyebrowAct::Glyph(glyph), live, tip));
    let (resp, inner) = labelled_with(ui, label, None, act, add);
    (resp.expect("an act was given"), inner)
}

/// A name on the left and its control on the right, one [`CONTROL_H`] row (the
/// player's state card): the name at [`SWITCH_ROW_LABEL_PT`] in `ink`, cut with
/// an ellipsis short of the controls and whole under the pointer; `controls`
/// adds them right to left, first at the edge, [`CARD_COL_GAP`] apart.
/// [`labelled_row`] is the same row with its label never cut.
pub fn label_row<R>(
    ui: &mut egui::Ui,
    name: &str,
    ink: egui::Color32,
    controls: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    name_row(ui, name, Some(ink), true, false, controls)
}

/// The one body of [`label_row`] and [`labelled_row_busy`]: `name` at
/// [`SWITCH_ROW_LABEL_PT`] in `ink` (a switch row's, as enabled, when `None`),
/// cut short of the controls when `cut`, a spinner after it while `busy`;
/// `controls` added right to left, first at the edge, [`CARD_COL_GAP`] apart.
pub(crate) fn name_row<R>(
    ui: &mut egui::Ui,
    name: &str,
    ink: Option<egui::Color32>,
    cut: bool,
    busy: bool,
    controls: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = CARD_COL_GAP;
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().interact_size.y = CONTROL_H;
            let out = controls(ui);
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                let ink = ink.unwrap_or_else(|| crate::ui::switch_row_ink(ui.is_enabled()));
                let words = egui::RichText::new(name)
                    .size(SWITCH_ROW_LABEL_PT)
                    .color(ink);
                let label = egui::Label::new(words);
                ui.add(if cut { label.truncate() } else { label });
                if busy {
                    crate::ui::spinner(ui, crate::ui::SMALL_PT, crate::theme::text::faint());
                }
            });
            out
        })
        .inner
    })
    .inner
}

/// A row's own label that is also its door (a paint row's kind opens its
/// editor, a main's name goes to it, a missing font selects its layers): `text`
/// in the ink its caller gave, cut to the room as `cut` says, on
/// [`color::hover`] under the pointer as a list row is, so it shows it acts.
/// No pointing hand, as nothing in the app wears one. The caller hangs the
/// tooltip that says what the press does.
pub fn label_act(
    ui: &mut egui::Ui,
    text: impl Into<egui::WidgetText>,
    cut: LabelCut,
) -> egui::Response {
    let ground = ui.painter().add(egui::Shape::Noop);
    let label = egui::Label::new(text).sense(egui::Sense::click());
    let label = match cut {
        LabelCut::Whole => label,
        LabelCut::Tipped => label.truncate(),
        LabelCut::Quiet => label.truncate().show_tooltip_when_elided(false),
    };
    let resp = ui.add(label);
    if resp.hovered() {
        let r = resp.rect.expand2(egui::vec2(LABEL_ACT_OUTSET, 1.0));
        let shape = egui::Shape::rect_filled(r, LIST_ROW_RADIUS, color::hover());
        ui.painter().set(ground, shape);
    }
    resp
}

/// Whether a [`label_act`] is cut to its room, and who says the whole of it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LabelCut {
    /// Laid out whole.
    Whole,
    /// Cut with an ellipsis, the whole text its tooltip when cut.
    Tipped,
    /// Cut, the caller's own tooltip leading with the whole name.
    Quiet,
}

/// How far a [`label_act`]'s hover ground reaches past its text at either end.
const LABEL_ACT_OUTSET: f32 = 3.0;

/// The capsule a control bound to a variable sits in (the layers row's and the
/// identity card's bound eye, a variant property's bound switch): `rect` as a
/// pill in the text ink at a low alpha, a step stronger while `hot`. The
/// control's own click still writes past the binding, which detaches it.
pub fn paint_bound_capsule(p: &egui::Painter, rect: egui::Rect, hot: bool) {
    let alpha = if hot { 44 } else { 28 };
    p.rect_filled(rect, rect.height() / 2.0, color::text_a(alpha));
}

/// The bound eye's capsule, around the eye glyph.
pub const BOUND_EYE: egui::Vec2 = egui::vec2(22.0, 18.0);

/// A bare word that acts, at `SMALL_PT` in the flow of `ui`: the accent's 300
/// step, lit to 200 under the pointer, or with `quiet` dim, lit to strong — the
/// status line's *Cancel*, the variables browser's offer to bind other uses.
/// For an act that sits inside a line of words, where a button would outweigh it.
pub fn word_link(ui: &mut egui::Ui, label: &str, quiet: bool) -> egui::Response {
    word_link_pt(ui, label, quiet, SMALL_PT)
}

/// [`word_link`] at `pt`, for a link inside prose of that size: a layer named
/// in the assistant's reply. Its box is one line of that prose, so in a row of
/// lines that tall it sits on their baseline.
pub fn word_link_pt(ui: &mut egui::Ui, label: &str, quiet: bool, pt: f32) -> egui::Response {
    word_link_in(ui, label, quiet, pt, true, false)
}

/// [`word_link`] that may not apply: not `live`, it is drawn in the disabled
/// ink and only senses the pointer, for its tip to say why.
pub fn word_link_live(ui: &mut egui::Ui, label: &str, live: bool) -> egui::Response {
    word_link_in(ui, label, false, SMALL_PT, live, false)
}

fn word_link_in(
    ui: &mut egui::Ui,
    label: &str,
    quiet: bool,
    pt: f32,
    live: bool,
    underline: bool,
) -> egui::Response {
    let word = ui.fonts_mut(|f| {
        f.layout_no_wrap(
            label.to_owned(),
            egui::FontId::proportional(pt),
            egui::Color32::PLACEHOLDER,
        )
    });
    let sense = match live {
        true => egui::Sense::click(),
        false => egui::Sense::hover(),
    };
    let (rect, resp) = ui.allocate_exact_size(word.size(), sense);
    let ink = match (live, quiet, resp.hovered()) {
        (false, ..) => theme::text::disabled(),
        (true, false, false) => color::accent_300(),
        (true, false, true) => color::accent_200(),
        (true, true, false) => theme::text::dim(),
        (true, true, true) => theme::text::strong(),
    };
    ui.painter().galley(rect.min, word, ink);
    if underline {
        let y = rect.bottom() - 1.0;
        ui.painter()
            .hline(rect.x_range(), y, egui::Stroke::new(1.0, ink));
    }
    resp
}

/// A quiet [`word_link_pt`] underlined, for a link that stands where a label
/// would and so needs the underline to read as one: a component face's
/// *4 instances*, which selects them.
pub fn word_link_underlined(ui: &mut egui::Ui, label: &str, pt: f32) -> egui::Response {
    word_link_in(ui, label, true, pt, true, true)
}

/// An [`eyebrow`] in `accent_300()` when `lit`: the section a popover's pinned
/// picture is drawing.
pub fn eyebrow_lit(label: &str, lit: bool) -> egui::RichText {
    match lit {
        true => eyebrow(label).color(color::accent_300()),
        false => eyebrow(label),
    }
}

/// Whether the pointer is over `ui`, by its last pass's rect: the block of
/// controls an eyebrow heads. Not over a popup or window above it.
pub fn block_hovered(ui: &egui::Ui) -> bool {
    ui.rect_contains_pointer(ui.response().rect)
}

/// An [`eyebrow`] heading the `Ui` it is drawn in, [`eyebrow_lit`] while the
/// pointer is over that block, as the Type popover's sections light. Draw it
/// in a scope of its own holding just the controls it labels; a fold's title
/// is not one.
pub fn block_eyebrow(ui: &mut egui::Ui, label: &str) -> egui::Response {
    let lit = block_hovered(ui);
    ui.label(eyebrow_lit(label, lit))
}

/// The head of a popover with no control to lead it (*Export settings*, *Repeat
/// around origin*): its name as an [`eyebrow`], the [`close_button`] against the
/// right margin. Answers whether the × was pressed.
pub fn popover_head(ui: &mut egui::Ui, title: &str) -> bool {
    popover_head_glyph(ui, None, title)
}

/// [`popover_head`] led by `glyph` in `text::muted()` at [`CONTROL_GLYPH_PT`],
/// for a popover that edits one kind of a family (an Interactions action).
pub fn popover_head_glyph(ui: &mut egui::Ui, glyph: Option<&str>, title: &str) -> bool {
    ui.horizontal(|ui| {
        if let Some(g) = glyph {
            ui.label(theme::icon_text(g, CONTROL_GLYPH_PT, theme::text::muted()));
        }
        ui.label(eyebrow(title));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            close_button(ui).clicked()
        })
        .inner
    })
    .inner
}

#[cfg(test)]
mod block_eyebrow_tests {
    use super::*;

    /// A `labelled` block's eyebrow lights while the pointer is over its controls
    /// and goes back off them; `labelled_lit` lights only when told.
    /// flip: `labelled_in` taking `false` for `None` → fails at "lit over its controls".
    #[test]
    fn a_labelled_eyebrow_lights_under_the_pointer() {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let control = std::cell::Cell::new(egui::Rect::NOTHING);
        let frame = |at: egui::Pos2, told: Option<bool>| {
            let input = egui::RawInput {
                events: vec![egui::Event::PointerMoved(at)],
                ..Default::default()
            };
            let mut ink = None;
            for _ in 0..3 {
                let out = ctx.run_ui(input.clone(), |ui| {
                    let add = |ui: &mut egui::Ui| {
                        ui.allocate_exact_size(egui::vec2(120.0, CONTROL_H), egui::Sense::hover())
                            .0
                    };
                    control.set(match told {
                        None => labelled(ui, "Gap", add),
                        Some(lit) => labelled_lit(ui, "Gap", lit, add),
                    });
                });
                ink = out.shapes.iter().find_map(|c| match &c.shape {
                    egui::Shape::Text(t) if t.galley.job.text == "GAP" => {
                        t.galley.job.sections.first().map(|s| s.format.color)
                    }
                    _ => None,
                });
            }
            ink.expect("fixture: the eyebrow is drawn")
        };
        let away = egui::pos2(600.0, 500.0);
        assert_eq!(frame(away, None), theme::text::faint(), "fixture: at rest");
        let over = control.get().center();
        assert!(
            control.get().is_positive(),
            "fixture: the control is laid out"
        );
        assert_eq!(
            frame(over, None),
            color::accent_300(),
            "lit over its controls"
        );
        assert_eq!(
            frame(away, None),
            theme::text::faint(),
            "off again away from it"
        );
        assert_eq!(
            frame(over, Some(false)),
            theme::text::faint(),
            "told not to, it stays off"
        );
        assert_eq!(
            frame(away, Some(true)),
            color::accent_300(),
            "told to, it lights"
        );
    }
}

#[cfg(test)]
mod bold_tests {
    use super::*;

    /// `bold` reaches Inter's weight axis: the same word lays out wider.
    /// flip: `bold` returning its text unchanged → fails at the comparison.
    #[test]
    fn bold_text_is_heavier() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut widths = (0.0, 0.0);
        for _ in 0..2 {
            let _ = ctx.run_ui(Default::default(), |ui| {
                let w = |rt: egui::RichText| {
                    egui::WidgetText::from(rt)
                        .into_galley(ui, None, f32::INFINITY, egui::TextStyle::Body)
                        .size()
                        .x
                };
                let plain = egui::RichText::new("Claude").size(SMALL_PT);
                widths = (w(plain.clone()), w(bold(plain)));
            });
        }
        assert!(widths.1 > widths.0, "bold is wider: {widths:?}");
    }
}

#[cfg(test)]
mod fold_rule_tests {
    use super::*;

    /// A fold rule's long title is cut short of its caret, and its count still
    /// lands inside the column.
    /// flip: `fold_rule_noted` laying its title out uncut → fails at "the count
    /// inside the column" (the uncut title then reaches furthest right).
    #[test]
    fn a_long_fold_title_leaves_room_for_its_count_and_caret() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let label = "Fill \u{b7} Hero banner background for the landing page, second draft";
        let mut column = egui::Rect::NOTHING;
        let out = ctx.run_ui(Default::default(), |ui| {
            ui.allocate_ui(egui::vec2(240.0, 100.0), |ui| {
                ui.set_width(240.0);
                column = ui.max_rect();
                fold_rule_noted(ui, label, false, 2, None);
            });
        });
        let texts: Vec<egui::Rect> = out
            .shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Text(t) => Some(t.visual_bounding_rect()),
                _ => None,
            })
            .collect();
        let caret = texts
            .iter()
            .copied()
            .max_by(|a, b| a.right().total_cmp(&b.right()))
            .expect("the caret");
        let title = texts
            .iter()
            .copied()
            .min_by(|a, b| a.left().total_cmp(&b.left()))
            .expect("the title");
        assert!(
            title.right() <= caret.left(),
            "short of the caret: {title:?} vs {caret:?}"
        );
        let dots = painted_override_dots(&out);
        assert_eq!(dots.len(), 1, "the count's dot");
        assert!(
            dots[0].x < caret.left() && column.contains(dots[0]),
            "the count inside the column, before the caret"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A header's `+` and `⋯` sit `HEAD_MORE_GAP` apart and their press targets meet mid-gap.
    ///
    /// flip: putting back the `⋯`'s `add_space(-item_spacing)` → fails "the boxes are the gap apart".
    #[test]
    fn a_heads_plus_and_more_keep_their_own_presses() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(300.0, 200.0));
        let run = |events: Vec<egui::Event>| {
            let mut clicks = HeadClicks::default();
            let _ = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |ui| {
                    clicks = section_head_full(
                        ui,
                        "Fill",
                        true,
                        Some(HeadAction::new(icon::PLUS, "Add")),
                        None,
                        None,
                        true,
                        None,
                        true,
                    );
                },
            );
            clicks
        };
        run(Vec::new());
        let at_rest = run(Vec::new());
        let (plus, more) = (
            at_rest.action_rect.expect("a +"),
            at_rest.more_rect.expect("a ⋯"),
        );
        assert_eq!(
            more.left() - plus.right(),
            HEAD_MORE_GAP,
            "the boxes are the gap apart"
        );
        let click = |p: egui::Pos2| {
            let press = |pressed| egui::Event::PointerButton {
                pos: p,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            run(vec![egui::Event::PointerMoved(p)]);
            run(vec![press(true), press(false)])
        };
        let y = more.center().y;
        let on_more = click(egui::pos2(more.left() + 1.0, y));
        assert!(on_more.more && !on_more.acted, "the ⋯'s edge is the ⋯'s");
        let mid = (plus.right() + more.left()) / 2.0;
        let left = click(egui::pos2(mid - 1.0, y));
        assert!(left.acted && !left.more, "left of the gap's middle, the +");
        let right = click(egui::pos2(mid + 1.0, y));
        assert!(right.more && !right.acted, "right of it, the ⋯");
    }

    /// A card's eyebrow takes the arrow, not an I-beam (the selectable-labels control proves the hover registered).
    #[test]
    fn a_card_eyebrow_takes_the_arrow_rather_than_the_i_beam() {
        let over_the_eyebrow = |selectable: bool| {
            let ctx = crate::theme::test_context();
            crate::theme::install(&ctx);
            if selectable {
                ctx.all_styles_mut(|s| s.interaction.selectable_labels = true);
            }
            let head = |ui: &mut egui::Ui| {
                section_head(ui, "Appearance", true, None, true);
            };
            let out = ctx.run_ui(Default::default(), head);
            let at = out
                .shapes
                .iter()
                .find_map(|c| match &c.shape {
                    egui::Shape::Text(t) if t.galley.job.text == "APPEARANCE" => {
                        Some(egui::Rect::from_min_size(t.pos, t.galley.size()).center())
                    }
                    _ => None,
                })
                .expect("the eyebrow is painted");
            // Interaction state is last frame's, so hold the pointer for several frames.
            let mut icon = egui::CursorIcon::default();
            for _ in 0..3 {
                let raw = egui::RawInput {
                    events: vec![egui::Event::PointerMoved(at)],
                    ..Default::default()
                };
                icon = ctx.run_ui(raw, head).platform_output.cursor_icon;
            }
            icon
        };
        assert_eq!(
            over_the_eyebrow(false),
            egui::CursorIcon::Default,
            "the header is chrome and a click target — it must not offer to select its own word"
        );
        assert_eq!(
            over_the_eyebrow(true),
            egui::CursorIcon::Text,
            "with egui's default restored the pointer is over the word — \
             so the arrow above is the style's doing and not a missed hover"
        );
    }
}
