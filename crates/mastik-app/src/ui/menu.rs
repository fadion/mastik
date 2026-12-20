//! Menus and dropdowns: the menu's ground, rows, separators and keycaps, where a
//! menu, a dropdown's list and a flyout are placed, the top bar's dropdown heads,
//! and a dropdown's closed face, chevron, height and list rows.

use super::*;

/// The shadow under a menu: [`menu_frame`]'s, and egui's own popups (a
/// `ComboBox`'s list, a tooltip), which `theme::install` gives it so a dropdown's
/// list and a menu cast the same shadow. A dialog's card ([`card_frame`]) casts a
/// deeper one of its own.
pub const MENU_SHADOW: egui::epaint::Shadow = egui::epaint::Shadow {
    offset: [0, 10],
    blur: 24,
    spread: 0,
    color: egui::Color32::from_black_alpha(82),
};

/// One row of a dropdown menu: an icon, a label, and a hover ground across the
/// whole width. Returns the `Response` because a tooltip works in both the live
/// and disabled states only when hung on it: a wrapping `ui.scope` loses the hit
/// test and a `disable()`d `Ui` reports no hover.
pub fn menu_item(ui: &mut egui::Ui, glyph: &str, text: &str, height: f32) -> egui::Response {
    menu_row(ui, MenuRow::new(glyph, text), height)
}

/// One row of a menu, in the full shape a context menu needs
/// (`docs/context-menus.md` §8): [`menu_item`] plus an accelerator, a checked
/// state and a destructive tint. Dropdowns and context menus share it so their
/// sizes cannot drift.
#[derive(Clone, Copy)]
pub struct MenuRow<'a> {
    pub glyph: &'a str,
    pub label: &'a str,
    /// The chord this row answers to, right-aligned in [`theme::text::faint()`].
    pub accel: Option<&'a str>,
    /// Words in the accelerator's place and ink, not read as a chord: a kind
    /// list's sample of what each row gives. Ignored beside an `accel`.
    pub note: Option<&'a str>,
    /// `Some` makes this a checkable row. The glyph column carries the state (the
    /// glyph turns [`color::accent()`], the label full strength); a row with no
    /// glyph of its own shows [`icon::CHECK`] there when on. No tick column.
    pub checked: Option<bool>,
    /// A row that destroys something: [`theme::color::danger()`] on glyph and label
    /// over the ordinary neutral hover ground.
    pub danger: bool,
    /// A row that cannot run now: dimmed, no hover ground, not clickable. The
    /// caller owes it a tooltip saying why, hung off the returned `Response` (see
    /// [`menu_action`] for the spellings that do not work).
    pub enabled: bool,
    /// Who decides whether this row wears the ground. `None` means the pointer.
    /// `Some` is a keyboard highlight (`docs/context-menus.md` §8): the driven menu
    /// passes `Some(true)` on one row and `Some(false)` on the rest, so the pointer
    /// cannot paint a second ground.
    pub highlight: Option<bool>,
    /// The chosen row of a dropdown that holds one value: lit as a ComboBox's
    /// `selectable_label` is (the selection ground and ink), with no tick column.
    /// A disabled chosen row keeps the ground under the disabled ink.
    pub selected: bool,
    /// A picture painted in the glyph column, in the glyph's ink, where the row
    /// has no glyph: the ease menu's curve thumbnails ([`paint_ease_thumb`]).
    pub mark: Option<&'a RowPicture<'a>>,
}

/// A [`MenuRow::mark`]: paints into the glyph column's box in the given ink.
pub type RowPicture<'a> = dyn Fn(&egui::Painter, egui::Rect, egui::Color32) + 'a;

impl<'a> MenuRow<'a> {
    pub fn new(glyph: &'a str, label: &'a str) -> Self {
        Self {
            glyph,
            label,
            accel: None,
            note: None,
            checked: None,
            danger: false,
            enabled: true,
            highlight: None,
            selected: false,
            mark: None,
        }
    }
    pub fn mark(mut self, mark: &'a RowPicture<'a>) -> Self {
        self.mark = Some(mark);
        self
    }
    pub fn selected(mut self, on: bool) -> Self {
        self.selected = on;
        self
    }
    pub fn accel(mut self, accel: Option<&'a str>) -> Self {
        self.accel = accel;
        self
    }
    pub fn note(mut self, note: &'a str) -> Self {
        self.note = Some(note);
        self
    }
    pub fn checked(mut self, on: bool) -> Self {
        self.checked = Some(on);
        self
    }
    pub fn danger(mut self, danger: bool) -> Self {
        self.danger = danger;
        self
    }
    /// Dim the row and take its click. Only the paint and the sense: the
    /// response stays enabled, so its reason hangs on `on_hover_text` (egui never
    /// shows `on_disabled_hover_text` on an enabled response).
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
    /// Give the ground to the caller (see [`Self::highlight`]); pass it on every
    /// row of a menu once any row has it.
    pub fn highlight(mut self, on: bool) -> Self {
        self.highlight = Some(on);
        self
    }
}

pub fn menu_row(ui: &mut egui::Ui, row: MenuRow<'_>, height: f32) -> egui::Response {
    // A dimmed row senses nothing; its tooltip works because egui grants hover to a
    // non-interactive widget above the top interactive one (true in a menu `Area`).
    let (rect, resp) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), height),
        if row.enabled {
            egui::Sense::click()
        } else {
            egui::Sense::empty()
        },
    );
    // `&& enabled` keeps a stale highlight off a row that went dim.
    let hovered = row.highlight.unwrap_or_else(|| resp.hovered()) && row.enabled;
    let on = row.checked == Some(true);
    // Lit even when dimmed: the value a layer holds may be one now refused, and
    // the open menu still shows which it is, in the disabled ink.
    let lit = row.selected;
    let p = ui.painter();
    if lit {
        menu_selected_ground(ui, p, rect);
    } else if hovered {
        p.rect_filled(
            rect,
            egui::CornerRadius::same(LIST_ROW_RADIUS),
            color::hover(),
        );
    }
    // Three tiers: disabled, resting, on or hovered.
    let (glyph_col, label_col, accel_col) = match () {
        _ if !row.enabled => (
            theme::text::disabled(),
            theme::text::disabled(),
            theme::text::disabled(),
        ),
        _ if row.danger => (
            color::danger(),
            color::danger(),
            color::danger().gamma_multiply(0.55),
        ),
        _ if lit => {
            let ink = menu_selected_ink(ui);
            (ink, ink, theme::text::faint())
        }
        _ if on => (color::accent(), color::text(), theme::text::faint()),
        _ if hovered => (color::text(), color::text(), theme::text::faint()),
        _ => (
            theme::text::dim(),
            theme::text::muted(),
            theme::text::faint(),
        ),
    };
    // A checkable row handed `""` carries the tick in the glyph column, so every
    // row of its menu keeps one label column whether checked or not. Any other
    // row handed `""` sets its label at the row's own inset; no menu mixes the two.
    let glyph = match (row.glyph.is_empty(), on) {
        (true, true) => icon::CHECK,
        _ => row.glyph,
    };
    let bare = row.glyph.is_empty() && row.checked.is_none() && row.mark.is_none();
    let glyph_at = egui::pos2(
        rect.left() + MENU_ROW_INSET + MENU_GLYPH_COL / 2.0,
        rect.center().y,
    );
    if !glyph.is_empty() {
        p.text(
            glyph_at,
            egui::Align2::CENTER_CENTER,
            glyph,
            theme::icon_font(MENU_GLYPH_COL),
            glyph_col,
        );
    } else if let Some(mark) = row.mark {
        mark(
            p,
            egui::Rect::from_center_size(glyph_at, egui::Vec2::splat(MENU_GLYPH_COL)),
            glyph_col,
        );
    }
    let label_x = if bare { MENU_ROW_INSET } else { MENU_LABEL_X };
    let tail = match (row.accel, row.note) {
        (Some(accel), _) => Some(crate::input::keys(accel)),
        (None, note) => note.map(std::borrow::Cow::Borrowed),
    };
    // A note built from the user's text (a layer's name) is cut at half the row,
    // so a long one cannot eat the label; chords never come near that.
    let mut tail_cut = false;
    let accel_w = match tail {
        Some(tail) => {
            let (galley, cut) = cut_line(
                p,
                &tail,
                egui::FontId::proportional(CAPTION_PT),
                accel_col,
                (rect.width() - label_x - MENU_ROW_INSET) / 2.0,
            );
            tail_cut = cut;
            let w = galley.size().x;
            p.galley(
                egui::pos2(
                    rect.right() - MENU_ROW_INSET - w,
                    rect.center().y - galley.size().y / 2.0,
                ),
                galley,
                accel_col,
            );
            w + MENU_ACCEL_GAP
        }
        None => 0.0,
    };
    // Cut with an ellipsis so labels built from the user's text (`Reset ‹layer›`)
    // do not run off the card; the full label is the tooltip.
    let (galley, cut) = cut_line(
        p,
        row.label,
        egui::FontId::proportional(SMALL_PT),
        label_col,
        rect.width() - label_x - MENU_ROW_INSET - accel_w,
    );
    p.galley(
        egui::pos2(
            rect.left() + label_x,
            rect.center().y - galley.size().y / 2.0,
        ),
        galley,
        label_col,
    );
    match (cut, tail_cut, row.note) {
        (_, true, Some(note)) if row.accel.is_none() => {
            resp.on_hover_text(format!("{} · {note}", row.label))
        }
        (true, ..) => resp.on_hover_text(row.label),
        _ => resp,
    }
}

/// One of a card's action rows (image editing's, export's): a [`menu_row`] that
/// can be unavailable, dimmed as a menu's rows are, and says why on hover either way.
pub fn menu_action(
    ui: &mut egui::Ui,
    enabled: bool,
    glyph: &str,
    label: &str,
    tip: &dyn Fn(bool) -> String,
) -> bool {
    let row = MenuRow::new(glyph, label).enabled(enabled);
    let resp = menu_row(ui, row, MENU_ROW_H).on_hover_text(tip(enabled));
    enabled && resp.clicked()
}

/// A dropdown's chosen row's ground, as [`menu_row`] paints a
/// [`MenuRow::selected`] one, for a menu that draws its own rows (the library's
/// sort and project filter); its words take [`menu_selected_ink`].
pub fn menu_selected_ground(ui: &egui::Ui, painter: &egui::Painter, rect: egui::Rect) {
    let v = ui.visuals();
    painter.rect_filled(rect, v.widgets.inactive.corner_radius, v.selection.bg_fill);
}

/// The ink of a [`menu_selected_ground`] row's words.
pub fn menu_selected_ink(ui: &egui::Ui) -> egui::Color32 {
    ui.visuals().selection.stroke.color
}

/// The air a [`menu_row`] keeps inside each end; a control set in a menu keeps
/// it off the card's right edge too.
pub const MENU_ROW_INSET: f32 = 8.0;

/// A [`menu_row`]'s glyph column, and the glyph's size in it.
pub const MENU_GLYPH_COL: f32 = 15.0;

/// Where a [`menu_row`]'s label starts after its glyph: the inset, the glyph
/// column, 9pt of air. A list row with a box in the glyph's place uses it too.
pub const MENU_LABEL_X: f32 = MENU_ROW_INSET + MENU_GLYPH_COL + 9.0;

/// The width of the `Ui` inside a popup menu whose [`menu_row`]s say `labels`,
/// as wide as its longest row and no wider (`glyph` keeps their glyph column).
/// Hand it to `set_width`, since a row takes the available width, which in a
/// popup's `Area` runs to the screen's edge. A card of its own padding and
/// border is [`menu_card_width`]'s.
pub fn menu_width<'a>(
    ctx: &egui::Context,
    labels: impl IntoIterator<Item = &'a str>,
    glyph: bool,
) -> f32 {
    let rows: Vec<(&str, Option<&str>)> = labels.into_iter().map(|l| (l, None)).collect();
    menu_rows_width(ctx, &rows, glyph).ceil()
}

/// [`menu_width`] for rows that carry a note ([`MenuRow::note`]): each label
/// with its note beside it, a note counted no wider than the widest label,
/// since [`menu_row`] cuts a long one (a layer's name) at half the row.
pub fn menu_noted_width<'a>(
    ctx: &egui::Context,
    rows: impl IntoIterator<Item = (&'a str, &'a str)>,
    glyph: bool,
) -> f32 {
    let rows: Vec<(f32, &str)> = rows
        .into_iter()
        .map(|(label, note)| (text_width(ctx, label, SMALL_PT), note))
        .collect();
    let cap = rows.iter().map(|(w, _)| *w).fold(0.0, f32::max);
    let widest = rows
        .iter()
        .map(|(w, note)| match note.is_empty() {
            true => *w,
            false => w + text_width(ctx, note, CAPTION_PT).min(cap) + MENU_ACCEL_GAP,
        })
        .fold(0.0, f32::max);
    let label_x = if glyph { MENU_LABEL_X } else { MENU_ROW_INSET };
    (label_x + widest + MENU_ROW_INSET).ceil()
}

/// `text` laid out on one line in `font` and `ink`, cut with an ellipsis to fit
/// `width`, and whether it was cut. A cut name owes its whole self on hover, so a
/// caller with a `Response` passes the `bool` on to say it ([`say_whole_if_cut`]).
pub fn cut_line(
    p: &egui::Painter,
    text: &str,
    font: egui::FontId,
    ink: egui::Color32,
    width: f32,
) -> (std::sync::Arc<egui::Galley>, bool) {
    let mut job =
        egui::text::LayoutJob::single_section(text.to_owned(), egui::TextFormat::simple(font, ink));
    job.wrap = egui::text::TextWrapping {
        max_width: width.max(0.0),
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('…'),
    };
    let galley = p.layout_job(job);
    let cut = galley.elided;
    (galley, cut)
}

/// `resp` saying `whole` under the pointer when its text was `cut` by
/// [`cut_line`], and nothing more when it was shown whole.
pub fn say_whole_if_cut(resp: egui::Response, cut: bool, whole: &str) -> egui::Response {
    match cut {
        true => resp.on_hover_text(whole),
        false => resp,
    }
}

/// `text`'s width on one line at `pt`, in the chrome's proportional face.
pub(super) fn text_width(ctx: &egui::Context, text: &str, pt: f32) -> f32 {
    ctx.fonts_mut(|f| {
        f.layout_no_wrap(
            text.to_owned(),
            egui::FontId::proportional(pt),
            egui::Color32::WHITE,
        )
        .size()
        .x
    })
}

/// The air between a menu row's label and its accelerator; small so every fixed
/// label stays whole (`a_long_reset_label_is_cut_inside_the_row_and_fixed_labels_are_whole`).
pub const MENU_ACCEL_GAP: f32 = 2.0;

/// The total height one separator occupies — the rule plus its air, both sides.
///
/// [`menu_sep`] allocates it and `menu::height` sums it before the menu is shown;
/// `a_menus_computed_height_is_the_height_it_paints` pins the two together.
pub const MENU_SEP_H: f32 = SEP_ABOVE + 1.0 + SEP_BELOW;

/// [`menu_frame`]'s border, on every side.
///
/// A `Frame`'s stroke grows its outer rect, so a card paints `2 * MENU_BORDER`
/// wider and taller than content plus margins; `menu::height` counts it.
pub const MENU_BORDER: f32 = 1.0;

/// The width to give the `Ui` inside a [`menu_frame`] card that is to paint `card`
/// points wide, with `pad` of inner margin. Card widths are stated as the outer
/// card, which `menu_place`, [`MastikApp::popover_left`] and the right-aligning
/// anchors are all handed.
///
/// [`MastikApp::popover_left`]: crate::app::MastikApp::popover_left
pub const fn menu_inner_w(card: f32, pad: f32) -> f32 {
    card - pad * 2.0 - MENU_BORDER * 2.0
}

/// The air above a separator's rule.
pub const SEP_ABOVE: f32 = 5.0;
/// The air below it.
pub const SEP_BELOW: f32 = 4.0;
/// A separator's ink.
pub fn sep_ink() -> egui::Color32 {
    theme::color::text_a(26)
}

/// The hairline between two groups of any list: a menu (`docs/context-menus.md`
/// §8) or a dropdown's.
///
/// One point of [`sep_ink`] with [`SEP_ABOVE`] and [`SEP_BELOW`] around it, snapped
/// to whole device pixels and inside [`MENU_SEP_H`]
/// (`the_rule_still_fits_the_height_the_menu_reserved_for_it`). It allocates
/// exactly, so call it with `item_spacing.y` zero (a menu's rows are).
pub fn menu_sep(ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), MENU_SEP_H),
        egui::Sense::empty(),
    );
    paint_menu_sep(ui.painter(), rect, ui.ctx().pixels_per_point());
}

/// [`menu_sep`]'s rule painted in `band` (one [`MENU_SEP_H`] tall), for a list
/// that lays its rows by hand (the library's search dropdown).
pub fn paint_menu_sep(p: &egui::Painter, band: egui::Rect, ppp: f32) {
    // A point, in whole device pixels, never thinner than one.
    let weight = (1.0 * ppp).round().max(1.0) / ppp;
    let y = ((band.top() + SEP_ABOVE) * ppp).round() / ppp;
    p.rect_filled(
        egui::Rect::from_min_max(
            egui::pos2(band.left(), y),
            egui::pos2(band.right(), y + weight),
        ),
        0,
        sep_ink(),
    );
}

/// A full-width hairline parting one group of rows in a dropdown from the next.
///
/// `menu_sep`'s air, ink and weight, in a column whose `item_spacing.y` is not
/// zero: the gaps subtract it back out so they stay absolute, and the rule is
/// whole device pixels at a device-snapped top, as [`paint_menu_sep`] paints.
pub fn popup_rule(ui: &mut egui::Ui) {
    let spacing = ui.spacing().item_spacing.y;
    ui.add_space(SEP_ABOVE - spacing);
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::empty());
    // The band `paint_menu_sep` reads: its top `SEP_ABOVE` over the rule.
    let band = rect.translate(egui::vec2(0.0, -SEP_ABOVE));
    paint_menu_sep(ui.painter(), band, ui.ctx().pixels_per_point());
    ui.add_space(SEP_BELOW - spacing);
}

/// A sentence inside a menu card, as a confirmation says what goes: wrapped, in
/// the muted ink, inset as far as a row's glyph on both sides and with air above
/// and below, so it neither touches the card's edge nor crowds the rows.
pub fn menu_note(ui: &mut egui::Ui, text: &str) {
    egui::Frame::NONE
        .inner_margin(egui::Margin::symmetric(MENU_ROW_INSET as i8, 4))
        .show(ui, |ui| {
            ui.add(
                egui::Label::new(
                    egui::RichText::new(text)
                        .size(SMALL_PT)
                        .color(theme::text::muted()),
                )
                .wrap(),
            );
        });
}

/// How a [`keycap`] is lit.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cap {
    Plain,
    /// The key a search names (the cheatsheet's query).
    Found,
    /// A modifier the person is holding down.
    Held,
    /// The chord of a command not available here.
    Dead,
}

/// One key as a keycap, its right edge at `right` and centred on `y`: `label` (a
/// key as [`crate::input::key_name`] spells it) on a [`KEYCAP_H`] cap at least as
/// wide as it is tall, with a lower lip. Answers its width. A chord is
/// [`chord_caps`].
pub fn keycap(p: &egui::Painter, right: f32, y: f32, label: &str, cap: Cap) -> f32 {
    let (fg, bg) = match cap {
        Cap::Held => (color::accent_100(), color::accent().gamma_multiply_u8(77)),
        Cap::Found => (color::accent_300(), color::text_a(20)),
        Cap::Plain => (color::text_a(184), color::text_a(20)), // text-ink: on the keycap's ground
        Cap::Dead => (color::text_a(70), color::text_a(10)),   // text-ink: a dead keycap
    };
    let g = p.layout_no_wrap(label.to_owned(), egui::FontId::proportional(CAPTION_PT), fg);
    let size = egui::vec2((g.size().x + 2.0 * KEYCAP_PAD_X).max(KEYCAP_H), KEYCAP_H);
    let rect = egui::Rect::from_min_size(egui::pos2(right - size.x, y - size.y / 2.0), size);
    p.rect_filled(rect, egui::CornerRadius::same(LIST_ROW_RADIUS), bg);
    p.hline(
        (rect.left() + 2.0)..=(rect.right() - 2.0),
        rect.bottom() - 0.5,
        egui::Stroke::new(1.0, color::KEYCAP_LIP),
    );
    p.galley(rect.center() - g.size() / 2.0, g, fg);
    size.x
}

/// A chord (`Ctrl+K`) as its keys' [`keycap`]s, [`KEYCAP_GAP`] apart, the last
/// one's right edge at `right`; on macOS its modifiers in the order the Mac menus
/// write them. Answers the run's width.
pub fn chord_caps(p: &egui::Painter, right: f32, y: f32, accel: &str, live: bool) -> f32 {
    let mut keys: Vec<&str> = accel.split('+').collect();
    if crate::input::on_mac() {
        const ORDER: [&str; 4] = ["Control", "Alt", "Shift", "Ctrl"];
        keys.sort_by_key(|k| ORDER.iter().position(|m| m == k).unwrap_or(ORDER.len()));
    }
    let cap = if live { Cap::Plain } else { Cap::Dead };
    let mut x = right;
    for key in keys.iter().rev() {
        x -= keycap(p, x, y, crate::input::key_name(key), cap) + KEYCAP_GAP;
    }
    right - x - KEYCAP_GAP
}

/// A [`keycap`]'s height, and its narrowest.
pub const KEYCAP_H: f32 = 18.0;
/// A [`keycap`]'s label inset.
const KEYCAP_PAD_X: f32 = 5.0;
/// Between the keycaps of one chord.
pub const KEYCAP_GAP: f32 = 3.0;

/// A section's [`eyebrow`] inside a menu card, inset as [`menu_note`] is so it
/// lines up with the rows' text rather than touching the card's edge.
pub fn menu_eyebrow(ui: &mut egui::Ui, label: &str) {
    egui::Frame::NONE
        .inner_margin(egui::Margin::symmetric(MENU_ROW_INSET as i8, 4))
        .show(ui, |ui| {
            ui.label(eyebrow(label));
        });
}

/// The height a menu card of `rows` rows and `seps` separators paints at, rows
/// `gap` apart and padded `pad`, its border included. Exact, since rows and
/// separators are fixed heights; [`menu_place`] needs it before the card is shown.
pub fn menu_height_with(
    rows: usize,
    seps: usize,
    row_h: f32,
    gap: f32,
    sep_h: f32,
    pad: f32,
) -> f32 {
    let gaps = (rows + seps).saturating_sub(1);
    // The frame's stroke grows its outer rect, so the border counts.
    MENU_BORDER * 2.0 + pad * 2.0 + rows as f32 * row_h + seps as f32 * sep_h + gaps as f32 * gap
}

/// [`menu_height_with`] for a [`menu_frame`] of [`MENU_ROW_H`] rows 1pt apart,
/// padded [`MENU_PAD`].
pub fn menu_height(rows: usize, seps: usize) -> f32 {
    menu_height_with(rows, seps, MENU_ROW_H, 1.0, MENU_SEP_H, MENU_PAD)
}

/// The size the `Area` `id` painted at last frame, for a menu whose rows vary too
/// much to sum: `None` before it has painted once.
pub fn painted_size(ctx: &egui::Context, id: egui::Id) -> Option<egui::Vec2> {
    egui::AreaState::load(ctx, id).and_then(|s| s.size)
}

/// The part of the screen a card `size` big is placed in: [`SCREEN_MARGIN`] in
/// from each edge, so a card at an edge does not read as cut off by it. On an
/// axis the card nearly fills, the margin shrinks to what is left, to none.
fn placing_rect(ctx: &egui::Context, size: egui::Vec2) -> egui::Rect {
    // `content_rect`, not `viewport_rect`: it excludes the strip an OS status bar
    // or notch may cover.
    let screen = ctx.content_rect();
    let margin = |extent: f32, side: f32| ((extent - side) / 2.0).clamp(0.0, SCREEN_MARGIN);
    screen.shrink2(egui::vec2(
        margin(screen.width(), size.x),
        margin(screen.height(), size.y),
    ))
}

/// Where a menu of `size` opened at `at` actually goes, so that all of it stays
/// on screen, [`SCREEN_MARGIN`] in from its edges (`docs/context-menus.md` §8).
/// `egui::Area::fixed_pos` neither flips nor clamps: flip, then round, then
/// clamp, since rounding a clamped value can push it past the bound
/// (`a_menu_is_clamped_after_it_is_rounded_and_not_before`).
pub fn menu_place(ctx: &egui::Context, at: egui::Pos2, size: egui::Vec2) -> egui::Pos2 {
    let screen = placing_rect(ctx, size);
    let mut pos = at;
    if pos.x + size.x > screen.right() {
        pos.x = at.x - size.x;
    }
    if pos.y + size.y > screen.bottom() {
        pos.y = at.y - size.y;
    }
    let ppp = ctx.pixels_per_point();
    let snap = |v: f32| (v * ppp).round() / ppp;
    pos.x = snap(pos.x).clamp(screen.left(), (screen.right() - size.x).max(screen.left()));
    pos.y = snap(pos.y).clamp(screen.top(), (screen.bottom() - size.y).max(screen.top()));
    pos
}

/// How far a popup hangs below what opened it: the two gaps the app has, so a
/// caller names a role rather than a number.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PopupGap {
    /// A list of values under the field that holds one: [`DROPDOWN_GAP`].
    Dropdown,
    /// A menu under the button or head that opens it: [`MENU_GAP`].
    Menu,
}

impl PopupGap {
    /// The gap in points.
    pub const fn pt(self) -> f32 {
        match self {
            Self::Dropdown => DROPDOWN_GAP,
            Self::Menu => MENU_GAP,
        }
    }
}

/// Where a list `size` big opens under the field `under`, `gap` below it: left
/// edges together, or **right edges together** when that would run off the
/// screen, and above the field when below has no room — then clamped by
/// [`menu_place`] (which alone would flip it a list-width left of the field).
pub fn dropdown_place(
    ctx: &egui::Context,
    under: egui::Rect,
    size: egui::Vec2,
    gap: PopupGap,
) -> egui::Pos2 {
    let gap = gap.pt();
    // `menu_place`'s bound, or its flip would undo the choice made here.
    let screen = placing_rect(ctx, size);
    let x = match under.left() + size.x > screen.right() {
        true => under.right() - size.x,
        false => under.left(),
    };
    let y = match under.bottom() + gap + size.y > screen.bottom() {
        true => under.top() - gap - size.y,
        false => under.bottom() + gap,
    };
    menu_place(ctx, egui::pos2(x, y), size)
}

/// Between the canvas's top edge and a [`canvas_popup_area`]'s card.
pub const CANVAS_POPUP_TOP: f32 = 56.0;

/// The most a [`canvas_popup_area`]'s scrolling list stands before it scrolls.
pub const CANVAS_POPUP_LIST_H: f32 = 372.0;

/// Where the command palette hangs: centred on [`card_lane`] (the canvas short
/// of the inspector) or else on `canvas`, [`CANVAS_POPUP_TOP`] under the
/// canvas's top edge, then `moved` by [`card_drag`]. The dialog cards open at
/// [`canvas_dialog_area`] instead.
pub fn canvas_popup_area(
    ctx: &egui::Context,
    id: egui::Id,
    canvas: egui::Rect,
    moved: egui::Vec2,
) -> egui::Area {
    let screen = ctx.content_rect();
    let x = card_lane(ctx).unwrap_or(canvas).center().x;
    egui::Modal::default_area(id).anchor(
        egui::Align2::CENTER_TOP,
        egui::vec2(
            x - screen.center().x,
            canvas.top() - screen.top() + CANVAS_POPUP_TOP,
        ) + moved,
    )
}

/// Where a submenu `size` big, padded `pad`, opens beside the menu row `row`: its
/// first row level with the row, to the right — or the left when the right has
/// no room — then clamped by [`menu_place`]. Short of room below, it shifts up
/// only as far as it must, so it stays beside its row rather than flipping above.
pub fn flyout_place(
    ctx: &egui::Context,
    row: egui::Rect,
    size: egui::Vec2,
    pad: f32,
) -> egui::Pos2 {
    // `menu_place`'s bound, or its flip would throw a list shifted up here above
    // its row.
    let screen = placing_rect(ctx, size);
    // The card's padding and border, so its first row lines up with `row`.
    let lift = pad + MENU_BORDER;
    let x = match row.right() + 4.0 + size.x > screen.right() {
        true => row.left() - 4.0 - size.x,
        false => row.right() + 4.0,
    };
    let y = (row.top() - lift).min(screen.bottom() - size.y);
    menu_place(ctx, egui::pos2(x, y), size)
}

/// The `▸` at the right of a menu row that opens a list beside it.
fn paint_submenu_caret(ui: &egui::Ui, row: egui::Rect) {
    ui.painter().text(
        egui::pos2(row.right() - 10.0, row.center().y),
        egui::Align2::CENTER_CENTER,
        icon::CARET_RIGHT,
        theme::icon_font(11.0),
        theme::text::dim(),
    );
}

/// A popup menu's row that opens a [`flyout`] beside it, `label ▸`: lit while
/// `open`, so it stays lit across the gap to its list and inside it. The caller
/// opens the list on the row's hover or click, and closes it when another row
/// is hovered. A `row` already given a keyboard highlight keeps it instead.
pub fn submenu_row(ui: &mut egui::Ui, row: MenuRow<'_>, open: bool) -> egui::Response {
    // The row about to be drawn: a highlighted row leaves its hover to the caller.
    let next = egui::Rect::from_min_size(
        ui.cursor().min,
        egui::vec2(ui.available_width(), MENU_ROW_H),
    );
    let lit = row.enabled
        && row
            .highlight
            .unwrap_or_else(|| open || ui.rect_contains_pointer(next));
    let resp = menu_row(ui, row.highlight(lit), MENU_ROW_H);
    paint_submenu_caret(ui, resp.rect);
    resp
}

/// [`submenu_row`] in a menu of [`menu_check`] rows, so its label stays in their
/// column: never ticked, lit while `open`.
pub fn submenu_check_row(
    ui: &mut egui::Ui,
    label: &str,
    open: bool,
    height: f32,
) -> egui::Response {
    let resp = menu_check_held(ui, label, false, height, open);
    paint_submenu_caret(ui, resp.rect);
    resp
}

/// The air inside a [`flyout`]'s card by default: a menu's own, so a list beside
/// a menu's row matches it.
pub const FLYOUT_PAD: f32 = MENU_PAD;

/// The list a [`submenu_row`] at `row` opens beside it: a [`menu_frame`] card `w`
/// wide, placed by [`flyout_place`]. [`Flyout::pad`] and [`Flyout::order`] match it
/// to the menu it hangs from; [`Flyout::show`] draws it.
pub fn flyout(id: egui::Id, row: egui::Rect, w: f32) -> Flyout {
    Flyout {
        id,
        row,
        w,
        pad: FLYOUT_PAD,
        order: egui::Order::Tooltip,
        under: false,
    }
}

/// The list a [`head_drop`] inside a popup opens: a [`flyout`] card hung
/// [`DROPDOWN_GAP`] under `drop` (a list of values, [`PopupGap::Dropdown`]),
/// right edges together, placed by [`dropdown_place`].
pub fn drop_list(id: egui::Id, drop: egui::Rect, w: f32) -> Flyout {
    Flyout {
        under: true,
        ..flyout(id, drop, w)
    }
}

/// A [`flyout`] about to be shown.
#[must_use]
pub struct Flyout {
    id: egui::Id,
    row: egui::Rect,
    w: f32,
    pad: f32,
    order: egui::Order,
    /// Under its anchor ([`drop_list`]) rather than beside it.
    under: bool,
}

impl Flyout {
    /// The card's inner margin: the padding of the menu it hangs from, so their
    /// rows line up. [`FLYOUT_PAD`] by default.
    pub fn pad(mut self, pad: f32) -> Self {
        self.pad = pad;
        self
    }

    /// The layer the card shows on, above the menu it hangs from: `Tooltip` by
    /// default, over a popup; a menu in a `Foreground` area of its own may keep its
    /// list beside it there.
    pub fn order(mut self, order: egui::Order) -> Self {
        self.order = order;
        self
    }

    /// Show the card holding `rows` menu rows and `seps` separators, 1pt apart,
    /// that `add` draws. Answers the card's response, for the caller's
    /// click-outside and pointer-inside tests.
    pub fn show(
        self,
        ctx: &egui::Context,
        (rows, seps): (usize, usize),
        add: impl FnOnce(&mut egui::Ui),
    ) -> egui::Response {
        let h = menu_height_with(rows, seps, MENU_ROW_H, 1.0, MENU_SEP_H, self.pad);
        let size = egui::vec2(self.w, h);
        let pos = match self.under {
            true => {
                let under = egui::Rect::from_min_max(
                    egui::pos2(self.row.right() - self.w, self.row.top()),
                    self.row.max,
                );
                dropdown_place(ctx, under, size, PopupGap::Dropdown)
            }
            false => flyout_place(ctx, self.row, size, self.pad),
        };
        egui::Area::new(self.id)
            .order(self.order)
            .fixed_pos(pos)
            .show(ctx, |ui| {
                menu_frame(self.pad).show(ui, |ui| {
                    ui.set_width(menu_inner_w(self.w, self.pad));
                    ui.spacing_mut().item_spacing.y = 1.0;
                    add(ui);
                });
            })
            .response
    }
}

/// Height of a top-bar dropdown's head, and so of its hit target.
pub(crate) const HEAD_H: f32 = 26.0;

/// Empty space a head keeps after its caret, `(HEAD_H - 16) / 2`, the inset an
/// [`icon_button`] gives its glyph, so the two space evenly in one cluster.
pub(crate) const HEAD_PAD: f32 = 5.0;

/// The space before a head's content: [`HEAD_PAD`] plus 2, since the caret's ink
/// is narrower than its glyph box and leaves the right side looking wider.
pub(crate) const HEAD_LEAD: f32 = HEAD_PAD + 2.0;

/// The head of a top-bar dropdown — a mark, `gap` points, then a caret — sensed as
/// one rect, lit like an [`icon_button`] and held lit while `open`. Hand-painted:
/// a `ui.label` wins the hit test over the rect that contains it.
pub fn menu_head(ui: &mut egui::Ui, lead: egui::RichText, gap: f32, open: bool) -> egui::Response {
    menu_head_min(ui, lead, 0.0, gap, open)
}

/// [`menu_head`] whose mark takes at least `min_lead` points, set against the caret,
/// so a readout that changes length moves nothing beside it.
pub fn menu_head_min(
    ui: &mut egui::Ui,
    lead: egui::RichText,
    min_lead: f32,
    gap: f32,
    open: bool,
) -> egui::Response {
    let lay = |ui: &egui::Ui, text: egui::RichText| {
        egui::WidgetText::from(text).into_galley(
            ui,
            Some(egui::TextWrapMode::Extend),
            f32::INFINITY,
            egui::TextStyle::Body,
        )
    };
    let lead = lay(ui, lead);
    let lead_w = lead.size().x.max(min_lead);
    let caret = lay(
        ui,
        theme::icon_text(icon::CARET_DOWN, 12.0, theme::text::dim()),
    );

    let (rect, resp) = ui.allocate_exact_size(
        egui::vec2(HEAD_LEAD + lead_w + gap + caret.size().x + HEAD_PAD, HEAD_H),
        egui::Sense::click(),
    );
    // Centred rather than baseline-aligned: different sizes and fonts.
    let p = ui.painter();
    let at = |g: &std::sync::Arc<egui::Galley>, x: f32| {
        egui::pos2(x, rect.center().y - g.size().y / 2.0)
    };
    // A disabled head still hovers, for its tooltip, but never lights.
    let lit = open || (resp.hovered() && ui.is_enabled());
    if lit {
        p.rect_filled(
            rect,
            egui::CornerRadius::same(BUTTON_R),
            theme::color::hover(),
        );
    }
    let ink_of = |g: &std::sync::Arc<egui::Galley>, pos: egui::Pos2| {
        if lit {
            p.galley_with_override_text_color(pos, g.clone(), color::text());
        } else {
            p.galley(pos, g.clone(), egui::Color32::PLACEHOLDER);
        }
    };
    let ink = rect.left() + HEAD_LEAD;
    ink_of(&lead, at(&lead, ink + lead_w - lead.size().x));
    ink_of(&caret, at(&caret, ink + lead_w + gap));
    resp
}

/// A dropdown row that carries a checkmark, as in the View and Snap menus: a
/// [`menu_row`] with no glyph, checkable, so its tick takes the glyph column and
/// labels stay in one line whether or not it shows.
pub fn menu_check(ui: &mut egui::Ui, label: &str, on: bool, height: f32) -> bool {
    menu_check_response(ui, label, on, height).clicked()
}

/// [`menu_check`], answering the row's whole response, for a caller that watches
/// its hover.
pub fn menu_check_response(
    ui: &mut egui::Ui,
    label: &str,
    on: bool,
    height: f32,
) -> egui::Response {
    menu_check_held(ui, label, on, height, false)
}

/// [`menu_check_response`] for [`submenu_check_row`]: `held` lights it whatever the
/// pointer does, so it stays lit across the gap to its open submenu and inside it.
fn menu_check_held(
    ui: &mut egui::Ui,
    label: &str,
    on: bool,
    height: f32,
    held: bool,
) -> egui::Response {
    let row = MenuRow::new("", label).checked(on);
    let row = if held { row.highlight(true) } else { row };
    menu_row(ui, row, height)
}

/// The painted width a dropdown of [`menu_check`] rows needs so its widest
/// label fits — `floor` or more, the row's inset on the right as on the left.
pub fn menu_check_width(ctx: &egui::Context, labels: &[&str], pad: f32, floor: f32) -> f32 {
    let rows: Vec<(&str, Option<&str>)> = labels.iter().map(|l| (*l, None)).collect();
    menu_card_width(ctx, &rows, true, pad, floor)
}

/// The painted width of a menu card (its `pad` and border included, where
/// [`menu_width`] answers the inner `Ui`'s) whose rows, `(label, accel)`, may
/// carry an accelerator, measured as [`menu_row`] lays the pair: the label, the
/// gap, the spelled chord. `glyph` keeps the glyph (or tick) column before the
/// labels; without it a row is bare, its label at the row's own inset.
pub fn menu_card_width(
    ctx: &egui::Context,
    rows: &[(&str, Option<&str>)],
    glyph: bool,
    pad: f32,
    floor: f32,
) -> f32 {
    let row = menu_rows_width(ctx, rows, glyph);
    (row + 2.0 * pad + 2.0 * MENU_BORDER).ceil().max(floor)
}

/// The width the widest of `rows` takes as [`menu_row`] lays it out: the glyph
/// column when `glyph` (else the row's inset), the label, the accelerator after
/// its gap, the inset at the end. The one measure every menu width is built on.
fn menu_rows_width(ctx: &egui::Context, rows: &[(&str, Option<&str>)], glyph: bool) -> f32 {
    let widest = rows
        .iter()
        .map(|(label, accel)| {
            let chord = accel.map_or(0.0, |a| {
                text_width(ctx, &crate::input::keys(a), CAPTION_PT) + MENU_ACCEL_GAP
            });
            text_width(ctx, label, SMALL_PT) + chord
        })
        .fold(0.0, f32::max);
    // `menu_row`'s label column (or a bare row's inset), then its right inset.
    let label_x = if glyph { MENU_LABEL_X } else { MENU_ROW_INSET };
    label_x + widest + MENU_ROW_INSET
}

/// The air between a button and the menu it opens (the top bar's menus and the
/// inspector's popup menus), which `egui::Popup::menu` leaves at none.
pub const MENU_GAP: f32 = 6.0;

/// The floating ground a dropdown menu sits on: the card's fill and hairline
/// with a deeper shadow. `pad` is its inner margin.
pub fn menu_frame(pad: f32) -> egui::Frame {
    egui::Frame::NONE
        .fill(color::card())
        .stroke(egui::Stroke::new(
            MENU_BORDER,
            theme::color::text_on(color::card(), 15),
        ))
        .shadow(MENU_SHADOW)
        .corner_radius(egui::CornerRadius::same(BUTTON_R))
        .inner_margin(egui::Margin::same(pad as i8))
}

/// The air inside a menu's card: [`menu_frame`]'s `pad` for a dropdown, a
/// context menu or a bar's menu, and egui's own popup menus' (`theme`'s
/// `menu_margin`), so a [`flyout`] beside any of them matches.
pub const MENU_PAD: f32 = 5.0;

/// A dropdown's closed face when its choice has no glyph: the word at
/// [`CONTROL_PT`] in the value ink, [`glyph_and_text`]'s glyphless twin.
pub fn combo_text(text: &str) -> egui::WidgetText {
    egui::RichText::new(text)
        .size(CONTROL_PT)
        .color(color::text())
        .into()
}

/// Size of the chevron every dropdown closes with.
pub const COMBO_CHEVRON_PT: f32 = 13.0;
/// Its ink: `text::dim()`, the same as the menu heads' caret.
pub fn combo_chevron_ink() -> egui::Color32 {
    theme::text::dim()
}

/// Set up a dropdown's menu rows, inside a `ComboBox::show_ui` closure, and hold
/// the list [`DROPDOWN_GAP`] off its field.
///
/// `ComboBox` opens its list with `Popup::menu`'s zero gap and has no hook for
/// one, so the gap is a translation of the popup's layer, which moves its hit
/// tests with its ink: down when it opened below the field, up when above.
/// A menu that already sets its own `.gap` uses [`popup_rows`] instead.
pub fn menu_rows(ui: &mut egui::Ui) {
    popup_rows(ui);
    let layer = ui.layer_id();
    let above =
        egui::AreaState::load(ui.ctx(), layer.id).is_some_and(|s| s.pivot.y() == egui::Align::Max);
    let dy = if above { -DROPDOWN_GAP } else { DROPDOWN_GAP };
    ui.ctx().set_transform_layer(
        layer,
        egui::emath::TSTransform::from_translation(egui::vec2(0.0, dy)),
    );
}

/// The air between a dropdown's field and its open list.
pub const DROPDOWN_GAP: f32 = 2.0;

/// The list a value field's clickable `unit` opens (a size's *px / % / Hug /
/// Fill*, a track's *px / fr / auto*): one dropdown row per `(word, tooltip)`,
/// right edges with the unit, `lit` the unit in force. Answers the row picked.
/// **The lit row picks nothing**: re-picking the unit already set would write a
/// conversion, which can round the value (`33.33%` to `33.3%`).
pub fn unit_menu(
    unit: &egui::Response,
    rows: &[(&str, &str)],
    lit: Option<usize>,
) -> Option<usize> {
    let mut picked = None;
    // Anchored on the unit, right edges together: a field's response starts at
    // its prefix, so the list would open under the letter at the field's left.
    egui::Popup::menu(unit)
        .align(egui::RectAlign::BOTTOM_END)
        .show(|ui| {
            menu_rows(ui);
            // The dropdowns' row padding: `Popup::menu`'s own style cuts `x` to 2,
            // leaving "px" touching the highlight. `y` is one of the two values
            // `MENU_ROW_H`'s floor is proved against
            // (`a_menu_rows_height_does_not_depend_on_its_state`).
            ui.spacing_mut().button_padding = egui::vec2(8.0, 2.0);
            for (i, (word, tip)) in rows.iter().enumerate() {
                let row = ui
                    .selectable_label(lit == Some(i), *word)
                    .on_hover_text(*tip);
                if row.clicked() && lit != Some(i) {
                    picked = Some(i);
                }
            }
        });
    picked
}

/// The tallest a dropdown's open list grows before it scrolls: twelve rows and
/// the theme's 6pt item spacing between them (the theme's `combo_height`, which
/// egui gives the list's scroll area, inside its padding). egui's own 200
/// scrolled a ten-row list; a list that wants another cap sets `ComboBox::height`.
pub const DROPDOWN_MAX_H: f32 = 12.0 * MENU_ROW_H + 11.0 * 6.0;

/// [`menu_rows`]' row setup alone, for a popup that sets its own `.gap`.
///
/// The rows draw no stroke in any state (`bg_stroke` zeroed on all four), so a row's
/// margin is `button_padding` exactly and the fill is the hover cue.
/// [`MENU_ROW_H`] is the height floor, and the padding is set here because a
/// `ComboBox` list is built from the global style, not from the scope its face was
/// drawn in.
pub fn popup_rows(ui: &mut egui::Ui) {
    ui.spacing_mut().interact_size.y = MENU_ROW_H;
    ui.spacing_mut().button_padding.y = 2.0;
    let w = &mut ui.visuals_mut().widgets;
    for state in [&mut w.inactive, &mut w.hovered, &mut w.active, &mut w.open] {
        state.bg_stroke = egui::Stroke::NONE;
        state.corner_radius = egui::CornerRadius::same(LIST_ROW_RADIUS);
    }
}

/// A card dropdown's closed face at [`CONTROL_H`], set in the `Ui` it is about to
/// be laid out in: a combo paints exactly `interact_size.y`, and the theme's is 24.
/// Call it in a scope of the combo's own, since it reaches every control after it.
/// The popup sets its own row heights ([`menu_rows`]).
pub fn combo_height(ui: &mut egui::Ui) {
    ui.spacing_mut().interact_size.y = CONTROL_H;
    ui.spacing_mut().button_padding.y = 0.0;
}

/// A dropdown exactly `width` wide whatever its choice is called: a [`combo_height`]
/// `ComboBox` with [`combo_chevron`] whose `face` is cut with an ellipsis to fit,
/// and only then says `whole` under the pointer. For a choice named by the person
/// (a layer, a variable, a script), which would otherwise widen its card.
///
/// egui cuts the face against the room its parent offers, not `.width()`, so the
/// box is allocated here at `width`, and the cut is measured as egui lays it.
pub fn fitted_combo<R>(
    ui: &mut egui::Ui,
    salt: impl std::hash::Hash + std::fmt::Debug,
    width: f32,
    face: impl Into<egui::WidgetText>,
    whole: &str,
    menu: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<Option<R>> {
    fitted_combo_h(ui, salt, width, CONTROL_H, face, whole, menu)
}

/// [`fitted_combo`] `height` tall rather than [`CONTROL_H`]: a list row's
/// dropdown at the toolbar scale (*Fill with content*'s preview rows).
pub fn fitted_combo_h<R>(
    ui: &mut egui::Ui,
    salt: impl std::hash::Hash + std::fmt::Debug,
    width: f32,
    height: f32,
    face: impl Into<egui::WidgetText>,
    whole: &str,
    menu: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<Option<R>> {
    let face = face.into();
    ui.allocate_ui_with_layout(
        egui::vec2(width, height),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.spacing_mut().interact_size.y = height;
            ui.spacing_mut().button_padding.y = 0.0;
            let s = ui.spacing();
            let room = width - 2.0 * s.button_padding.x - s.icon_spacing - s.icon_width;
            let cut = face
                .clone()
                .into_galley(
                    ui,
                    Some(egui::TextWrapMode::Truncate),
                    room,
                    egui::TextStyle::Button,
                )
                .elided;
            let out = egui::ComboBox::from_id_salt(opening_salt(ui, salt))
                .icon(combo_chevron)
                .width(width)
                .truncate()
                .selected_text(face)
                .show_ui(ui, menu);
            let response = match cut {
                true => out.response.on_hover_text(whole),
                false => out.response,
            };
            let response = refuse_tip(ui, response);
            egui::InnerResponse {
                inner: out.inner,
                response,
            }
        },
    )
    .inner
}

/// The key a dropdown's `ComboBox` is built with: `salt` and how many times its
/// list has closed. An egui popup lays its list out in the size it painted at
/// last time, so a list that grew since opened cut short with a scroll bar and
/// a wider one clipped; a new key each opening has egui measure it afresh before
/// its first visible frame. Call it in the `Ui` the combo is added to.
pub fn opening_salt(
    ui: &egui::Ui,
    salt: impl std::hash::Hash + std::fmt::Debug,
) -> (egui::Id, u32) {
    let base = ui.make_persistent_id(salt).with("opening");
    let ctx = ui.ctx();
    let (n, was_open) = ctx.data(|d| d.get_temp::<(u32, bool)>(base).unwrap_or_default());
    // As `ComboBox` keys its button and then its popup.
    let popup = ui
        .make_persistent_id(egui::IdSalt::new((base, n)))
        .with("popup");
    let open = egui::Popup::is_id_open(ctx, popup);
    let n = match was_open && !open {
        true => n.wrapping_add(1),
        false => n,
    };
    ctx.data_mut(|d| d.insert_temp(base, (n, open)));
    (base, n)
}

/// The arrow at the closed end of a `ComboBox` — a caret glyph at one fixed
/// colour, in place of egui's triangle, which goes white when open.
///
/// Every new `ComboBox` owes `.icon(combo_chevron)`: `Style` has no hook for it.
/// To audit, compare the counts of `ComboBox::from_id_salt` and that call over
/// `crates/mastik-app/src`; only the `"probe"` combos in `#[cfg(test)]` lack one.
pub fn combo_chevron(
    ui: &egui::Ui,
    rect: egui::Rect,
    _visuals: &egui::style::WidgetVisuals,
    _open: bool,
) {
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        icon::CARET_DOWN,
        theme::icon_font(COMBO_CHEVRON_PT),
        combo_chevron_ink(),
    );
}

/// One icon glyph as widget text, for a control whose closed state is an icon
/// and nothing else, in full-strength ink since no label sits beside it.
pub fn glyph_only(glyph: &'static str) -> egui::WidgetText {
    let mut job = egui::text::LayoutJob::default();
    job.append(
        glyph,
        0.0,
        egui::TextFormat {
            font_id: theme::icon_font(16.0),
            color: theme::text::strong(),
            valign: egui::Align::Center,
            ..Default::default()
        },
    );
    job.into()
}

/// A dimmed icon glyph followed by a label, as one run of widget text.
///
/// For where a [`Prefix`] cannot reach: a `ComboBox`'s `selected_text` is a single
/// `WidgetText`.
pub fn glyph_and_text(glyph: &str, text: &str) -> egui::WidgetText {
    glyph_and_text_tinted(glyph, text, theme::text::faint())
}

/// A dropdown face whose lead is a swatch in place of a glyph: [`glyph_and_text`]
/// with the glyph clear, so the text sits where every glyph-led face puts it, and
/// [`face_swatch`] painting the swatch where the glyph was, over the drawn combo.
pub fn swatch_face_text(text: &str) -> egui::WidgetText {
    glyph_and_text_tinted(theme::icon::IMAGE, text, egui::Color32::TRANSPARENT)
}

/// A [`MenuRow::mark`]'s picture on a dropdown's closed face, at the glyph's
/// place and in a glyph's ink, so the face wears what its chosen row wears (the
/// ease menu's curve). The face's text is [`swatch_face_text`], which keeps the
/// glyph's room clear.
pub fn face_mark(ui: &egui::Ui, face: egui::Rect, mark: &RowPicture<'_>) {
    let at = egui::pos2(
        face.left() + ui.spacing().button_padding.x,
        face.center().y - FACE_SWATCH / 2.0,
    );
    let rect = egui::Rect::from_min_size(at, egui::Vec2::splat(FACE_SWATCH));
    mark(ui.painter(), rect, theme::text::faint());
}

/// A note at a dropdown face's right end, before its chevron, in the faint ink
/// and caption size a [`MenuRow::note`] wears: what the choice belongs to
/// (Change to's instance). Painted only when it fits beside the face's
/// `shown` text, led by a glyph when `glyph`; answers whether it was, so the
/// caller can say it elsewhere when not.
pub fn face_note(ui: &egui::Ui, face: egui::Rect, glyph: bool, shown: &str, note: &str) -> bool {
    let s = ui.spacing();
    let lead = match glyph {
        true => CONTROL_GLYPH_PT + 7.0,
        false => 0.0,
    };
    let room = face.width() - 2.0 * s.button_padding.x - s.icon_spacing - s.icon_width - lead;
    let ctx = ui.ctx();
    let note_w = text_width(ctx, note, CAPTION_PT);
    if text_width(ctx, shown, CONTROL_PT) + MENU_ACCEL_GAP + note_w > room {
        return false;
    }
    let right = face.right() - s.button_padding.x - s.icon_width - s.icon_spacing;
    ui.painter().text(
        egui::pos2(right, face.center().y),
        egui::Align2::RIGHT_CENTER,
        note,
        egui::FontId::proportional(CAPTION_PT),
        theme::text::faint(),
    );
    true
}

/// [`swatch_face_text`]'s swatch, painted on the combo `face` (its response's
/// rect) at the glyph's place: a [`FACE_SWATCH`] square, centred on the line.
pub fn face_swatch(ui: &egui::Ui, face: egui::Rect, bg: egui::Color32, paint: Swatch<'_>) {
    let at = egui::pos2(
        face.left() + ui.spacing().button_padding.x,
        face.center().y - FACE_SWATCH / 2.0,
    );
    let rect = egui::Rect::from_min_size(at, egui::Vec2::splat(FACE_SWATCH));
    paint_swatch(ui.painter(), rect, bg, paint);
}

/// A [`face_swatch`]'s side: the colour rows' chip, inside the glyph's advance so
/// the text after it keeps its gap.
pub const FACE_SWATCH: f32 = COLOUR_CHIP;

/// [`glyph_and_text`] with the glyph in a colour of the caller's choosing.
///
/// The type family row wears `TEXT_AA` in [`theme::color::warn()`] when the family
/// cannot be had.
pub fn glyph_and_text_tinted(
    glyph: &str,
    text: &str,
    glyph_col: egui::Color32,
) -> egui::WidgetText {
    glyph_job(glyph, text, glyph_col).into()
}

/// [`glyph_and_text_tinted`]'s run, for a caller appending to it.
fn glyph_job(glyph: &str, text: &str, glyph_col: egui::Color32) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    job.append(
        glyph,
        0.0,
        egui::TextFormat {
            font_id: theme::icon_font(CONTROL_GLYPH_PT),
            color: glyph_col,
            valign: egui::Align::Center,
            ..Default::default()
        },
    );
    job.append(
        text,
        7.0,
        egui::TextFormat {
            font_id: egui::FontId::proportional(CONTROL_PT),
            color: color::text(),
            valign: egui::Align::Center,
            ..Default::default()
        },
    );
    job
}

/// [`glyph_and_text`] followed by a faint `tag`, the way a menu row shows its
/// accelerator: the Element row's `Header <header>`.
pub fn glyph_text_and_tag(glyph: &str, text: &str, tag: &str) -> egui::WidgetText {
    let mut job = glyph_job(glyph, text, theme::text::faint());
    job.append(
        tag,
        7.0,
        egui::TextFormat {
            font_id: egui::FontId::proportional(CONTROL_PT),
            color: theme::text::faint(),
            valign: egui::Align::Center,
            ..Default::default()
        },
    );
    job.into()
}

#[cfg(test)]
mod dropdown_place_tests {
    use super::{PopupGap, dropdown_place};
    use eframe::egui;

    /// A list opens under its field, flips to right-aligned or above at the screen edges, and is clamped on screen.
    ///
    /// flip: `dropdown_place` answering `menu_place` → fails "under it, left edges together".
    #[test]
    fn a_list_opens_under_its_field_or_flips_at_the_edges() {
        let ctx = crate::theme::test_context();
        let _ = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, 600.0),
                )),
                ..Default::default()
            },
            |_| {},
        );
        let size = egui::vec2(200.0, 150.0);
        let field =
            |x: f32, y: f32| egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(100.0, 20.0));
        assert_eq!(
            dropdown_place(&ctx, field(50.0, 50.0), size, PopupGap::Menu),
            egui::pos2(50.0, 76.0),
            "under it, left edges together"
        );
        assert_eq!(
            dropdown_place(&ctx, field(650.0, 50.0), size, PopupGap::Menu),
            egui::pos2(550.0, 76.0),
            "right edges together"
        );
        assert_eq!(
            dropdown_place(&ctx, field(50.0, 500.0), size, PopupGap::Menu),
            egui::pos2(50.0, 344.0),
            "above it at the bottom"
        );
        let tall = egui::vec2(200.0, 900.0);
        assert_eq!(
            dropdown_place(&ctx, field(50.0, 50.0), tall, PopupGap::Menu).y,
            0.0,
            "a list taller than the screen is clamped to its top"
        );
    }
}

#[cfg(test)]
mod context_menu_chrome_tests {
    use super::*;

    /// A viewport, in points, with nothing covered.
    fn ctx_at(ppp: f32) -> egui::Context {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        ctx.set_pixels_per_point(ppp);
        let _ = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1400.0, 900.0),
                )),
                ..Default::default()
            },
            |_| {},
        );
        ctx
    }

    /// A `menu_frame` sized by `menu_inner_w` paints the width it is named, for every `(width, pad)` pair the app uses.
    ///
    /// It pins `menu_inner_w`'s arithmetic only.
    ///
    /// flip: `set_width(w - pad * 2.0)` → every row is out by `2 * MENU_BORDER`.
    #[test]
    fn a_menu_card_paints_the_width_it_is_named() {
        let ctx = ctx_at(1.0);
        for (name, w, pad) in [
            ("context menu", 210.0, 5.0),
            ("zoom", 150.0, 5.0),
            ("view/snap", 160.0, 5.0),
            ("popover", crate::app::POPOVER_W, 11.0),
        ] {
            let mut painted = 0.0_f32;
            let _ = ctx.run_ui(Default::default(), |ui| {
                painted = menu_frame(pad)
                    .show(ui, |ui| {
                        ui.set_width(menu_inner_w(w, pad));
                        ui.label("x");
                    })
                    .response
                    .rect
                    .width();
            });
            assert!(
                (painted - w).abs() < 0.01,
                "the {name} card is named {w} and paints {painted}"
            );
        }
    }

    /// A menu opened at any corner stays inside the viewport at 100% and 150%, and lies wholly on one side of the press on each axis (the flip).
    #[test]
    fn a_menu_opened_at_any_corner_stays_inside_the_viewport() {
        let size = egui::vec2(210.0, 460.0);
        for ppp in [1.0, 1.5] {
            let ctx = ctx_at(ppp);
            let screen = ctx.content_rect();
            assert!(
                size.y < screen.height(),
                "the fixture menu has to fit, or the clamp answers for the flip"
            );
            for at in [
                screen.left_top(),
                screen.right_top(),
                screen.left_bottom(),
                screen.right_bottom(),
                // Just inside the bottom-right, where the flip must fire without the clamp saving it.
                screen.right_bottom() - egui::vec2(3.0, 3.0),
            ] {
                let pos = menu_place(&ctx, at, size);
                let placed = egui::Rect::from_min_size(pos, size);
                assert!(
                    screen.contains_rect(placed),
                    "at {at:?} ppp {ppp}: {placed:?} escapes {screen:?}"
                );
                // Half a point of slack for device-pixel rounding at 150%.
                assert!(
                    pos.x >= at.x - 0.5 || pos.x + size.x <= at.x + 0.5,
                    "at {at:?} ppp {ppp}: {placed:?} straddles the press in x"
                );
                assert!(
                    pos.y >= at.y - 0.5 || pos.y + size.y <= at.y + 0.5,
                    "at {at:?} ppp {ppp}: {placed:?} straddles the press in y"
                );
            }
        }
    }

    /// A menu taller than the viewport clamps to its top (the head rows) rather than flips.
    #[test]
    fn a_menu_taller_than_the_viewport_is_pinned_to_its_top() {
        let ctx = ctx_at(1.0);
        let screen = ctx.content_rect();
        let size = egui::vec2(210.0, screen.height() + 200.0);
        let pos = menu_place(&ctx, screen.center(), size);
        assert_eq!(pos.y, screen.top(), "a too-tall menu must keep its head");
    }

    /// A dimmed menu row is still hoverable (so its tooltip can land) and refuses the click.
    ///
    /// flip: `Sense::click()` inside a `ui.disable()`d scope → `hovered()` is false.
    #[test]
    fn a_dimmed_menu_row_is_still_hoverable_and_still_refuses_the_click() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let at = egui::pos2(60.0, 12.0);
        let mut hovered = false;
        let mut clicked = false;
        for pass in 0..4 {
            let out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(300.0, 200.0),
                    )),
                    events: if pass == 2 {
                        vec![
                            egui::Event::PointerMoved(at),
                            egui::Event::PointerButton {
                                pos: at,
                                button: egui::PointerButton::Primary,
                                pressed: true,
                                modifiers: Default::default(),
                            },
                            egui::Event::PointerButton {
                                pos: at,
                                button: egui::PointerButton::Primary,
                                pressed: false,
                                modifiers: Default::default(),
                            },
                        ]
                    } else {
                        vec![egui::Event::PointerMoved(at)]
                    },
                    ..Default::default()
                },
                |ui| {
                    ui.set_width(200.0);
                    let resp = menu_row(
                        ui,
                        MenuRow::new(icon::TRASH, "Delete").enabled(false),
                        MENU_ROW_H,
                    );
                    hovered |= resp.hovered();
                    clicked |= resp.clicked();
                },
            );
            let _ = out;
        }
        assert!(
            hovered,
            "a dimmed row must be hoverable, or it cannot say why"
        );
        assert!(!clicked, "a dimmed row must not be clickable");
    }

    /// How many rows painted the hover ground (the only `hover()` rect a bare `menu_row` draws).
    fn grounds(out: &egui::FullOutput) -> usize {
        out.shapes
            .iter()
            .filter(|c| match &c.shape {
                egui::Shape::Rect(r) => r.fill == color::hover(),
                _ => false,
            })
            .count()
    }

    /// A checkable row with no glyph ticks its glyph column when on, and on or off
    /// sets its label in the one label column, so a menu of them stays aligned.
    ///
    /// flip: `bare` in `menu_row` ignoring `row.checked` → fails at "one column".
    #[test]
    fn a_checkable_row_without_a_glyph_keeps_the_label_column() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let out = ctx.run_ui(Default::default(), |ui| {
            ui.set_width(200.0);
            menu_row(ui, MenuRow::new("", "On").checked(true), MENU_ROW_H);
            menu_row(ui, MenuRow::new("", "Off").checked(false), MENU_ROW_H);
        });
        let left = |s: &str| {
            out.shapes.iter().find_map(|c| match &c.shape {
                egui::Shape::Text(t) if t.galley.text() == s => Some(t.pos.x),
                _ => None,
            })
        };
        let (on, off) = (left("On").expect("on"), left("Off").expect("off"));
        assert_eq!(on, off, "one column");
        assert_eq!(off, MENU_LABEL_X, "the label column");
        assert!(
            left(icon::CHECK).is_some(),
            "the tick shows on the checked row"
        );
    }

    /// A bare row's label and a row's note both keep `MENU_ROW_INSET` from the
    /// card's ends, the inset the width measures count. flip: `MENU_ROW_INSET`
    /// retuned to 10 with `menu_row` insetting a literal 8 → fails at "the inset".
    #[test]
    fn a_rows_ends_keep_the_menu_inset() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let mut rect = egui::Rect::NOTHING;
        let out = ctx.run_ui(Default::default(), |ui| {
            ui.set_width(200.0);
            rect = menu_row(ui, MenuRow::new("", "Bare").note("Tail"), MENU_ROW_H).rect;
        });
        let galley = |s: &str| {
            out.shapes.iter().find_map(|c| match &c.shape {
                egui::Shape::Text(t) if t.galley.text() == s => {
                    Some(egui::Rect::from_min_size(t.pos, t.galley.size()))
                }
                _ => None,
            })
        };
        let bare = galley("Bare").expect("the label");
        let tail = galley("Tail").expect("the note");
        assert_eq!(bare.left() - rect.left(), MENU_ROW_INSET, "the inset");
        assert!((rect.right() - tail.right() - MENU_ROW_INSET).abs() < 1e-3);
    }

    /// The chosen row of a dropdown is lit even when it is dimmed, so the menu
    /// shows a value now refused; its label takes the disabled ink.
    ///
    /// flip: `menu_row` lighting only an enabled row → fails at "lit".
    #[test]
    fn a_chosen_row_is_lit_when_dimmed() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let mut ground = None;
        let out = ctx.run_ui(Default::default(), |ui| {
            ui.set_width(200.0);
            ground = Some(ui.visuals().selection.bg_fill);
            let row = MenuRow::new("", "Link").selected(true).enabled(false);
            menu_row(ui, row, MENU_ROW_H);
        });
        let ground = ground.expect("drawn");
        assert!(
            out.shapes
                .iter()
                .any(|c| matches!(&c.shape, egui::Shape::Rect(r) if r.fill == ground)),
            "lit"
        );
        let ink = out.shapes.iter().find_map(|c| match &c.shape {
            egui::Shape::Text(t) if t.galley.text() == "Link" => {
                t.galley.job.sections.first().map(|s| s.format.color)
            }
            _ => None,
        });
        assert_eq!(ink, Some(theme::text::disabled()), "in the disabled ink");
    }

    /// A keyboard highlight paints exactly one ground even with the pointer resting on another row (`docs/context-menus.md` §8), a `submenu_row` included.
    ///
    /// flip: `row.highlight == Some(true) || resp.hovered()` in `menu_row`, or
    /// `submenu_row` ignoring `row.highlight` → the count is 2.
    #[test]
    fn a_keyboard_highlight_paints_one_ground_and_the_pointer_cannot_add_another() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let on_first = egui::pos2(60.0, MENU_ROW_H * 0.5);
        let labels = ["One", "Two", "Three"];
        let mut counts = Vec::new();
        // Four passes (interaction state is last frame's); only the last is measured.
        for keyboard in [false, true] {
            let mut last = 0;
            for _ in 0..4 {
                let out = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(300.0, 200.0),
                        )),
                        events: vec![egui::Event::PointerMoved(on_first)],
                        ..Default::default()
                    },
                    |ui| {
                        ui.set_width(200.0);
                        ui.spacing_mut().item_spacing.y = 0.0;
                        for (i, label) in labels.iter().enumerate() {
                            let mut style = MenuRow::new(icon::TRASH, label);
                            if keyboard {
                                style = style.highlight(i == 2);
                            }
                            // The pointer's row opens a list, as a context menu's can.
                            match i {
                                0 => submenu_row(ui, style, false),
                                _ => menu_row(ui, style, MENU_ROW_H),
                            };
                        }
                    },
                );
                last = grounds(&out);
            }
            counts.push(last);
        }
        assert_eq!(
            counts[0], 1,
            "the pointer has to be painting a ground for this test to be about anything"
        );
        assert_eq!(
            counts[1], 1,
            "the keyboard's highlight has to paint, and the pointer must not add a second"
        );
    }

    /// `menu_place` clamps after it rounds (at ppp 1.5 the limit 1251 rounds outward to 1251.333); an ordinary placement still snaps.
    ///
    /// `at` is outside the viewport on purpose: on screen, the clamp can never bite after a flip.
    ///
    /// flip: `snap(pos.clamp(…))` → the clamped assertion fails (1251.3334 against 1251.0).
    #[test]
    fn a_menu_is_clamped_after_it_is_rounded_and_not_before() {
        let ctx = ctx_at(1.5);
        let size = egui::vec2(137.0, 40.0);
        // Inside a frame: outside one, `content_rect()` is a 10,000pt fallback.
        let place = |at: egui::Pos2| {
            let mut out = egui::Pos2::ZERO;
            let _ = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1400.0, 900.0),
                    )),
                    ..Default::default()
                },
                |ui| out = menu_place(ui.ctx(), at, size),
            );
            out
        };
        let limit = 1400.0 - SCREEN_MARGIN - size.x;

        assert_ne!(
            (limit * 1.5).round() / 1.5,
            limit,
            "the fixture: 1251 must not be on the 1.5x pixel grid"
        );

        let placed = place(egui::pos2(1450.0, 100.0));
        assert_eq!(
            placed.x,
            limit,
            "the clamp is the last word: a rounded-then-clamped menu is on screen \
             for certain, where clamping and then rounding puts it {} past the \
             edge",
            (limit * 1.5).round() / 1.5 - limit
        );

        let crisp = place(egui::pos2(100.3, 100.3));
        assert_eq!(
            crisp.x,
            (100.3_f32 * 1.5).round() / 1.5,
            "away from an edge the rounding is the answer and nothing clamps"
        );
    }

    /// A submenu with no room below its row ends the screen margin short of the
    /// screen's bottom, its height still beside the row.
    /// flip: passing `row.top() - lift` to `menu_place` unclamped → fails at the
    /// bottom assertion (694 against 808).
    #[test]
    fn a_submenu_short_of_room_shifts_up_beside_its_row() {
        let ctx = ctx_at(1.0);
        let row = egui::Rect::from_min_size(egui::pos2(100.0, 700.0), egui::vec2(200.0, 24.0));
        let size = egui::vec2(180.0, 160.0);
        let mut at = egui::Pos2::ZERO;
        let _ = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1400.0, 820.0),
                )),
                ..Default::default()
            },
            |ui| at = flyout_place(ui.ctx(), row, size, 6.0),
        );
        assert_eq!(at.y + size.y, 820.0 - SCREEN_MARGIN);
        assert!(at.y <= row.top() && row.bottom() <= at.y + size.y);
    }
}

#[cfg(test)]
mod combo_chevron_tests {
    use super::*;

    /// Draws a closed `ComboBox`, with the app's icon or without, and returns its shapes.
    fn shapes(with_icon: bool) -> Vec<egui::epaint::Shape> {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let out = ctx.run_ui(Default::default(), |ui| {
            let combo = egui::ComboBox::from_id_salt("probe").selected_text("Value");
            let combo = if with_icon {
                combo.icon(combo_chevron)
            } else {
                combo
            };
            combo.show_ui(ui, |_| {});
        });
        out.shapes.into_iter().map(|c| c.shape).collect()
    }

    /// A closed dropdown paints one chevron glyph at `COMBO_CHEVRON_PT` in `combo_chevron_ink()`, and not egui's filled triangle.
    #[test]
    fn a_dropdown_closes_with_a_chevron_and_not_egui_s_triangle() {
        let painted = shapes(true);
        let caret: Vec<&egui::epaint::TextShape> = painted
            .iter()
            .filter_map(|s| match s {
                egui::epaint::Shape::Text(t) => Some(t),
                _ => None,
            })
            .filter(|t| t.galley.job.text.contains(icon::CARET_DOWN))
            .collect();
        assert_eq!(caret.len(), 1, "exactly one chevron on a closed dropdown");
        let format = &caret[0].galley.job.sections[0].format;
        assert_eq!(format.font_id.size, COMBO_CHEVRON_PT);
        assert_eq!(format.color, combo_chevron_ink());

        assert!(
            !painted.iter().any(is_triangle),
            "egui's own arrow is a 3-point convex polygon; none should be drawn"
        );
        assert!(
            shapes(false).iter().any(is_triangle),
            "…and without the icon it is, which is what this test is about"
        );
    }

    /// An open dropdown's list sits `DROPDOWN_GAP` off its field, below it near the
    /// top of the screen and above it near the bottom.
    /// flip: `menu_rows` without the layer translation → fails at "below".
    #[test]
    fn a_dropdown_list_opens_a_gap_off_its_field() {
        /// The field's rect and the list's on screen, with the field at `y`.
        fn open_at(y: f32) -> (egui::Rect, egui::Rect) {
            let ctx = crate::theme::test_context();
            theme::install(&ctx);
            let input = || egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, 600.0),
                )),
                ..Default::default()
            };
            let (mut field, mut layer) = (egui::Rect::NOTHING, None);
            for frame in 0..6 {
                let _ = ctx.run_ui(input(), |ui| {
                    ui.add_space(y);
                    let r = egui::ComboBox::from_id_salt("probe")
                        .selected_text("Value")
                        .show_ui(ui, |ui| {
                            menu_rows(ui);
                            for i in 0..8 {
                                ui.label(format!("Row {i}"));
                            }
                            layer = Some(ui.layer_id());
                        });
                    field = r.response.rect;
                    if frame == 0 {
                        egui::Popup::open_id(ui.ctx(), r.response.id.with("popup"));
                    }
                });
            }
            let layer = layer.expect("the list was shown");
            let rect = ctx
                .memory(|m| m.area_rect(layer.id))
                .expect("the list has an area");
            let to_global = ctx.layer_transform_to_global(layer).unwrap_or_default();
            (field, to_global * rect)
        }

        let (field, list) = open_at(40.0);
        assert_eq!(
            list.top() - field.bottom(),
            DROPDOWN_GAP,
            "below: {list:?} under {field:?}"
        );
        let (field, list) = open_at(560.0);
        assert_eq!(
            field.top() - list.bottom(),
            DROPDOWN_GAP,
            "above: {list:?} over {field:?}"
        );
    }

    /// A fitted dropdown's list that grew while it was shut opens whole, not cut
    /// to the height it painted at last time.
    /// flip: `fitted_combo_h` keyed by `salt` rather than `opening_salt` → fails at
    /// "whole".
    #[test]
    fn a_list_that_grew_while_shut_opens_whole() {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        // One frame with `rows` in the list, opening or closing it first; answers
        // the list's height while it is up.
        let run = |rows: usize, open: bool, close: bool| -> Option<f32> {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, 600.0),
                )),
                ..Default::default()
            };
            let mut layer = None;
            let _ = ctx.run_ui(input, |ui| {
                ui.add_space(40.0);
                let r = fitted_combo(ui, "probe", 160.0, "Value", "Value", |ui| {
                    menu_rows(ui);
                    for i in 0..rows {
                        let _ = menu_row(ui, MenuRow::new("", &format!("Row {i}")), MENU_ROW_H);
                    }
                    layer = Some(ui.layer_id());
                });
                if open {
                    egui::Popup::open_id(ui.ctx(), r.response.id.with("popup"));
                }
                if close {
                    egui::Popup::close_all(ui.ctx());
                }
            });
            layer.and_then(|l| ctx.memory(|m| m.area_rect(l.id)).map(|r| r.height()))
        };
        run(3, true, false);
        let mut short = None;
        for _ in 0..4 {
            short = run(3, false, false);
        }
        let short = short.expect("the short list is up");
        run(3, false, true);
        run(10, false, false);
        run(10, true, false);
        let mut tall = None;
        for _ in 0..4 {
            tall = run(10, false, false);
        }
        let tall = tall.expect("the tall list is up");
        assert!(
            short < 5.0 * MENU_ROW_H,
            "the fixture: three rows are short ({short})"
        );
        assert!(tall >= 10.0 * MENU_ROW_H, "whole: {tall} after {short}");
    }

    fn is_triangle(shape: &egui::epaint::Shape) -> bool {
        matches!(shape, egui::epaint::Shape::Path(p) if p.points.len() == 3 && p.fill != egui::Color32::TRANSPARENT)
    }
}

#[cfg(test)]
mod combo_height_tests {
    use super::*;

    /// The height a `ComboBox` paints with `interact_size.y` set to `y`, or the theme's own.
    fn painted(y: Option<f32>) -> f32 {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let mut out = 0.0;
        let _ = ctx.run_ui(Default::default(), |ui| {
            ui.scope(|ui| {
                if let Some(y) = y {
                    ui.spacing_mut().interact_size.y = y;
                    ui.spacing_mut().button_padding.y = 0.0;
                }
                out = egui::ComboBox::from_id_salt("probe")
                    .icon(combo_chevron)
                    .width(268.0)
                    .selected_text(glyph_and_text(icon::TEXT_AA, "Roboto"))
                    .show_ui(ui, |_| {})
                    .response
                    .rect
                    .height();
            });
        });
        out
    }

    /// A combo paints exactly `interact_size.y` (its border is inside its rect, so `FIELD_BORDER_H` is not subtracted); the theme default is 24.
    #[test]
    fn a_combos_height_is_its_interact_size_and_the_hairline_is_not_subtracted() {
        assert_eq!(painted(Some(28.0)), 28.0, "a 28px row asks for 28");
        assert_eq!(
            painted(Some(28.0 - FIELD_BORDER_H)),
            26.0,
            "subtracting the hairline is how the variant field came out 2px short"
        );
        assert_eq!(
            painted(None),
            24.0,
            "and saying nothing is how the family field came out 4px short"
        );
    }

    /// An open dropdown shows twelve rows whole, the last one included, and
    /// scrolls only a thirteenth.
    /// flip: `DROPDOWN_MAX_H` without its row gaps → fails at "twelve rows".
    #[test]
    fn a_dropdown_list_shows_twelve_rows_before_it_scrolls() {
        // The lowest row's bottom against the list's clip, after a few frames.
        let open = |rows: usize| {
            let ctx = crate::theme::test_context();
            theme::install(&ctx);
            let input = || egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, 900.0),
                )),
                ..Default::default()
            };
            let mut last = (egui::Rect::NOTHING, egui::Rect::NOTHING);
            for frame in 0..6 {
                let _ = ctx.run_ui(input(), |ui| {
                    let r = egui::ComboBox::from_id_salt("probe")
                        .selected_text("Value")
                        .show_ui(ui, |ui| {
                            menu_rows(ui);
                            for i in 0..rows {
                                let row = ui.selectable_label(false, format!("Row {i}"));
                                last = (row.rect, ui.clip_rect());
                            }
                        });
                    if frame == 0 {
                        egui::Popup::open_id(ui.ctx(), r.response.id.with("popup"));
                    }
                });
            }
            last
        };
        let (row, clip) = open(12);
        assert!(clip.contains_rect(row), "twelve rows: {row:?} in {clip:?}");
        let (row, clip) = open(13);
        assert!(!clip.contains_rect(row), "a thirteenth scrolls");
    }
}

/// The type family row's warning state (`glyph_and_text_tinted`).
#[cfg(test)]
mod family_row_chrome_tests {
    use super::*;

    /// A `warn()`-tinted glyph survives into the galley a `ComboBox` paints, while the label stays full-strength `text()`.
    #[test]
    fn a_warn_tinted_combo_glyph_reaches_the_painted_galley() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(400.0, 200.0),
                )),
                ..Default::default()
            },
            |ui| {
                egui::ComboBox::from_id_salt("probe")
                    .selected_text(glyph_and_text_tinted(
                        icon::TEXT_AA,
                        "Nonesuch",
                        theme::color::warn(),
                    ))
                    .show_ui(ui, |_| {});
            },
        );
        // A galley mesh's vertex colour is the ink colour.
        let mut colours = Vec::new();
        for clipped in &out.shapes {
            if let egui::Shape::Text(t) = &clipped.shape {
                for row in &t.galley.rows {
                    colours.extend(row.row.visuals.mesh.vertices.iter().map(|v| v.color));
                }
            }
        }
        colours.sort_by_key(|c| c.to_array());
        colours.dedup();
        assert!(
            colours.contains(&theme::color::warn()),
            "the warning colour never reached the galley: {colours:?}"
        );
        assert!(
            colours.contains(&color::text()),
            "and the label must stay full strength beside it: {colours:?}"
        );
    }
}

#[cfg(test)]
mod face_swatch_tests {
    //! A dropdown face's swatch stands where its glyph would.

    use super::*;

    /// The face's first glyph, drawn: its left edge and advance in screen space,
    /// and the combo's rect.
    fn glyph_of(ctx: &egui::Context) -> (f32, f32, egui::Rect, f32) {
        let mut face = egui::Rect::NOTHING;
        let mut pad = 0.0;
        let out = ctx.run_ui(Default::default(), |ui| {
            combo_height(ui);
            pad = ui.spacing().button_padding.x;
            face = egui::ComboBox::from_id_salt("face")
                .icon(combo_chevron)
                .width(200.0)
                .selected_text(glyph_and_text(icon::IMAGE, "Photo"))
                .show_ui(ui, |_| {})
                .response
                .rect;
        });
        let glyph = out
            .shapes
            .iter()
            .find_map(|c| match &c.shape {
                egui::Shape::Text(t) if t.galley.text().starts_with(icon::IMAGE) => {
                    let g = t.galley.rows.first()?.glyphs.first()?;
                    Some((t.pos.x + g.pos.x, g.advance_width))
                }
                _ => None,
            })
            .expect("the face's text");
        (glyph.0, glyph.1, face, pad)
    }

    /// The place `face_swatch` paints at (the face's left plus the button
    /// padding) is where a drawn face's glyph starts, and the swatch fits inside
    /// the glyph's advance, so the text after it keeps the gap every glyph-led
    /// face has. It pins that formula against egui's face layout; it does not
    /// call `face_swatch`.
    #[test]
    fn the_swatch_stands_on_the_glyph() {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let _ = glyph_of(&ctx);
        let (x, advance, face, pad) = glyph_of(&ctx);
        let left = face.left() + pad;
        assert!((left - x).abs() <= 1.0, "on the glyph: {left} vs {x}");
        assert!(FACE_SWATCH <= advance + 1.0, "{FACE_SWATCH} in {advance}");
    }
}

#[cfg(test)]
mod hairline_weight_tests {
    //! A menu separator's rule keeps its weight as the display scale rises.

    use super::*;

    /// The height `menu_sep` paints, in points, at `ppp`.
    fn painted_rule(ppp: f32) -> f32 {
        painted_by(ppp, menu_sep)
    }

    /// The height of the rule `draw` paints, in points, at `ppp`.
    fn painted_by(ppp: f32, draw: fn(&mut egui::Ui)) -> f32 {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        ctx.set_pixels_per_point(ppp);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let out = ctx.run_ui(Default::default(), |ui| {
            ui.set_max_width(200.0);
            ui.spacing_mut().item_spacing.y = 6.0;
            draw(ui);
        });
        out.shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Rect(r) if r.rect.height() < MENU_SEP_H => Some(r.rect.height()),
                _ => None,
            })
            .fold(0.0_f32, f32::max)
    }

    /// A separator is a nominal 1pt rule snapped to `round(ppp).max(1.0)` whole device pixels, matching `MENU_BORDER`'s weight.
    ///
    /// flip: restoring `1.0 / ppp` → fails the third assertion; a bare `1.0` → fails the first (not a whole number of device pixels).
    #[test]
    fn a_menu_separator_holds_its_weight_as_the_display_scale_rises() {
        for ppp in [1.0_f32, 1.5, 2.0, 3.0] {
            let painted = painted_rule(ppp);
            let device = painted * ppp;
            assert!(
                (device - device.round()).abs() < 1e-3,
                "at ppp {ppp} the rule paints {painted}pt = {device} device pixels, \
                 which is not a whole number — the snapping is what keeps it from \
                 reading as a colour change"
            );
            assert!(
                device >= 1.0,
                "at ppp {ppp} the rule paints {device} device pixels — a hairline \
                 thinner than one pixel is a hairline the display cannot draw"
            );
            // Exact, not a half-pixel tolerance: at ppp 1.5, 0.667 and 1.333 are equally far from 1pt.
            let want = (1.0_f32 * ppp).round().max(1.0);
            assert!(
                (device - want).abs() < 1e-3,
                "at ppp {ppp} the rule paints {painted}pt = {device} device pixels \
                 where a nominal 1pt snaps to {want} — off by this much it no \
                 longer matches MENU_BORDER 5pt away in the same card"
            );
        }
    }

    /// A dropdown's group rule weighs what a menu's separator does at every
    /// scale. flip: `popup_rule` filling its 1pt band → fails at ppp 1.25.
    #[test]
    fn a_popup_rule_weighs_a_menu_separator() {
        for ppp in [1.0_f32, 1.25, 1.5, 2.0] {
            let (popup, sep) = (painted_by(ppp, popup_rule), painted_rule(ppp));
            assert!(
                (popup - sep).abs() < 1e-4,
                "at ppp {ppp}: {popup} against {sep}"
            );
        }
    }

    /// The rule fits inside the `MENU_SEP_H` that `menu::height` reserves, at every scale.
    #[test]
    fn the_rule_still_fits_the_height_the_menu_reserved_for_it() {
        for ppp in [1.0_f32, 1.5, 2.0, 3.0] {
            let painted = painted_rule(ppp);
            assert!(
                painted < MENU_SEP_H,
                "at ppp {ppp} the rule is {painted}pt inside an allocation of \
                 {MENU_SEP_H}pt — a rule that outgrew its own air would move every \
                 menu that has one"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A dropdown whose choice is too long for it keeps its width in a row with
    /// room to spare, its face cut to fit.
    /// flip: `fitted_combo` without `.truncate()` → fails at "kept its width".
    #[test]
    fn a_fitted_combo_keeps_its_width_whatever_its_choice_is_called() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let long = "When the checkout total changes after a coupon";
        let mut rect = None;
        let _ = ctx.run_ui(Default::default(), |ui| {
            ui.horizontal(|ui| {
                let r = fitted_combo(ui, "fit", 120.0, combo_text(long), long, |_| ());
                rect = Some(r.response.rect);
            });
        });
        let rect = rect.expect("drawn");
        assert!(
            (rect.width() - 120.0).abs() < 0.5,
            "kept its width: {rect:?}"
        );
    }

    /// A press on the centre of a menu head, where the glyphs are painted, clicks it.
    #[test]
    fn a_menu_head_is_clicked_on_its_own_glyph() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut rect = egui::Rect::NOTHING;
        let _ = ctx.run_ui(Default::default(), |ui| {
            rect = menu_head(
                ui,
                crate::theme::icon_text(icon::EYE, 16.0, theme::text::muted()),
                1.0,
                false,
            )
            .rect;
        });
        assert!(rect.is_positive(), "the head allocated nothing");
        assert_eq!(rect.height(), HEAD_H);

        let centre = rect.center();
        let press = |pressed| egui::Event::PointerButton {
            pos: centre,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let raw = egui::RawInput {
            events: vec![egui::Event::PointerMoved(centre), press(true), press(false)],
            ..Default::default()
        };
        let mut clicked = false;
        let _ = ctx.run_ui(raw, |ui| {
            clicked = menu_head(
                ui,
                crate::theme::icon_text(icon::EYE, 16.0, theme::text::muted()),
                1.0,
                false,
            )
            .clicked();
        });
        assert!(clicked, "a press on the glyph did not reach the head");
    }

    /// A menu head hovered or `open` paints the `hover()` ground and mark and caret in `text()`; at rest it paints neither.
    ///
    /// flip: ignoring `open` → fails "an open head stays lit with the pointer away".
    #[test]
    fn a_menu_head_lights_under_the_pointer_like_an_icon_button() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let head = |ui: &mut egui::Ui, open: bool| {
            menu_head(
                ui,
                crate::theme::icon_text(icon::EYE, 16.0, theme::text::muted()),
                5.0,
                open,
            )
        };
        // Answers (rect, ground fills, text runs in `text()`, text runs) for one frame.
        let frame = |ctx: &egui::Context, raw: egui::RawInput, open: bool| {
            let mut rect = egui::Rect::NOTHING;
            let out = ctx.run_ui(raw, |ui| rect = head(ui, open).rect);
            let (mut grounds, mut lit, mut texts) = (0, 0, 0);
            for cs in &out.shapes {
                match &cs.shape {
                    egui::Shape::Rect(r) if r.fill == theme::color::hover() => grounds += 1,
                    egui::Shape::Text(t) => {
                        texts += 1;
                        if t.override_text_color == Some(color::text()) {
                            lit += 1;
                        }
                    }
                    _ => {}
                }
            }
            (rect, grounds, lit, texts)
        };

        let (rect, grounds, lit, texts) = frame(&ctx, Default::default(), false);
        assert_eq!(texts, 2, "the fixture draws a mark and a caret");
        assert_eq!((grounds, lit), (0, 0), "a head at rest lights nothing");

        let (_, grounds, lit, _) = frame(&ctx, Default::default(), true);
        assert_eq!(
            (grounds, lit),
            (1, 2),
            "an open head stays lit with the pointer away"
        );

        // One frame for the hover to register, one to read it back.
        let over = egui::RawInput {
            events: vec![egui::Event::PointerMoved(rect.center())],
            ..Default::default()
        };
        let _ = frame(&ctx, over, false);
        let (_, grounds, lit, _) = frame(&ctx, Default::default(), false);
        assert_eq!(grounds, 1, "a hovered head paints the HOVER ground");
        assert_eq!(lit, 2, "and draws its mark and its caret in TEXT");

        let away = egui::RawInput {
            events: vec![egui::Event::PointerGone],
            ..Default::default()
        };
        let _ = frame(&ctx, away, false);
        let (_, grounds, lit, _) = frame(&ctx, Default::default(), false);
        assert_eq!((grounds, lit), (0, 0), "closed and left, it goes dark");
    }

    /// A menu head's width grows by exactly the `gap` it is asked for.
    #[test]
    fn a_menu_heads_width_is_its_two_glyphs_and_the_gap() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});

        let measure = |gap: f32| {
            let mut w = 0.0;
            let _ = ctx.run_ui(Default::default(), |ui| {
                w = menu_head(
                    ui,
                    crate::theme::icon_text(icon::EYE, 16.0, theme::text::muted()),
                    gap,
                    false,
                )
                .rect
                .width();
            });
            w
        };
        assert!((measure(5.0) - measure(1.0) - 4.0).abs() < 1e-3);
    }

    /// A head's trailing pad (`HEAD_PAD`) is the inset an icon button gives its glyph.
    #[test]
    fn a_head_and_an_icon_button_inset_their_glyphs_alike() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});

        /// The glyph size the top bar's marks and its undo/redo squares share.
        const GLYPH: f32 = 16.0;
        let out = ctx.run_ui(Default::default(), |ui| {
            ui.horizontal(|ui| {
                icon_button(ui, icon::ARROW_U_UP_LEFT, HEAD_H, GLYPH, false, true);
                menu_head(
                    ui,
                    crate::theme::icon_text(icon::EYE, GLYPH, theme::text::muted()),
                    5.0,
                    false,
                );
            });
        });

        let inks: Vec<egui::Rect> = out
            .shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Text(t) => Some(t.visual_bounding_rect()),
                _ => None,
            })
            .collect();
        assert!(inks.len() >= 2, "expected two marks, got {inks:?}");

        let button_inset = (HEAD_H - GLYPH) / 2.0;
        assert!(
            (button_inset - HEAD_PAD).abs() < 1e-3,
            "a {HEAD_H}pt button around a {GLYPH}pt glyph insets it \
             {button_inset}, but a head pads by {HEAD_PAD}"
        );
    }
}

#[cfg(test)]
mod menu_row_tests {
    use crate::ui::{MENU_ROW_H, MenuRow, menu_row};

    /// A dimmed row's response stays enabled, which is why its reason hangs on
    /// `on_hover_text`: egui shows `on_disabled_hover_text` only on a disabled one.
    /// flip: `menu_row` disabling its `Ui` for a dimmed row → fails at "enabled".
    #[test]
    fn a_dimmed_rows_response_stays_enabled() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |ui| {
            let resp = menu_row(ui, MenuRow::new("", "Dimmed").enabled(false), MENU_ROW_H);
            assert!(resp.enabled(), "enabled");
            assert!(!resp.sense.senses_click(), "and its click is taken");
        });
    }

    fn rs_files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                rs_files(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push(p);
            }
        }
    }

    /// No menu row hangs its reason with `on_disabled_hover_text`, which never
    /// shows on its enabled response: a `on_disabled_hover_text` with a
    /// `MenuRow` or a `menu_row(` call in the code before it (a row built by a
    /// closure further up), and no `disable_unless` or `add_enabled` there, is
    /// refused.
    /// Windowed, as `cargo fmt` wraps; a `//` comment is skipped.
    /// flip: the variant *State* flyout's reason back on
    /// `on_disabled_hover_text` → fails with that line.
    #[test]
    fn no_menu_row_hangs_its_reason_where_it_never_shows() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        rs_files(&root, &mut files);
        assert!(files.len() > 100, "the sweep found {} files", files.len());
        // The call is spelled in pieces, so this file's own text is no hit.
        let call = ["on_disabled", "_hover_text("].concat();
        let mut hits = Vec::new();
        for path in &files {
            let Ok(src) = std::fs::read_to_string(path) else {
                continue;
            };
            let code: String = src
                .lines()
                .map(|l| match l.find("//") {
                    Some(i) => format!("{}{}", &l[..i], " ".repeat(l.len() - i)),
                    None => l.to_string(),
                })
                .collect::<Vec<_>>()
                .join("\n");
            for (at, _) in code.match_indices(&call) {
                let mut from = at.saturating_sub(1500);
                while !code.is_char_boundary(from) {
                    from -= 1;
                }
                let window = &code[from..at];
                let row = window.contains("MenuRow") || window.contains("menu_row(");
                // A gate anywhere in the window may be what the reason hangs on: a
                // combo disabled round its menu's rows.
                let gate = window.contains("disable_unless") || window.contains("add_enabled");
                if row && !gate {
                    let line = code[..at].matches('\n').count() + 1;
                    hits.push(format!("{}:{line}", path.display()));
                }
            }
        }
        assert!(
            hits.is_empty(),
            "a dimmed menu row's reason never shows: {hits:#?}"
        );
    }
}
