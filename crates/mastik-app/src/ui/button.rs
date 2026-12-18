//! The app's buttons: icon buttons, field buttons, label buttons, the split button
//! and the action button.

use super::*;

/// What a ground-less [`icon_button`] is for, which fixes its box and glyph so a
/// caller never picks two numbers. A button in a card's body is a
/// [`field_button`] instead.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum IconButton {
    /// A small act on a row, a field's end or a popover head: the
    /// [`close_button`]'s 18 box and 13 glyph.
    RowAct,
    /// A card or section head's action: [`HEAD_ACTION_W`] and
    /// [`HEAD_ACTION_GLYPH_PT`].
    Head,
    /// The canvas bars over the page (compare, contrast, find, vision): a
    /// [`TOOLBAR_H`] box and a 13 glyph.
    Toolbar,
    /// The editor's and the library's top bars and the timeline's play bar: a
    /// 26 box and a 16 glyph.
    Bar,
    /// The tool rail and the path bar's mode buttons: a 30 box and a 20 glyph.
    Rail,
}

impl IconButton {
    /// The square box the button paints and senses.
    pub const fn box_size(self) -> f32 {
        match self {
            Self::RowAct => CLOSE_BUTTON_W,
            Self::Head => HEAD_ACTION_W,
            Self::Toolbar => TOOLBAR_H,
            Self::Bar => 26.0,
            Self::Rail => 30.0,
        }
    }

    /// The glyph's size inside [`Self::box_size`].
    pub const fn glyph_pt(self) -> f32 {
        match self {
            Self::RowAct | Self::Toolbar => CLOSE_GLYPH_PT,
            Self::Head => HEAD_ACTION_GLYPH_PT,
            Self::Bar => 16.0,
            Self::Rail => 20.0,
        }
    }
}

/// An [`icon_button`] at `role`'s box and glyph.
pub fn icon_button_as(
    ui: &mut egui::Ui,
    glyph: &str,
    role: IconButton,
    active: bool,
    enabled: bool,
) -> egui::Response {
    icon_button(ui, glyph, role.box_size(), role.glyph_pt(), active, enabled)
}

/// A small act on a row, tipped `tip`: an [`IconButton::RowAct`].
pub fn row_act(ui: &mut egui::Ui, glyph: &str, tip: &str) -> egui::Response {
    icon_button_as(ui, glyph, IconButton::RowAct, false, true).on_hover_text(tip)
}

/// A flat icon button at a box and glyph of the caller's own, for a button no
/// [`IconButton`] role fits. Callers still passing their own numbers where a
/// role would serve are open migration onto [`icon_button_as`]. Paints its own ground so it can be
/// transparent at rest, tinted on hover, and accent-filled when `active`.
/// `enabled: false` dims the glyph and suppresses hover feedback, and leaves the
/// response enabled, as [`FieldButton::Disabled`] does.
pub fn icon_button(
    ui: &mut egui::Ui,
    glyph: &str,
    box_size: f32,
    glyph_size: f32,
    active: bool,
    enabled: bool,
) -> egui::Response {
    icon_button_sized(
        ui,
        glyph,
        egui::vec2(box_size, box_size),
        glyph_size,
        active,
        enabled,
    )
}

/// [`icon_button`] on a box that need not be square (the Align row's are 24×22).
pub fn icon_button_sized(
    ui: &mut egui::Ui,
    glyph: &str,
    box_size: egui::Vec2,
    glyph_size: f32,
    active: bool,
    enabled: bool,
) -> egui::Response {
    icon_button_padded(
        ui,
        glyph,
        box_size,
        glyph_size,
        active,
        enabled,
        egui::Margin::ZERO,
    )
}

/// [`icon_button_sized`] whose hit target is `pad` larger than the box it paints,
/// on each side (see [`HEAD_ACTION_PAD`]).
///
/// One widget, not two: a clickable square inside a larger clickable one wins the
/// hit test wherever it lies, so the box senses nothing and the padded rect does.
pub fn icon_button_padded(
    ui: &mut egui::Ui,
    glyph: &str,
    box_size: egui::Vec2,
    glyph_size: f32,
    active: bool,
    enabled: bool,
    pad: egui::Margin,
) -> egui::Response {
    icon_button_face(ui, glyph, box_size, glyph_size, active, false, enabled, pad)
}

/// [`icon_button_sized`] whose glyph wears the accent with no ground of its own: a
/// button whose act a mode of its card has changed, as the Align card's centre
/// buttons while its visual-centre toggle is on. Not *On*: the button is not
/// latched, its card is.
pub fn icon_button_lit(
    ui: &mut egui::Ui,
    glyph: &str,
    box_size: egui::Vec2,
    glyph_size: f32,
    enabled: bool,
) -> egui::Response {
    icon_button_face(
        ui,
        glyph,
        box_size,
        glyph_size,
        false,
        true,
        enabled,
        egui::Margin::ZERO,
    )
}

/// The one painter behind [`icon_button_padded`] and [`icon_button_lit`].
#[allow(clippy::too_many_arguments)]
fn icon_button_face(
    ui: &mut egui::Ui,
    glyph: &str,
    box_size: egui::Vec2,
    glyph_size: f32,
    active: bool,
    lit: bool,
    enabled: bool,
    pad: egui::Margin,
) -> egui::Response {
    let sense = if pad == egui::Margin::ZERO {
        egui::Sense::click()
    } else {
        egui::Sense::empty()
    };
    let (rect, mut resp) = ui.allocate_exact_size(box_size, sense);
    if pad != egui::Margin::ZERO {
        resp = ui.interact(rect + pad, resp.id.with("padded"), egui::Sense::click());
    }
    let hovered = enabled && resp.hovered();
    let resting = resting_ink(ui, enabled);
    let p = ui.painter();
    let fg = if active {
        color::accent_100()
    } else if lit && enabled {
        match hovered {
            true => color::accent_200(),
            false => color::accent_300(),
        }
    } else if hovered {
        color::text()
    } else {
        resting
    };
    icon_button_ground(p, rect, active, hovered);
    p.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        glyph,
        theme::icon_font(glyph_size),
        fg,
    );
    resp
}

/// The icon buttons' ground: the accent fill and ring while `active`, the
/// hover ground while hovered, nothing at rest.
pub(super) fn icon_button_ground(p: &egui::Painter, rect: egui::Rect, active: bool, hovered: bool) {
    let r5 = egui::CornerRadius::same(BUTTON_R);
    if active {
        p.rect_filled(rect, r5, color::accent_800());
        p.rect_stroke(
            rect,
            r5,
            egui::Stroke::new(1.0, color::accent()),
            egui::StrokeKind::Inside,
        );
    } else if hovered {
        p.rect_filled(rect, r5, theme::color::hover());
    }
}

/// The air either side of an [`icon_count_button`]'s run. An icon button
/// centres one glyph in its square; a run of glyphs and counts has no square,
/// so it takes this much on each side.
pub const COUNT_BUTTON_PAD_X: f32 = 6.0;

/// An icon button that shows each of `items`' glyphs with its count after it
/// (`⚠ 2  ⚠ 1`), [`CONTROL_H`] tall: the glyphs at `glyph_pt` in their own
/// inks, the counts in the caption size, on [`icon_button`]'s hover ground, the
/// counts brightening on hover as an icon button's glyph does. `enabled: false`
/// dims the counts and drops the hover.
pub fn icon_count_button(
    ui: &mut egui::Ui,
    items: &[(&str, egui::Color32, usize)],
    glyph_pt: f32,
    enabled: bool,
) -> egui::Response {
    let glyph = theme::icon_font(glyph_pt);
    let num = egui::FontId::proportional(CAPTION_PT);
    let job = |count_ink: egui::Color32| {
        let mut job = egui::text::LayoutJob::default();
        for (i, (g, ink, n)) in items.iter().enumerate() {
            if i > 0 {
                job.append("  ", 0.0, egui::TextFormat::simple(num.clone(), count_ink));
            }
            job.append(g, 0.0, egui::TextFormat::simple(glyph.clone(), *ink));
            let count = format!(" {n}");
            job.append(
                &count,
                0.0,
                egui::TextFormat::simple(num.clone(), count_ink),
            );
        }
        job
    };
    let resting = resting_ink(ui, enabled);
    let width = ui.fonts_mut(|f| f.layout_job(job(resting))).size().x;
    let (rect, resp) = ui.allocate_exact_size(
        egui::vec2(width + 2.0 * COUNT_BUTTON_PAD_X, CONTROL_H),
        egui::Sense::click(),
    );
    let hovered = enabled && resp.hovered();
    let ink = if hovered { color::text() } else { resting };
    let g = ui.fonts_mut(|f| f.layout_job(job(ink)));
    let p = ui.painter();
    icon_button_ground(p, rect, false, hovered);
    let at = egui::pos2(
        rect.left() + COUNT_BUTTON_PAD_X,
        rect.center().y - g.size().y / 2.0,
    );
    p.galley(at, g, ink);
    resp
}

/// What a [`field_button`] is saying about itself.
///
/// Three visual states rather than two `bool`s: [`FieldButton::Set`] is off while
/// holding a value, which `(active, enabled)` cannot express.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum FieldButton {
    /// Off: the field ground and a muted glyph.
    #[default]
    Off,
    /// On — the accent wash and an accent border, for a toggle whose extra fields
    /// are showing; lighter than [`icon_button`]'s pressed state.
    On,
    /// Off, but not at its default: the ordinary ground and glyph with the on
    /// border, so a control can collapse without discarding its value (the stroke
    /// panel's sides selector).
    Set,
    /// Nothing to do: a dimmed glyph and no hover feedback. Only the paint: the
    /// response stays enabled, so callers must still ignore the click, and tip the
    /// reason with `on_hover_text` (egui never shows `on_disabled_hover_text` on an
    /// enabled response).
    Disabled,
    /// [`FieldButton::On`] in red, on [`theme::color`]'s danger ramp: the
    /// confirming button of a card that destroys something. Quieter than
    /// [`FieldButton::Primary`], so a destructive confirm is never the loudest.
    Danger,
    /// A surface's one main action (a dialog's confirm, *New file*, *Publish*):
    /// the solid accent and [`theme::color::accent_ink`]. An action, where
    /// [`FieldButton::On`] is a state, so the two look different.
    Primary,
}

impl FieldButton {
    /// [`FieldButton::On`] or [`FieldButton::Off`] — the plain toggle case.
    pub fn on_if(on: bool) -> Self {
        if on { Self::On } else { Self::Off }
    }

    /// [`FieldButton::Off`] or [`FieldButton::Disabled`] — an action that is
    /// sometimes unavailable.
    pub fn enabled_if(enabled: bool) -> Self {
        if enabled { Self::Off } else { Self::Disabled }
    }

    /// Whether a click on it means anything.
    pub fn is_enabled(self) -> bool {
        self != Self::Disabled
    }
}

/// The corner every [`button_face`] is rounded to, and every overlay painted on
/// one has to match.
pub const BUTTON_R: u8 = 5;

/// A square button that sits *in* a field row rather than floating on the card:
/// the recessed ground and hairline of [`field_frame`], sized to match the value
/// fields beside it (the flip and per-corner buttons, 28×28). The glyph's size is
/// the box's [`Scale`]'s, never the caller's.
pub fn field_button(
    ui: &mut egui::Ui,
    glyph: &str,
    box_size: f32,
    state: FieldButton,
) -> egui::Response {
    field_button_sized(ui, glyph, egui::vec2(box_size, box_size), state)
}

/// The ↺ at the end of a row that puts its value back: a `h`-square
/// [`field_button`], always shown and dimmed when there is nothing to put back
/// (an empty slot would read as the row stopping short), tipped `live` or
/// `dead` to match. True only on a live press.
pub fn reset_button(ui: &mut egui::Ui, h: f32, set: bool, (live, dead): (&str, &str)) -> bool {
    field_button(
        ui,
        icon::ARROW_COUNTER_CLOCKWISE,
        h,
        FieldButton::enabled_if(set),
    )
    .on_hover_text(if set { live } else { dead })
    .clicked()
        && set
}

/// The ↺ glyph that shows under the pointer beside a marked label or an
/// override's slot, to reset it: smaller than a [`reset_button`]'s, since it
/// sits in a label's line rather than a control's box.
pub const RESET_GLYPH_PT: f32 = 12.0;

/// [`field_button`] on a box that need not be square — the Transform panel's row
/// of four buttons splits the card evenly between them.
pub fn field_button_sized(
    ui: &mut egui::Ui,
    glyph: &str,
    box_size: egui::Vec2,
    state: FieldButton,
) -> egui::Response {
    let (rect, resp, fg) = button_face(ui, box_size, state);
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        glyph,
        theme::icon_font(Scale::of(box_size.y).glyph_pt()),
        fg,
    );
    resp
}

/// [`field_button_sized`] with an override mark ([`FieldMark`]); the second return
/// value is whether the mark's reset was clicked, in which case the button's own
/// click is not the caller's to act on. [`segmented_marked`]'s lit cell for a
/// toggle: a click on a marked toggle is the reset; a second click toggles.
pub fn field_button_marked(
    ui: &mut egui::Ui,
    glyph: &str,
    box_size: egui::Vec2,
    state: FieldButton,
    mark: Option<FieldMark<'_>>,
) -> (egui::Response, bool) {
    let glyph_size = Scale::of(box_size.y).glyph_pt();
    field_button_drawn(ui, box_size, state, mark, |p, rect, fg| {
        p.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            glyph,
            theme::icon_font(glyph_size),
            fg,
        );
    })
}

/// [`field_button_marked`] whose face is a picture `paint` draws in the button's
/// ink rather than a glyph from the icon font — a toggle whose picture turns with
/// what it describes (the Container card's *Stretch* and *Baseline*).
pub fn field_button_drawn(
    ui: &mut egui::Ui,
    box_size: egui::Vec2,
    state: FieldButton,
    mark: Option<FieldMark<'_>>,
    paint: impl FnOnce(&egui::Painter, egui::Rect, egui::Color32),
) -> (egui::Response, bool) {
    let glyph_size = Scale::of(box_size.y).glyph_pt();
    let (rect, resp, fg) = button_face(ui, box_size, state);
    let Some(m) = mark else {
        paint(ui.painter(), rect, fg);
        return (resp, false);
    };
    if resp.hovered() {
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            icon::ARROW_COUNTER_CLOCKWISE,
            theme::icon_font(glyph_size),
            fg,
        );
    } else {
        paint(ui.painter(), rect, fg);
        override_dot(ui.painter(), rect.right_top() + egui::vec2(-4.0, 4.0));
    }
    let resp = resp.on_hover_text(m.tip);
    let reset = resp.clicked() || mark_menu(&resp);
    (resp, reset)
}

/// [`field_button_sized`] with a **word** in it instead of a glyph, for an act
/// no glyph names: *Apply*, *Undo*, *Merge*. Words too long for the box are cut
/// with an ellipsis, [`FIELD_PAD_X`] in from each side, and the whole is the
/// tooltip: an assistant's reply options are the agent's text.
pub fn label_button(
    ui: &mut egui::Ui,
    text: &str,
    box_size: egui::Vec2,
    state: FieldButton,
) -> egui::Response {
    let (rect, resp, fg) = button_face(ui, box_size, state);
    let p = ui.painter();
    let (galley, cut) = cut_line(
        p,
        text,
        egui::FontId::proportional(Scale::of(box_size.y).text_pt()),
        fg,
        rect.width() - FIELD_PAD_X * 2.0,
    );
    p.galley(rect.center() - galley.size() / 2.0, galley, fg);
    say_whole_if_cut(resp, cut, text)
}

/// [`label_button`] with a `note` after its word, in [`SMALL_PT`] mono and
/// [`theme::text::faint()`] — never the accent — sized by
/// [`label_button_noted_w`]: a set's value chip naming the state it is tied to.
pub fn label_button_noted(
    ui: &mut egui::Ui,
    text: &str,
    note: &str,
    state: FieldButton,
) -> egui::Response {
    let w = label_button_noted_w(ui.ctx(), text, note);
    let (rect, resp, fg) = button_face(ui, egui::vec2(w, CONTROL_H), state);
    let p = ui.painter();
    let word = p.text(
        egui::pos2(rect.left() + FIELD_PAD_X, rect.center().y),
        egui::Align2::LEFT_CENTER,
        text,
        egui::FontId::proportional(CONTROL_PT),
        fg,
    );
    p.text(
        egui::pos2(word.right() + NOTE_GAP, rect.center().y),
        egui::Align2::LEFT_CENTER,
        note,
        egui::FontId::monospace(SMALL_PT),
        theme::text::faint(),
    );
    resp
}

/// The air between a [`label_button_noted`]'s word and its note.
const NOTE_GAP: f32 = 5.0;

/// The width a [`label_button_noted`] takes: its word, the gap, its note, and
/// [`FIELD_PAD_X`] each side; a plain [`label_button`]'s with no note.
pub fn label_button_noted_w(ctx: &egui::Context, text: &str, note: &str) -> f32 {
    let w = |s: &str, font: egui::FontId| {
        ctx.fonts_mut(|f| {
            f.layout_no_wrap(s.to_owned(), font, egui::Color32::PLACEHOLDER)
                .size()
                .x
        })
    };
    let note_w = match note.is_empty() {
        true => 0.0,
        false => NOTE_GAP + w(note, egui::FontId::monospace(SMALL_PT)),
    };
    (w(text, egui::FontId::proportional(CONTROL_PT)) + note_w + FIELD_PAD_X * 2.0).ceil()
}

/// The ink a resting control's content takes: [`theme::text::muted()`] while it can
/// be used, [`theme::text::disabled()`] when it cannot. `enabled` is ignored under an
/// already-disabled `Ui` ([`disable_unless`]): faded `muted()` is `text::disabled()`.
fn resting_ink(ui: &egui::Ui, enabled: bool) -> egui::Color32 {
    match enabled || !ui.is_enabled() {
        true => theme::text::muted(),
        false => theme::text::disabled(),
    }
}

/// A top bar's pill (a changed linked file, kit updates, private mode): `glyph`
/// and `text` at [`Scale::Toolbar`] on a [`button_face`] of [`TOOLBAR_H`],
/// lit in `state`, as wide as its words.
pub fn toolbar_pill(
    ui: &mut egui::Ui,
    glyph: &str,
    text: &str,
    state: FieldButton,
) -> egui::Response {
    /// The inset at either end.
    const PAD: f32 = 9.0;
    /// Between the glyph and the words.
    const GAP: f32 = 6.0;
    let scale = Scale::Toolbar;
    let glyph_pt = scale.glyph_pt();
    let font = egui::FontId::proportional(scale.text_pt());
    let text_w = ui
        .ctx()
        .fonts_mut(|f| f.layout_no_wrap(text.to_string(), font.clone(), theme::color::text()))
        .size()
        .x;
    let w = PAD + glyph_pt + GAP + text_w + PAD;
    let (rect, resp, fg) = button_face(ui, egui::vec2(w, TOOLBAR_H), state);
    let p = ui.painter();
    let y = rect.center().y;
    p.text(
        egui::pos2(rect.left() + PAD, y),
        egui::Align2::LEFT_CENTER,
        glyph,
        theme::icon_font(glyph_pt),
        fg,
    );
    p.text(
        egui::pos2(rect.left() + PAD + glyph_pt + GAP, y),
        egui::Align2::LEFT_CENTER,
        text,
        font,
        fg,
    );
    resp
}

/// The ground, hairline and hover treatment every field-row button shares, and
/// the colour its content should be drawn in. Its corner is [`BUTTON_R`], which a
/// caller painting over the face must match. `pub` for callers whose content is
/// neither a glyph nor a word.
pub fn button_face(
    ui: &mut egui::Ui,
    box_size: egui::Vec2,
    state: FieldButton,
) -> (egui::Rect, egui::Response, egui::Color32) {
    let (rect, resp) = ui.allocate_exact_size(box_size, egui::Sense::click());
    let hovered = state.is_enabled() && resp.hovered();
    let dead = resting_ink(ui, false);
    let r5 = egui::CornerRadius::same(BUTTON_R);
    let p = ui.painter();
    // `Set` takes an ordinary button's hover; the filled states lighten one ramp
    // step, ink fixed (the danger ramp has no twin of `accent_100()`).
    let (bg, fg) = match (state, hovered) {
        (FieldButton::On, false) => (color::accent_900(), color::accent_200()),
        (FieldButton::On, true) => (color::accent_800(), color::accent_200()),
        (FieldButton::Danger, false) => (color::danger_900(), color::danger_200()),
        (FieldButton::Danger, true) => (color::danger_800(), color::danger_200()),
        (FieldButton::Primary, false) => (color::accent(), color::accent_ink()),
        (FieldButton::Primary, true) => (color::accent_400(), color::accent_ink()),
        (_, true) => (color::hover(), color::text()),
        (FieldButton::Disabled, false) => (color::field(), dead),
        (_, false) => (color::field(), theme::text::muted()),
    };
    p.rect_filled(rect, r5, bg);
    p.rect_stroke(
        rect,
        r5,
        egui::Stroke::new(
            1.0,
            match state {
                FieldButton::On | FieldButton::Set => color::accent_700(),
                FieldButton::Danger => color::danger_700(),
                FieldButton::Primary => match hovered {
                    true => color::accent_400(),
                    false => color::accent(),
                },
                FieldButton::Off | FieldButton::Disabled => color::field_border(),
            },
        ),
        egui::StrokeKind::Inside,
    );
    (rect, refuse_tip(ui, resp), fg)
}

/// What a word on a [`label_button`] sized to it keeps clear of the button's
/// corners, per side: a dialog's word buttons, and [`split_button`]'s word.
pub const LABEL_BUTTON_PAD_X: f32 = 14.0;

/// A [`label_button`] [`CONTROL_H`] tall and as wide as its word
/// ([`label_button_fit_w`]): a dialog's or card's word buttons, which differ in
/// length side by side. Not the value chip of [`label_button_noted`], which sits
/// in a field row and keeps the field's narrower inset.
pub fn label_button_fit(ui: &mut egui::Ui, label: &str, state: FieldButton) -> egui::Response {
    let w = label_button_fit_w(ui.ctx(), label);
    label_button(ui, label, egui::vec2(w, CONTROL_H), state)
}

/// The width [`label_button_fit`] gives `label`: the word at [`CONTROL_PT`] and
/// [`LABEL_BUTTON_PAD_X`] each side.
pub fn label_button_fit_w(ctx: &egui::Context, label: &str) -> f32 {
    text_width(ctx, label, CONTROL_PT) + LABEL_BUTTON_PAD_X * 2.0
}

/// The caret end of a [`split_button`]: its width.
pub const SPLIT_CARET_W: f32 = 24.0;

/// What a [`split_button`] was asked.
pub struct SplitButton {
    /// The whole button, for its tooltip.
    pub resp: egui::Response,
    /// The word was clicked; meaningless while the action is unavailable.
    pub action: bool,
    /// The caret was clicked: open the other choices.
    pub caret: bool,
    /// Where the caret is, to hang its menu from.
    pub caret_rect: egui::Rect,
}

/// An action with a caret at its end that opens the other ways to do it —
/// Colour review's *Merge*. One [`button_face`] of `h`, [`FieldButton::Primary`]
/// while `enabled`, with a hairline before the caret; which end a click landed
/// on decides what it asks. Unavailable, the face is an ordinary button with the
/// word dimmed, and the caret still opens the choices. One tab stop: `Enter`
/// asks the action, `Alt+↓` the caret, as a dropdown opens.
pub fn split_button(ui: &mut egui::Ui, text: &str, h: f32, enabled: bool) -> SplitButton {
    let font = egui::FontId::proportional(Scale::of(h).text_pt());
    // The placeholder, so the word takes the face's ink when it is painted.
    let galley = ui
        .painter()
        .layout_no_wrap(text.into(), font, egui::Color32::PLACEHOLDER);
    let main_w = galley.size().x + LABEL_BUTTON_PAD_X * 2.0;
    let state = match enabled {
        true => FieldButton::Primary,
        false => FieldButton::Off,
    };
    let (rect, resp, ink) = button_face(ui, egui::vec2(main_w + SPLIT_CARET_W, h), state);
    let caret_rect = egui::Rect::from_min_max(
        egui::pos2(rect.right() - SPLIT_CARET_W, rect.top()),
        rect.max,
    );
    let on_caret = resp
        .interact_pointer_pos()
        .is_some_and(|p| caret_rect.contains(p));
    let word_ink = if enabled { ink } else { resting_ink(ui, false) };
    let p = ui.painter();
    p.vline(
        caret_rect.left(),
        rect.y_range().shrink(6.0),
        egui::Stroke::new(1.0, ink.gamma_multiply(0.35)),
    );
    let word = egui::Rect::from_min_max(rect.min, egui::pos2(caret_rect.left(), rect.bottom()));
    p.galley(word.center() - galley.size() / 2.0, galley, word_ink);
    p.text(
        caret_rect.center(),
        egui::Align2::CENTER_CENTER,
        icon::CARET_DOWN,
        theme::icon_font(COMBO_CHEVRON_PT),
        ink,
    );
    let alt_down = list_key(ui, &resp);
    SplitButton {
        action: resp.clicked() && !on_caret,
        caret: resp.clicked() && on_caret || alt_down,
        resp,
        caret_rect,
    }
}

/// Between an [`action_button`]'s glyph and its word.
const ACTION_GAP: f32 = GLYPH_TEXT_GAP;
/// An [`action_button`]'s leading glyph.
const ACTION_GLYPH_PT: f32 = CONTROL_GLYPH_PT;

/// What an [`action_button`]'s pair keeps clear of its own corners, so an elided
/// name ends in a `…` with air after it.
const ACTION_PAD: f32 = 10.0;
/// An [`action_button`]'s word.
const ACTION_LABEL_PT: f32 = CONTROL_PT;

/// The width an [`action_button`] needs to show `label` without eliding it,
/// measured off the constants the button lays itself out with.
pub fn action_button_w(ctx: &egui::Context, label: &str) -> f32 {
    let w = ctx
        .fonts_mut(|f| {
            f.layout_no_wrap(
                label.to_owned(),
                egui::FontId::proportional(ACTION_LABEL_PT),
                theme::text::muted(),
            )
        })
        .size()
        .x;
    ACTION_PAD * 2.0 + ACTION_GLYPH_PT + ACTION_GAP + w
}

/// A wide button with a glyph and a word, centred as a pair (where [`toggle_row`]
/// is left-aligned, being a row in a list): the Export panel's actions and the
/// dashboard's sort control. The word is elided to fit, since it may be a layer's
/// name and `p.text` clips against nothing; a caller that would rather grow the
/// box asks [`action_button_w`].
pub fn action_button(
    ui: &mut egui::Ui,
    glyph: &str,
    label: &str,
    state: FieldButton,
    size: egui::Vec2,
) -> egui::Response {
    const GAP: f32 = ACTION_GAP;
    const GLYPH_PT: f32 = ACTION_GLYPH_PT;
    const PAD: f32 = ACTION_PAD;
    let (rect, resp, fg) = button_face(ui, size, state);
    let font = egui::FontId::proportional(ACTION_LABEL_PT);
    // Measured after eliding, so the pair is centred as one thing.
    let galley = ui.ctx().fonts_mut(|f| {
        let mut job = egui::text::LayoutJob::simple_singleline(label.to_owned(), font, fg);
        job.wrap = egui::text::TextWrapping::truncate_at_width(
            (rect.width() - PAD * 2.0 - GLYPH_PT - GAP).max(0.0),
        );
        f.layout_job(job)
    });
    let total = GLYPH_PT + GAP + galley.size().x;
    let left = rect.center().x - total / 2.0;
    let p = ui.painter();
    p.text(
        egui::pos2(left + GLYPH_PT / 2.0, rect.center().y),
        egui::Align2::CENTER_CENTER,
        glyph,
        theme::icon_font(GLYPH_PT),
        fg,
    );
    let top = rect.center().y - galley.size().y / 2.0;
    p.galley(egui::pos2(left + GLYPH_PT + GAP, top), galley, fg);
    resp
}

#[cfg(test)]
mod split_button_tests {
    use super::*;

    /// A live `split_button`'s word is the primary's ink, as a primary
    /// `label_button`'s is, and the two keep the same air around a word.
    ///
    /// flip: `split_button` laying its word out in `color::text()` → fails at "ink".
    #[test]
    fn a_split_button_word_wears_the_primary_ink() {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let word = |shapes: &[egui::epaint::ClippedShape], text: &str| {
            shapes
                .iter()
                .find_map(|c| match &c.shape {
                    egui::Shape::Text(t) if t.galley.job.text == text => Some(t.clone()),
                    _ => None,
                })
                .expect("the word is painted")
        };
        // What a glyph is drawn in: its section's colour, or the fallback for one
        // laid out in the placeholder.
        let ink = |t: &egui::epaint::TextShape| match t.galley.job.sections[0].format.color {
            egui::Color32::PLACEHOLDER => t.fallback_color,
            c => c,
        };
        let mut split = None;
        let out = ctx.run_ui(Default::default(), |ui| {
            split = Some(split_button(ui, "Merge", CONTROL_H, true).resp.rect);
        });
        let s = word(&out.shapes, "Merge");
        assert_eq!(ink(&s), color::accent_ink(), "ink");
        let mut plain = egui::Rect::NOTHING;
        let out = ctx.run_ui(Default::default(), |ui| {
            let w = s.galley.size().x + LABEL_BUTTON_PAD_X * 2.0;
            plain = label_button(ui, "Merge", egui::vec2(w, CONTROL_H), FieldButton::Primary).rect;
        });
        assert_eq!(ink(&word(&out.shapes, "Merge")), color::accent_ink());
        let split = split.unwrap();
        assert_eq!(split.width() - SPLIT_CARET_W, plain.width(), "the same air");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::test_support::{CARD, GAP, H, grounds};

    /// A count button has no ground at rest; hovered, it takes the hover ground
    /// and its counts brighten, its glyph keeping its own ink.
    /// flip: `icon_count_button` inking its counts the resting ink when hovered
    /// → fails at "the count brightens".
    #[test]
    fn a_count_buttons_counts_brighten_on_hover() {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let warn = theme::color::warn();
        let rect = std::cell::Cell::new(egui::Rect::NOTHING);
        let frame = |events: Vec<egui::Event>| {
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            ctx.run_ui(input, |ui| {
                let items = [(icon::WARNING, warn, 2)];
                rect.set(icon_count_button(ui, &items, CAPTION_PT + 2.0, true).rect);
            })
            .shapes
        };
        let ink_of = |shapes: &[egui::epaint::ClippedShape], text: &str| {
            shapes.iter().find_map(|c| match &c.shape {
                egui::Shape::Text(t) => t.galley.job.sections.iter().find_map(|s| {
                    let r = s.byte_range.start.0..s.byte_range.end.0;
                    (t.galley.job.text.get(r) == Some(text)).then_some(s.format.color)
                }),
                _ => None,
            })
        };
        let grounds = |shapes: &[egui::epaint::ClippedShape]| {
            shapes
                .iter()
                .filter(
                    |c| matches!(&c.shape, egui::Shape::Rect(r) if r.fill == theme::color::hover()),
                )
                .count()
        };
        let rest = frame(Vec::new());
        assert_eq!(grounds(&rest), 0, "no ground at rest");
        assert_eq!(
            ink_of(&rest, " 2"),
            Some(theme::text::muted()),
            "fixture: at rest"
        );
        let mut lit = Vec::new();
        for _ in 0..3 {
            lit = frame(vec![egui::Event::PointerMoved(rect.get().center())]);
        }
        assert_eq!(grounds(&lit), 1, "the hover ground");
        assert_eq!(
            ink_of(&lit, " 2"),
            Some(color::text()),
            "the count brightens"
        );
        assert_eq!(
            ink_of(&lit, icon::WARNING),
            Some(warn),
            "the glyph keeps its ink"
        );
    }

    /// A label too long for its button is elided inside it: the galley is elided and its ink stays within the button's rect.
    #[test]
    fn a_long_action_button_label_is_elided_inside_the_button() {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        // The Export panel's button width.
        const W: f32 = 284.0 - CARD_MARGIN_X * 2.0 - 28.0 - 7.0;

        for long in [
            "Export Ellipse 11312312 3123123132",
            "Export Ellipse 11312312 3123123132 copy copy copy",
        ] {
            let mut rect = egui::Rect::NOTHING;
            let out = ctx.run_ui(Default::default(), |ui| {
                rect = action_button(
                    ui,
                    theme::icon::EXPORT,
                    long,
                    FieldButton::Off,
                    egui::vec2(W, 28.0),
                )
                .rect;
            });
            let texts: Vec<&egui::epaint::TextShape> = out
                .shapes
                .iter()
                .filter_map(|c| match &c.shape {
                    egui::Shape::Text(t) => Some(t),
                    _ => None,
                })
                .collect();
            assert_eq!(texts.len(), 2, "the button paints a glyph and a word");
            let word = texts
                .iter()
                .find(|t| t.galley.job.text == long)
                .expect("the label is one of the two");
            assert!(
                word.galley.elided,
                "{long:?} was laid out in full — {:.1}pt of word, {:.1}pt of button, \
                 and `p.text` clips against nothing",
                word.galley.size().x,
                W,
            );
            for t in &texts {
                let ink = egui::Rect::from_min_size(t.pos, t.galley.size());
                assert!(
                    ink.left() >= rect.left() && ink.right() <= rect.right(),
                    "{long:?}: ink spans {:.1}..{:.1}, outside the button's {:.1}..{:.1}",
                    ink.left(),
                    ink.right(),
                    rect.left(),
                    rect.right()
                );
            }
        }
    }

    /// Disabled is one ink however reached, and it clears both "switched off" tiers by `MARGIN` levels.
    #[test]
    fn unavailable_and_switched_off_are_different_greys() {
        const OFF_HIDDEN_ROW: u8 = 95; // HIDDEN_OPACITY (0.6) over muted()
        const OFF_LAYER_ROW: u8 = 102; // layers/, absolute
        const MARGIN: i32 = 15;

        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let faded = ctx.run_ui(Default::default(), |ui| {
            ui.add_enabled_ui(false, |ui| {
                icon_button(ui, theme::icon::EYE, 22.0, 16.0, false, true);
            });
        });
        let scoped = faded
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) => t
                    .galley
                    .rows
                    .iter()
                    .find_map(|r| r.row.visuals.mesh.vertices.first().map(|v| v.color.a())),
                _ => None,
            })
            .expect("the button's glyph");

        assert_eq!(
            scoped,
            theme::text::disabled().a(),
            "the two routes to `disabled` paint different inks: a faded scope gives \
             {scoped}, the constant {}",
            theme::text::disabled().a()
        );
        for (what, off) in [
            ("a hidden row", OFF_HIDDEN_ROW),
            ("a layer row", OFF_LAYER_ROW),
        ] {
            let gap = i32::from(off) - i32::from(theme::text::disabled().a());
            assert!(
                gap >= MARGIN,
                "{what} is off at {off} and a disabled control is at {}, only {gap} \
                 levels apart — dim alone cannot say which",
                theme::text::disabled().a()
            );
        }
    }

    /// A control disabled by its flag, by a scope, or by both paints the same ink.
    #[test]
    fn a_control_disabled_twice_over_is_no_darker_than_one_disabled_once() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let ink = |build: &dyn Fn(&mut egui::Ui)| -> u8 {
            ctx.run_ui(Default::default(), |ui| build(ui))
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) => t
                        .galley
                        .rows
                        .iter()
                        .find_map(|r| r.row.visuals.mesh.vertices.first().map(|v| v.color.a())),
                    _ => None,
                })
                .expect("the button's glyph")
        };
        let btn = |on: bool| {
            move |ui: &mut egui::Ui| {
                icon_button(ui, theme::icon::EYE, 22.0, 16.0, false, on);
            }
        };

        let by_flag = ink(&btn(false));
        let by_scope = ink(&|ui: &mut egui::Ui| {
            ui.add_enabled_ui(false, btn(true));
        });
        let by_both = ink(&|ui: &mut egui::Ui| {
            ui.add_enabled_ui(false, btn(false));
        });

        assert_eq!(
            by_flag, by_scope,
            "the two ways of disabling one button paint different inks"
        );
        assert_eq!(
            by_both, by_flag,
            "disabled by flag *and* by scope came out {by_both} against {by_flag} — \
             the two channels are compounding, so a row that uses both is uneven"
        );
    }

    /// The four quarter-turn and mirror buttons split the card evenly and fill it.
    #[test]
    fn the_four_transform_buttons_split_the_card_evenly() {
        let bs = grounds(|ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = GAP;
                let quarter = (ui.available_width() - 3.0 * GAP) / 4.0;
                for g in [
                    icon::ROTATE_LEFT,
                    icon::ROTATE_RIGHT,
                    icon::FLIP_HORIZONTAL,
                    icon::FLIP_VERTICAL,
                ] {
                    field_button_sized(ui, g, egui::vec2(quarter, H), FieldButton::Off);
                }
            });
        });
        assert_eq!(bs.len(), 4, "four buttons: {bs:?}");
        for b in &bs {
            assert_eq!(b.width(), bs[0].width(), "uneven: {bs:?}");
            assert_eq!(b.height(), H, "{b:?} is not {H} tall");
        }
        assert!(
            (bs[3].max.x - bs[0].min.x - CARD).abs() < 0.01,
            "the row does not fill the card: {:?}..{:?} of {CARD}",
            bs[0].min.x,
            bs[3].max.x
        );
    }
}
