//! Text entry: the field ground and its rows, the typing edge, the text fields of every kind,
//! the search box, inline and label edits over a row, the edit frame, the hex entry, and the
//! typed draft a text field keeps until it commits.

use super::*;

/// Horizontal inset between a [`field_frame`]'s hairline and its contents; [`grip`]
/// claims that band as part of its hit target.
pub const FIELD_PAD_X: f32 = 9.0;

/// The recessed ground a value field or list row sits on.
pub fn field_frame() -> egui::Frame {
    egui::Frame::NONE
        .fill(color::field())
        .stroke(egui::Stroke::new(1.0, color::field_border()))
        .corner_radius(egui::CornerRadius::same(BUTTON_R))
        .inner_margin(egui::Margin::symmetric(FIELD_PAD_X as i8, 0))
}

/// Vertical space [`field_frame`]'s hairline adds outside its content.
///
/// egui counts a `Frame`'s stroke width as margin, so a frame told to hold 28px
/// of content paints 30. Anything that must line up with a field row subtracts
/// this, or a 28px [`field_button`] reads shorter than the field beside it.
pub const FIELD_BORDER_H: f32 = 2.0;

/// A field row of exactly `size`: the recessed ground, laid out left to right
/// and vertically centred (`Frame::show` would inherit a panel column's layout).
/// `size.y` is the painted ground, hairline included; the content is shorter by
/// [`FIELD_BORDER_H`], and allocating the full `size.y` inside grows the frame.
pub fn field_row<R>(
    ui: &mut egui::Ui,
    size: egui::Vec2,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    framed_row(ui, size, field_frame(), true, add)
}

/// [`field_row`] with its own side insets, for a row that starts on a button
/// rather than text (the picker's value row).
pub fn field_row_inset<R>(
    ui: &mut egui::Ui,
    size: egui::Vec2,
    left: f32,
    right: f32,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let margin = egui::Margin {
        left: left as i8,
        right: right as i8,
        top: 0,
        bottom: 0,
    };
    framed_row(ui, size, field_frame().inner_margin(margin), true, add)
}

/// [`field_row`]'s body, for the callers that need a different frame. `edge`
/// is whether the row wears [`typing_edge`] while typed in: a refused field
/// keeps its error ring instead.
fn framed_row<R>(
    ui: &mut egui::Ui,
    size: egui::Vec2,
    frame: egui::Frame,
    edge: bool,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let row = ui.allocate_ui_with_layout(
        size,
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            frame
                .show(ui, |ui| {
                    ui.set_min_height(size.y - FIELD_BORDER_H);
                    add(ui)
                })
                .inner
        },
    );
    if edge && typing_inside(ui.ctx(), row.response.rect) {
        typing_edge(ui, row.response.rect);
    }
    row.inner
}

/// Whether the focused widget is a text entry lying inside `rect`: a field row's
/// own edit, a number being typed, so the row wears [`typing_edge`] whatever its
/// caller composed into it. A focused button in the row is keyboard focus, which
/// [`focus_ring`] shows, so only a widget holding a `TextEdit`'s state counts.
fn typing_inside(ctx: &egui::Context, rect: egui::Rect) -> bool {
    // Separate reads: the context lock is not re-entrant.
    let Some(id) = ctx.memory(|m| m.focused()) else {
        return false;
    };
    let Some(w) = widget_rect(ctx, id) else {
        return false;
    };
    // By its left end: a value field's number may run past the row while typed.
    let grown = egui::Rect::from_min_max(w.rect.min, egui::pos2(w.rect.min.x, w.rect.max.y));
    rect.expand(0.5).contains_rect(grown) && egui::TextEdit::load_state(ctx, id).is_some()
}

/// Whether this frame's `Enter` is a card's own *Apply*: pressed with nothing
/// focused, or in a text entry. On a focused button or box `Enter` is that
/// control's click, so a focused *Cancel* cancels rather than applies.
pub fn card_enter(ctx: &egui::Context) -> bool {
    if !ctx.input(|i| i.key_pressed(egui::Key::Enter)) {
        return false;
    }
    // Separate reads: the context lock is not re-entrant.
    match ctx.memory(|m| m.focused()) {
        None => true,
        Some(id) => egui::TextEdit::load_state(ctx, id).is_some(),
    }
}

/// [`field_row`] with an accent border, marking the paint the open picker is
/// pointing at.
pub fn field_row_active<R>(
    ui: &mut egui::Ui,
    size: egui::Vec2,
    active: bool,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    if !active {
        return field_row(ui, size, add);
    }
    let frame = field_frame().stroke(egui::Stroke::new(1.0, color::accent_700()));
    framed_row(ui, size, frame, true, add)
}

/// [`field_row_active`]'s accent hairline, laid over a control already drawn at
/// `rect` whose primitive takes no `active` (a value field, a dropdown's face): a
/// pinned inset, the flex and grid item rows the resize receipt flipped. The
/// same width, corner and stroke kind as the field's own hairline, so it
/// covers that exactly.
pub fn paint_set_ring(p: &egui::Painter, rect: egui::Rect) {
    p.rect_stroke(
        rect,
        egui::CornerRadius::same(BUTTON_R),
        egui::Stroke::new(1.0, color::accent_700()),
        egui::StrokeKind::Inside,
    );
}

/// A [`field_row`] the whole of which is one press target, for a row that opens
/// something rather than holding a value to type (a chart's colour row opens
/// its picker). It hovers as a dropdown's face does — the ground lifts to
/// [`color::hover`], the hairline unchanged — and wears [`field_row_active`]'s
/// accent hairline while `active`. Not `enabled`, it senses hover only and
/// keeps the field's ground, and the caller hangs its reason off the response.
/// The ground, hairline, corner and inset are [`field_frame`]'s. `add` gets the
/// ground it lays out on, for a [`paint_swatch`]'s corners; hover-only widgets
/// inside keep their tooltips.
pub fn field_row_pressable<R>(
    ui: &mut egui::Ui,
    size: egui::Vec2,
    active: bool,
    enabled: bool,
    add: impl FnOnce(&mut egui::Ui, egui::Color32) -> R,
) -> (R, egui::Response) {
    let sense = match enabled {
        true => egui::Sense::click(),
        false => egui::Sense::hover(),
    };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    let frame = field_frame();
    let lifted = enabled && (resp.hovered() || resp.is_pointer_button_down_on());
    let ground = if lifted { color::hover() } else { frame.fill };
    let edge = match active {
        true => egui::Stroke::new(1.0, color::accent_700()),
        false => frame.stroke,
    };
    ui.painter().rect(
        rect,
        frame.corner_radius,
        ground,
        edge,
        egui::StrokeKind::Inside,
    );
    let pad = f32::from(frame.inner_margin.left);
    let inner = rect.shrink2(egui::vec2(pad, FIELD_BORDER_H / 2.0));
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    (add(&mut child, ground), resp)
}

/// A single-line **text** field on the same ground as [`value_field`]. A bare
/// `ui.add(TextEdit…)` differs in its frame, its inset and a focus ring nothing
/// else draws. A custom frame turns the ring off but also drops `TextEdit::margin`
/// (read only when no frame was passed), so padding goes in the frame
/// ([`edit_frame`]), which covers the whole row.
/// `size.y` is the painted ground, hairline included — see [`field_row`]. Its type
/// is the row's [`Scale`]'s, and it wears [`typing_edge`] while it holds focus.
pub fn text_field(
    ui: &mut egui::Ui,
    size: egui::Vec2,
    text: &mut String,
    hint: &str,
) -> egui::Response {
    let pt = Scale::of(size.y).text_pt();
    let font = egui::FontId::proportional(pt);
    let frame = edit_frame(ui, &font, size.y - FIELD_BORDER_H, FIELD_PAD_X);
    // The row paints the typing edge (`framed_row`).
    field_row_inset(ui, size, 0.0, 0.0, |ui| {
        frame.add(
            ui,
            f32::INFINITY,
            egui::TextEdit::singleline(text)
                .font(font)
                .hint_text(egui::RichText::new(hint).size(pt)),
        )
    })
}

/// Underline, in the error colour, the byte range `at` of `text` as the
/// [`text_field`] `field` (its response, a row `row_h` tall) draws it, its
/// text starting at screen x `text_left` ([`refusable_field_at`], which counts
/// the scroll of a text wider than the field): where a refusal says the fault
/// is. A range past the text's end marks a short stroke after it, where
/// something is missing.
pub fn field_underline(
    ui: &egui::Ui,
    field: &egui::Response,
    row_h: f32,
    text: &str,
    at: std::ops::Range<usize>,
    text_left: f32,
) {
    let font = egui::FontId::proportional(Scale::of(row_h).text_pt());
    let boundary = |i: usize| {
        (0..=i.min(text.len()))
            .rev()
            .find(|j| text.is_char_boundary(*j))
            .unwrap_or(0)
    };
    let width = |s: &str| {
        ui.fonts_mut(|f| {
            f.layout_no_wrap(s.to_owned(), font.clone(), egui::Color32::WHITE)
                .size()
                .x
        })
    };
    let x0 = text_left + width(&text[..boundary(at.start)]);
    let x1 = (text_left + width(&text[..boundary(at.end)])).max(x0 + 4.0);
    let y = field.rect.center().y + font.size * 0.62;
    ui.painter().with_clip_rect(field.rect).line_segment(
        [egui::pos2(x0, y), egui::pos2(x1, y)],
        egui::Stroke::new(1.0, color::error()),
    );
}

/// A colour typed as text, in one [`text_field`]-like row: the paint's
/// [`swatch`] chip at the row's start, then the text, retyped rather than
/// inserted into on focus as the inspector's hex is. For a form that asks for a
/// colour (a script's input); the inspector's paint rows carry their bindings
/// and opacity and keep their own.
pub fn colour_text_field(
    ui: &mut egui::Ui,
    size: egui::Vec2,
    text: &mut String,
    ink: egui::Color32,
) -> egui::Response {
    let pt = Scale::of(size.y).text_pt();
    let font = egui::FontId::proportional(pt);
    let frame = edit_frame(ui, &font, size.y - FIELD_BORDER_H, FIELD_PAD_X).left(COLOUR_CHIP_GAP);
    field_row_inset(ui, size, FIELD_PAD_X, 0.0, |ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        swatch(ui, COLOUR_CHIP, color::field(), Swatch::Solid(ink));
        let resp = frame.add(
            ui,
            f32::INFINITY,
            egui::TextEdit::singleline(text)
                .font(font)
                .char_limit(COLOUR_CHAR_LIMIT),
        );
        lead_focuses(ui, &resp);
        select_all_on_focus(ui, &resp, text);
        resp
    })
}

/// Makes a press on a field's lead — its [`FIELD_PAD_X`] inset and any glyph
/// or chip after it, up to the edit — focus `edit`, as a press in a
/// [`text_field`]'s inset does. Called inside the field's row, whose `max_rect`
/// starts after the inset. The bare `CLICK` flag adds no tab stop.
fn lead_focuses(ui: &mut egui::Ui, edit: &egui::Response) {
    let band = egui::Rect::from_min_max(
        egui::pos2(ui.max_rect().left() - FIELD_PAD_X, edit.rect.top()),
        egui::pos2(edit.rect.left(), edit.rect.bottom()),
    );
    if band.width() > 0.0
        && edit.enabled()
        && ui
            .interact(band, edit.id.with("lead"), egui::Sense::CLICK)
            .on_hover_cursor(egui::CursorIcon::Text)
            .clicked()
    {
        edit.request_focus();
    }
}

/// A [`colour_text_field`]'s chip, the size the type card's colour row draws.
pub const COLOUR_CHIP: f32 = 14.0;

/// The air between a control's leading glyph (a field's prefix, a search box's
/// magnifier, a colour chip, an action button's glyph) and its text, so the text
/// of fields stacked in a card starts on one column.
pub const GLYPH_TEXT_GAP: f32 = 7.0;

/// Between a [`colour_text_field`]'s chip and its text, and a colour row's.
pub const COLOUR_CHIP_GAP: f32 = GLYPH_TEXT_GAP;

/// The hex entry beside a colour row's chip: room for six digits at [`CONTROL_PT`].
pub const HEX_FIELD_W: f32 = 62.0;

/// What a [`text_field_glyph`] holds besides its text.
pub struct GlyphField<'a> {
    /// The faint glyph standing in for the field's label.
    pub glyph: &'a str,
    pub hint: &'a str,
    /// Drawn as [`refused_stroke`] says; the caller puts the reason under it
    /// with [`field_refusal`].
    pub refused: bool,
    /// The edit's own id, for a caller that reads its focus before drawing it.
    pub id: Option<egui::Id>,
    /// The text cannot be typed in (private mode's mask); the button stays live.
    pub locked: bool,
    /// A button at the field's right end, inside its inset: glyph and tooltip.
    pub button: Option<(&'a str, &'a str)>,
}

impl<'a> GlyphField<'a> {
    /// A field led by `glyph`, showing `hint` while empty.
    pub fn new(glyph: &'a str, hint: &'a str) -> Self {
        Self {
            glyph,
            hint,
            refused: false,
            id: None,
            locked: false,
            button: None,
        }
    }
}

/// The square of a [`GlyphField`]'s button, and its inset from the field's
/// right edge, which a field without one keeps at [`FIELD_PAD_X`].
pub const FIELD_BUTTON: f32 = 22.0;
const FIELD_BUTTON_INSET: f32 = 3.0;
/// The glyph on a [`FIELD_BUTTON`]-sized button.
pub const FIELD_BUTTON_GLYPH_PT: f32 = 13.0;

/// A composed field's ground: [`field_frame`]'s, wearing [`typing_edge`] while
/// `focused`. For a field row laid by hand around its edit and toggles (Find,
/// Batch rename); a plain field is [`text_field`].
pub fn composed_field_ground(ui: &egui::Ui, rect: egui::Rect, focused: bool) {
    let p = ui.painter();
    let r = egui::CornerRadius::same(BUTTON_R);
    p.rect_filled(rect, r, color::field());
    p.rect_stroke(
        rect,
        r,
        egui::Stroke::new(1.0, color::field_border()),
        egui::StrokeKind::Inside,
    );
    if focused {
        typing_edge(ui, rect);
    }
}

/// A frameless edit laid at `rect` inside a [`composed_field_ground`], `right`
/// short of the field's end for the toggles there: its padding makes the whole
/// height and the field's left inset part of the edit, so a press anywhere there
/// focuses it. Answers the box to place it over, and the edit.
pub fn composed_field_edit<'t>(
    ui: &egui::Ui,
    rect: egui::Rect,
    right: f32,
    text: &'t mut dyn egui::TextBuffer,
) -> (egui::Rect, egui::TextEdit<'t>) {
    let font = egui::FontId::proportional(CONTROL_PT);
    let frame = edit_frame(ui, &font, rect.height(), FIELD_PAD_X).right(0.0);
    let at = egui::Rect::from_min_max(
        rect.min,
        egui::pos2(rect.right() - FIELD_TOGGLE_INSET - right, rect.bottom()),
    );
    let edit = frame
        .single_line(text)
        .desired_width(at.width() - FIELD_PAD_X)
        .font(font);
    (at, edit)
}

/// The row a composed field's [`field_toggle`]s go in, `w` wide at the field's
/// right end, [`FIELD_TOGGLE_INSET`] in from it.
pub fn field_toggles_ui(ui: &mut egui::Ui, rect: egui::Rect, w: f32) -> egui::Ui {
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(egui::Rect::from_min_max(
                egui::pos2(rect.right() - FIELD_TOGGLE_INSET - w, rect.top()),
                egui::pos2(rect.right() - FIELD_TOGGLE_INSET, rect.bottom()),
            ))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    child.spacing_mut().item_spacing.x = FIELD_TOGGLE_GAP;
    child
}

/// How far a composed field's toggles sit in from its right end.
pub const FIELD_TOGGLE_INSET: f32 = 4.0;
/// The gap between a composed field's toggles.
pub const FIELD_TOGGLE_GAP: f32 = 4.0;
/// Two [`field_toggle`]s and the gap between them.
pub const TWO_TOGGLES_W: f32 = FIELD_TOGGLE.x * 2.0 + FIELD_TOGGLE_GAP;

/// A [`note_field`]'s look.
pub struct NoteField<'a> {
    pub glyph: &'a str,
    pub hint: &'a str,
    /// A short note at the field's end, `SMALL_PT`: a match count.
    pub note: &'a str,
    /// The note in the warn ink: nothing matched.
    pub warm: bool,
    /// Room left free at the right for [`field_toggles_ui`]; 0 for none.
    pub toggles_w: f32,
}

/// A composed field `w` wide, led by a faint glyph as [`text_field_glyph`] is,
/// with a note at its end and room for toggles after it: Find's fields and the
/// script editor's find, so the two finds read alike. Enter does not leave it
/// (the caller steps through matches on it). Answers the edit and the field's rect.
pub fn note_field(
    ui: &mut egui::Ui,
    id: &str,
    text: &mut String,
    w: f32,
    f: NoteField<'_>,
) -> (egui::Response, egui::Rect) {
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(w.max(NOTE_FIELD_MIN_W), CONTROL_H),
        egui::Sense::hover(),
    );
    let id = egui::Id::unique(id);
    composed_field_ground(ui, rect, ui.memory(|m| m.has_focus(id)));
    let p = ui.painter();
    p.text(
        rect.left_center() + egui::vec2(FIELD_PAD_X + CONTROL_GLYPH_PT / 2.0, 0.0),
        egui::Align2::CENTER_CENTER,
        f.glyph,
        theme::icon_font(CONTROL_GLYPH_PT),
        theme::text::faint(),
    );
    let end = match f.toggles_w > 0.0 {
        true => rect.right() - NOTE_FIELD_GAP - f.toggles_w,
        false => rect.right() - FIELD_PAD_X,
    };
    let note_w = match f.note.is_empty() {
        true => 0.0,
        false => {
            let ink = match f.warm {
                true => color::warn(),
                false => theme::text::dim(),
            };
            let font = egui::FontId::proportional(SMALL_PT);
            let g = p.layout_no_wrap(f.note.to_owned(), font, ink);
            let w = g.size().x;
            p.galley(
                egui::pos2(end - w, rect.center().y - g.size().y / 2.0),
                g,
                ink,
            );
            w + NOTE_FIELD_GAP
        }
    };
    // From the field's left edge, the glyph's band in the edit's padding, so a
    // press anywhere left of the note focuses it.
    let lead = FIELD_PAD_X + CONTROL_GLYPH_PT + GLYPH_TEXT_GAP;
    let inner = egui::Rect::from_min_max(rect.min, egui::pos2(end - note_w, rect.bottom()));
    let font = egui::FontId::proportional(CONTROL_PT);
    let frame = edit_frame(ui, &font, rect.height(), 0.0).left(lead);
    // `place`, not `put`: in a row, `put` leaves the cursor at the text's end,
    // short of the note, and the buttons after the field land on it.
    let resp = ui.place(
        inner,
        frame
            .single_line(text)
            .id(id)
            .desired_width(inner.width() - lead)
            .return_key(None)
            .font(font)
            .text_color(color::text())
            .hint_text(
                egui::RichText::new(f.hint)
                    .size(CONTROL_PT)
                    .color(theme::text::faint()),
            ),
    );
    (resp, rect)
}

/// The narrowest a [`note_field`] gets.
const NOTE_FIELD_MIN_W: f32 = 60.0;
/// The gap before a [`note_field`]'s note and its toggles.
const NOTE_FIELD_GAP: f32 = 8.0;

/// A single-line text field led by a faint glyph standing in for its label: a
/// main's documentation link, a link layer's address. Answers the edit's
/// response and whether its button was clicked.
pub fn text_field_glyph(
    ui: &mut egui::Ui,
    size: egui::Vec2,
    text: &mut String,
    field: GlyphField<'_>,
) -> (egui::Response, bool) {
    let pt = Scale::of(size.y).text_pt();
    let font = egui::FontId::proportional(pt);
    let right = match field.button {
        Some(_) => FIELD_BUTTON_INSET,
        None => FIELD_PAD_X,
    };
    let mut frame = field_frame().inner_margin(egui::Margin {
        left: FIELD_PAD_X as i8,
        right: right as i8,
        top: 0,
        bottom: 0,
    });
    if field.refused {
        frame = frame.stroke(refused_stroke());
    }
    framed_row(ui, size, frame, !field.refused, |ui| {
        let gap = GLYPH_TEXT_GAP;
        ui.spacing_mut().item_spacing.x = gap;
        ui.label(theme::icon_text(
            field.glyph,
            CONTROL_GLYPH_PT,
            theme::text::faint(),
        ));
        let button_w = field.button.map_or(0.0, |_| FIELD_BUTTON + gap);
        let room = (ui.available_width() - button_w).max(12.0);
        let pad = edit_frame(ui, &font, size.y - FIELD_BORDER_H, 0.0);
        let mut edit = egui::TextEdit::singleline(text)
            .font(font)
            .text_color_opt(field.refused.then(color::error))
            .hint_text(egui::RichText::new(field.hint).size(pt));
        if let Some(id) = field.id {
            edit = edit.id(id);
        }
        let resp = ui
            .add_enabled_ui(!field.locked, |ui| pad.add(ui, room, edit))
            .inner;
        lead_focuses(ui, &resp);
        let clicked = field.button.is_some_and(|(glyph, tip)| {
            icon_button(ui, glyph, FIELD_BUTTON, FIELD_BUTTON_GLYPH_PT, false, true)
                .on_hover_text(tip)
                .clicked()
        });
        (resp, clicked)
    })
}

/// A [`suggest_field`]'s list, kept between frames under the edit's id.
#[derive(Clone, Default)]
pub(in crate::ui) struct SuggestList {
    pub(in crate::ui) open: bool,
    /// The row the keys light: `0` is the hint's (the empty field), `1 + i` is
    /// `names[i]`.
    pub(in crate::ui) lit: Option<usize>,
    /// The text as the list opened: its row wears the tick while typing moves on.
    was: String,
}

/// The first of `names` that starts with `text`, ignoring case, and is longer
/// than it: what a [`suggest_field`] offers after the caret. None for no text.
pub fn suggestion(text: &str, names: &[&str]) -> Option<usize> {
    if text.is_empty() {
        return None;
    }
    let low = text.to_lowercase();
    let n = text.chars().count();
    names
        .iter()
        .position(|name| name.chars().count() > n && name.to_lowercase().starts_with(&low))
}

/// A free-text field that knows likely values, `names`: a [`text_field`] with a
/// chevron at its right end that lists them under `hint`'s own row (which empties
/// the field), and, while typing at the end of the text, the first name it starts
/// ([`suggestion`]) as a faint ghost after the caret that `Tab` fills. The list
/// never filters, so its size never changes; typing lights the ghost's row,
/// `↑`/`↓` move the light, `Enter` or `Tab` take it, `Escape` closes it and
/// `Alt+↓` or the chevron opens it, focusing the edit. Nothing else commits the
/// ghost. No names, no chevron.
pub fn suggest_field(
    ui: &mut egui::Ui,
    size: egui::Vec2,
    text: &mut String,
    hint: &str,
    names: &[&str],
    tip: &str,
) -> egui::Response {
    if names.is_empty() {
        return text_field(ui, size, text, hint);
    }
    let ctx = ui.ctx().clone();
    let id = ui.next_auto_id().with("suggest");
    let list_id = id.with("list");
    let mut list = ctx
        .data(|d| d.get_temp::<SuggestList>(list_id))
        .unwrap_or_default();
    let rows = names.len() + 1;
    let row_text = |i: usize| match i {
        0 => String::new(),
        i => names[i - 1].to_owned(),
    };
    let at_end = |text: &str| {
        let n = text.chars().count();
        egui::TextEdit::load_state(&ctx, id)
            .and_then(|s| s.cursor.char_range())
            .is_none_or(|r| r.is_empty() && r.primary.index == egui::text::CharIndex(n))
    };
    let mut taken: Option<String> = None;
    let mut fill: Option<String> = None;

    // The keys, read before the edit sees them. `Tab` and `Shift+Tab` reach here
    // only on a frame after one that kept them (`keep_tab` below).
    if ctx.memory(|m| m.has_focus(id)) {
        let ghost = suggestion(text, names).filter(|_| at_end(text));
        let key = |k: egui::Key, m: egui::Modifiers| ctx.input_mut(|i| i.consume_key(m, k));
        let none = egui::Modifiers::NONE;
        let kept = ghost.is_some() || list.open && list.lit.is_some();
        if list.open {
            if key(egui::Key::ArrowDown, none) {
                list.lit = Some(list.lit.map_or(0, |i| (i + 1).min(rows - 1)));
            }
            if key(egui::Key::ArrowUp, none) {
                list.lit = Some(list.lit.map_or(0, |i| i.saturating_sub(1)));
            }
            if key(egui::Key::Escape, none) {
                list.open = false;
            }
            if key(egui::Key::Enter, none) {
                taken = list.lit.map(row_text);
                list.open = false;
            }
        } else if key(egui::Key::ArrowDown, egui::Modifiers::ALT) {
            list = SuggestList {
                open: true,
                lit: ghost.map(|g| g + 1).or_else(|| ticked(text, names)),
                was: text.clone(),
            };
        }
        if kept && key(egui::Key::Tab, egui::Modifiers::SHIFT) {
            list.open = false;
            pass_tab(ui, true);
        } else if kept && key(egui::Key::Tab, none) {
            match (list.open, list.lit) {
                (true, Some(i)) => taken = Some(row_text(i)),
                _ => fill = ghost.map(|g| names[g].to_owned()),
            }
            list.open = false;
        }
    }

    let set = taken.or(fill);
    if let Some(t) = &set {
        t.clone_into(text);
    }

    let pt = Scale::of(size.y).text_pt();
    let font = egui::FontId::proportional(pt);
    let frame = field_frame().inner_margin(egui::Margin {
        left: FIELD_PAD_X as i8,
        right: FIELD_BUTTON_INSET as i8,
        top: 0,
        bottom: 0,
    });
    let (mut out, chevron) = framed_row(ui, size, frame, true, |ui| {
        let gap = 4.0;
        ui.spacing_mut().item_spacing.x = gap;
        let room = (ui.available_width() - FIELD_BUTTON - gap).max(12.0);
        let pad = edit_frame(ui, &font, size.y - FIELD_BORDER_H, 0.0);
        let edit = egui::TextEdit::singleline(text)
            .id(id)
            .font(font.clone())
            .hint_text(egui::RichText::new(hint).size(pt));
        let out = pad.show(ui, room, edit);
        lead_focuses(ui, &out.response.response);
        let open = list.open;
        let chevron = icon_button(
            ui,
            icon::CARET_DOWN,
            FIELD_BUTTON,
            COMBO_CHEVRON_PT,
            open,
            true,
        )
        .on_hover_text(tip);
        (out, chevron)
    });
    // The whole field, hairline to hairline: what the list hangs under.
    let field = egui::Rect::from_min_max(
        egui::pos2(
            out.response.response.rect.left() - FIELD_PAD_X,
            chevron.rect.center().y - size.y / 2.0,
        ),
        egui::pos2(
            chevron.rect.right() + FIELD_BUTTON_INSET,
            chevron.rect.center().y + size.y / 2.0,
        ),
    );
    let resp = &mut out.response.response;
    if set.is_some() {
        // The caret after the filled name, the focus kept for more typing.
        let end = egui::text::CCursor::new(text.chars().count());
        out.state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::one(end)));
        out.state.clone().store(&ctx, id);
        resp.request_focus();
        resp.mark_changed();
    }
    if chevron.clicked() {
        list = match list.open {
            true => SuggestList::default(),
            false => SuggestList {
                open: true,
                lit: ticked(text, names),
                was: text.clone(),
            },
        };
        // The keys that drive the list are read while the edit holds the focus,
        // so a chevron opened from the keyboard hands it over, caret at the end.
        if list.open && !resp.has_focus() {
            let end = egui::text::CCursor::new(text.chars().count());
            out.state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::one(end)));
            out.state.clone().store(&ctx, id);
            resp.request_focus();
        }
    }
    // Typing with the list open lights the row the ghost names.
    let ghost = suggestion(text, names).filter(|_| resp.has_focus() && at_end(text));
    if resp.changed() && list.open {
        list.lit = ghost.map(|g| g + 1);
    }

    // The ghost, in the hint's ink right after the text, cut before the chevron.
    // Measured to the edit's box: `text_clip_rect` hugs the text, leaving no room.
    if let Some(g) = ghost {
        let x = out.galley_pos.x + out.galley.size().x;
        let room = resp.rect.right() - x;
        if room > 4.0 {
            let ink = ui.visuals().weak_text_color();
            let rest: String = names[g].chars().skip(text.chars().count()).collect();
            let mut job = egui::text::LayoutJob::simple_singleline(rest, font.clone(), ink);
            job.wrap = egui::text::TextWrapping::truncate_at_width(room);
            let galley = ui.painter().layout_job(job);
            ui.painter()
                .galley(egui::pos2(x, out.galley_pos.y), galley, ink);
        }
    }
    if resp.has_focus() {
        if ghost.is_some() || list.open && list.lit.is_some() {
            keep_tab(&ctx, id);
        }
        // After the edit, which sets its own filter every frame.
        ctx.memory_mut(|m| {
            m.set_focus_lock_filter(
                id,
                egui::EventFilter {
                    tab: ghost.is_some() || list.open && list.lit.is_some(),
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    escape: list.open,
                },
            )
        });
    }

    if list.open {
        let chosen = suggest_list(ui, list_id, field, hint, names, &mut list);
        if let Some(i) = chosen {
            *text = row_text(i);
            list.open = false;
            resp.request_focus();
            resp.mark_changed();
        }
        // Closed by a press anywhere else, or by the keys taking the focus to
        // another control. A press on a row or the chevron leaves none focused.
        let at = ctx.pointer_interact_pos();
        let list_rect = ctx.memory(|m| m.area_rect(list_id));
        let off = |r: Option<egui::Rect>| at.is_none_or(|p| !r.is_some_and(|r| r.contains(p)));
        let pressed = ctx.input(|i| i.pointer.any_pressed());
        let elsewhere = ctx
            .memory(|m| m.focused())
            .is_some_and(|f| f != id && f != chevron.id);
        if pressed && off(list_rect) && off(Some(field)) || elsewhere {
            list.open = false;
        }
    }
    if !list.open {
        list.lit = None;
    }
    ctx.data_mut(|d| d.insert_temp(list_id, list));
    out.response.response
}

/// The row of a [`suggest_field`]'s list that `text` is: the hint's for none.
fn ticked(text: &str, names: &[&str]) -> Option<usize> {
    match text.is_empty() {
        true => Some(0),
        false => names.iter().position(|n| *n == text).map(|i| i + 1),
    }
}

/// A [`suggest_field`]'s open list, under `field` with its left edge and at least
/// its width: `hint`'s row, a rule, then `names`, the text it opened on in the
/// selection ground (one value, so no tick) and the keys' row in the hover's.
/// Answers the row clicked.
fn suggest_list(
    ui: &egui::Ui,
    id: egui::Id,
    field: egui::Rect,
    hint: &str,
    names: &[&str],
    list: &mut SuggestList,
) -> Option<usize> {
    let ctx = ui.ctx();
    let label_w = std::iter::once(hint)
        .chain(names.iter().copied())
        .map(|t| {
            ctx.fonts_mut(|f| {
                f.layout_no_wrap(
                    t.to_owned(),
                    egui::FontId::proportional(SMALL_PT),
                    egui::Color32::PLACEHOLDER,
                )
                .size()
                .x
            })
        })
        .fold(0.0_f32, f32::max);
    let w = field
        .width()
        .max(8.0 + label_w + 8.0 + 2.0 * (MENU_PAD + MENU_BORDER))
        .ceil();
    let size = egui::vec2(w, menu_height(names.len() + 1, 1));
    // The pointer moving over the list takes the light from the keys.
    if ctx.input(|i| i.pointer.delta() != egui::Vec2::ZERO)
        && ctx
            .pointer_hover_pos()
            .zip(ctx.memory(|m| m.area_rect(id)))
            .is_some_and(|(p, r)| r.contains(p))
    {
        list.lit = None;
    }
    let tick = ticked(&list.was, names);
    let lit = list.lit;
    let shown = egui::Area::new(id)
        .order(egui::Order::Foreground)
        .fixed_pos(dropdown_place(ctx, field, size, PopupGap::Dropdown))
        .show(ctx, |ui| {
            menu_frame(MENU_PAD)
                .show(ui, |ui| {
                    ui.set_width(menu_inner_w(w, MENU_PAD));
                    ui.spacing_mut().item_spacing.y = 0.0;
                    let mut chosen = None;
                    for i in 0..=names.len() {
                        let label = match i {
                            0 => hint,
                            i => names[i - 1],
                        };
                        let mut row = MenuRow::new("", label).selected(tick == Some(i));
                        if let Some(l) = lit {
                            row = row.highlight(l == i);
                        }
                        if menu_row(ui, row, MENU_ROW_H).clicked() {
                            chosen = Some(i);
                        }
                        if i == 0 {
                            menu_sep(ui);
                        }
                    }
                    chosen
                })
                .inner
        });
    // Above the modal it opens from, which a press on the card raises.
    ctx.move_to_top(shown.response.layer_id);
    shown.inner
}

/// What a [`text_area`] holds besides its text.
pub struct TextArea<'a> {
    pub hint: &'a str,
    /// The lines it shows while short; more lines grow it.
    pub rows: usize,
    /// The edit's own id, for a caller that moves focus to it.
    pub id: Option<egui::Id>,
    /// `Shift+Enter` breaks the line and a bare `Enter` is left for the caller
    /// (a composer's send); otherwise `Enter` breaks the line.
    pub enter_sends: bool,
    /// No ground and no inset of its own: the caller's [`field_frame`] holds
    /// it with other rows (a composer's chips and footer), its text on their
    /// left edge.
    pub bare: bool,
    /// The most lines it grows to; past them it scrolls, without a bar.
    pub max_rows: usize,
}

impl<'a> TextArea<'a> {
    /// A field of `rows` lines showing `hint` while empty.
    pub fn new(hint: &'a str, rows: usize) -> Self {
        Self {
            hint,
            rows,
            id: None,
            enter_sends: false,
            bare: false,
            max_rows: TEXT_AREA_MAX_ROWS,
        }
    }
}

/// The lines a [`text_area`] grows to before it scrolls.
pub const TEXT_AREA_MAX_ROWS: usize = 15;

/// A multi-line text field at the control type size: the field ground, the
/// typing edge, and an edit that grows with its lines. A component's
/// description, the assistant's composer and its Instructions are this.
pub fn text_area(ui: &mut egui::Ui, text: &mut String, area: TextArea<'_>) -> egui::Response {
    let font = egui::FontId::proportional(CONTROL_PT);
    let pad = edit_frame(ui, &font, CONTROL_H - FIELD_BORDER_H, FIELD_PAD_X);
    // egui sizes `desired_rows` by the font's row height but lays each line at
    // whole pixels, a little taller, so the field grew as its last row filled.
    // The rows' box is measured off a laid-out line instead.
    let line = ui
        .fonts_mut(|f| f.layout_no_wrap("x".into(), font.clone(), egui::Color32::PLACEHOLDER))
        .size()
        .y;
    let frame = match area.bare {
        true => egui::Frame::NONE,
        false => pad.frame,
    };
    let inset = frame.inner_margin.sum().y;
    // A framed field is never shorter than a control, and one row of it
    // centres its line as a text field does; more rows write from the top.
    let floor = match area.bare {
        true => 0.0,
        false => pad.h,
    };
    let rows_h = (area.rows as f32 * line + inset).max(floor);
    let valign = match area.rows {
        0 | 1 => egui::Align::Center,
        _ => egui::Align::Min,
    };
    let mut edit = egui::TextEdit::multiline(text)
        .desired_rows(1)
        .font(font)
        .frame(frame)
        .align(egui::Align2([egui::Align::LEFT, valign]))
        .hint_text(egui::RichText::new(area.hint).size(CONTROL_PT));
    if let Some(id) = area.id {
        edit = edit.id(id);
    }
    if area.enter_sends {
        edit = edit.return_key(Some(egui::KeyboardShortcut::new(
            egui::Modifiers::SHIFT,
            egui::Key::Enter,
        )));
    }
    // Past `max_rows` the edit scrolls inside its ground; egui keeps the caret
    // in view. The cap is the scrolled height too: egui's own minimum (64)
    // would hold a short cap taller once the text overflows it.
    let cap = (area.max_rows as f32 * line + inset).max(rows_h);
    let scroller = egui::ScrollArea::vertical()
        .id_salt(area.id.unwrap_or_else(|| ui.next_auto_id()).with("rows"))
        .max_height(cap)
        .min_scrolled_height(cap)
        .auto_shrink([false, true])
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden);
    // Stretched over its rows' box, so a click anywhere in the box lands in
    // it; longer text grows it past the box.
    let rows = |ui: &mut egui::Ui| {
        let size = egui::vec2(ui.available_width(), rows_h);
        let stretch = egui::Layout::centered_and_justified(egui::Direction::TopDown);
        ui.allocate_ui_with_layout(size, stretch, |ui| ui.add(edit.desired_width(size.x)))
            .inner
    };
    if area.bare {
        return scroller.show(ui, rows).inner;
    }
    let framed = field_frame()
        .inner_margin(egui::Margin::ZERO)
        .show(ui, |ui| scroller.show(ui, rows).inner);
    let resp = framed.inner;
    if resp.has_focus() {
        typing_edge(ui, framed.response.rect);
    }
    resp
}

/// The hairline a field wears while what was typed in it is refused, in place
/// of its own and of [`typing_edge`]; the typed text takes the same colour and
/// the reason sits under the field ([`field_refusal`]). The documentation link
/// and a link's address show a bad address this way.
pub fn refused_stroke() -> egui::Stroke {
    egui::Stroke::new(1.0, color::error())
}

/// Why a field refused what was typed, one line under it in the error colour.
pub fn field_refusal(ui: &mut egui::Ui, why: &str) {
    ui.label(
        egui::RichText::new(why)
            .size(SMALL_PT)
            .color(color::error()),
    );
}

/// The slot at a [`refusable_field`]'s right end that holds its warning glyph.
pub(in crate::ui) const REFUSAL_SLOT_W: f32 = 22.0;

/// A [`text_field`] that can be refused: while `refused` holds a reason, the
/// field wears the error ring and, inside its right end, the warning glyph in
/// the error colour, which says the reason under the pointer. Kept inside the
/// field so a row holding it beside other controls keeps its width.
pub fn refusable_field(
    ui: &mut egui::Ui,
    size: egui::Vec2,
    text: &mut String,
    hint: &str,
    refused: Option<&str>,
) -> egui::Response {
    refusable_field_at(ui, size, text, hint, refused).0
}

/// [`refusable_field`], with the screen x its text starts at: the field's
/// inset less how far a text wider than the field has scrolled, which
/// [`field_underline`] measures from.
pub fn refusable_field_at(
    ui: &mut egui::Ui,
    size: egui::Vec2,
    text: &mut String,
    hint: &str,
    refused: Option<&str>,
) -> (egui::Response, f32) {
    let pt = Scale::of(size.y).text_pt();
    let font = egui::FontId::proportional(pt);
    let frame = edit_frame(ui, &font, size.y - FIELD_BORDER_H, FIELD_PAD_X);
    let mut row = field_frame().inner_margin(0);
    if refused.is_some() {
        row = row.stroke(refused_stroke());
    }
    framed_row(ui, size, row, refused.is_none(), |ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let room = match refused {
            Some(_) => ui.available_width() - REFUSAL_SLOT_W,
            None => f32::INFINITY,
        };
        let out = frame.show(
            ui,
            room,
            egui::TextEdit::singleline(text)
                .font(font)
                .text_color_opt(refused.map(|_| color::error()))
                .hint_text(egui::RichText::new(hint).size(pt)),
        );
        let edit = (out.response.response, out.galley_pos.x);
        if let Some(why) = refused {
            let (slot, glyph) = ui.allocate_exact_size(
                egui::vec2(REFUSAL_SLOT_W, size.y - FIELD_BORDER_H),
                egui::Sense::hover(),
            );
            ui.painter().text(
                slot.center(),
                egui::Align2::CENTER_CENTER,
                icon::WARNING,
                theme::icon_font(CONTROL_GLYPH_PT),
                color::error(),
            );
            glyph.on_hover_text(why);
        }
        edit
    })
}

/// The width of a [`secret_field`]'s eye button, with the gap before it.
const SECRET_EYE_W: f32 = 26.0;
/// The eye button's own box.
const SECRET_EYE_BOX: f32 = 22.0;

/// A [`text_field`] for a secret — a token or an API key — masked unless `shown`,
/// with the eye / eye-slash button at its end that flips `shown` (`tips` are its
/// two tooltips, show then hide). The Figma import's token and Settings' photo
/// keys are this one field.
pub fn secret_field(
    ui: &mut egui::Ui,
    size: egui::Vec2,
    text: &mut String,
    shown: &mut bool,
    hint: &str,
    tips: (&str, &str),
) -> egui::Response {
    let pt = Scale::of(size.y).text_pt();
    field_row(ui, size, |ui| {
        // The eye's slot counts this gap: the caller's spacing would push the row
        // past `size` and widen whatever holds it.
        ui.spacing_mut().item_spacing.x = SECRET_EYE_W - SECRET_EYE_BOX;
        let font = egui::FontId::proportional(pt);
        let pad = edit_frame(ui, &font, size.y - FIELD_BORDER_H, 0.0);
        let edit = pad.add(
            ui,
            ui.available_width() - SECRET_EYE_W,
            egui::TextEdit::singleline(text)
                .password(!*shown)
                .font(font)
                .hint_text(egui::RichText::new(hint).size(pt)),
        );
        lead_focuses(ui, &edit);
        let glyph = if *shown { icon::EYE_SLASH } else { icon::EYE };
        if icon_button(ui, glyph, SECRET_EYE_BOX, 14.0, false, true)
            .on_hover_text(if *shown { tips.1 } else { tips.0 })
            .clicked()
        {
            *shown = !*shown;
        }
        edit
    })
}

/// Typing focus: the `accent_700` hairline on a text entry's own edge while it
/// holds focus, however it got it. Every field a person types in wears it —
/// value, text, search, rename — painted after the field, over its own hairline;
/// a [`label_edit`], which has no edge, shows its caret instead.
pub fn typing_edge(ui: &egui::Ui, rect: egui::Rect) {
    ui.painter().rect_stroke(
        rect,
        egui::CornerRadius::same(BUTTON_R),
        egui::Stroke::new(1.0, color::accent_700()),
        egui::StrokeKind::Inside,
    );
}

/// The side of a [`search_box`]'s clear button, and its inset from the field's
/// right edge.
pub(in crate::ui) const SEARCH_CLEAR: f32 = 20.0;
pub(in crate::ui) const SEARCH_CLEAR_INSET: f32 = 4.0;
/// The air between a [`search_box`]'s magnifier and its text: the theme's
/// `item_spacing.x`, set by the box itself so it is the same in every caller,
/// whatever spacing the caller's `Ui` holds.
const SEARCH_GLYPH_GAP: f32 = GLYPH_TEXT_GAP;

/// The one search field, in a panel, a dialog or at the head of a dropdown's
/// list: [`text_field`]'s ground and [`typing_edge`], a faint magnifier before
/// the text and, once it holds something, a clear button after it. A press on
/// the magnifier focuses the field too; a press on the clear button empties it,
/// keeps the keyboard in it and reports the edit as changed.
pub fn search_box(
    ui: &mut egui::Ui,
    size: egui::Vec2,
    text: &mut String,
    hint: &str,
    id: egui::Id,
) -> egui::Response {
    search_box_scoped(ui, size, text, hint, id, None).0
}

/// A [`search_box`] narrowed to a scope: `chip` (a glyph, a word and its ✕'s
/// tooltip) sits after the magnifier as a [`scope_chip`]. Answers the edit and
/// whether the ✕ was pressed, which widens the search; `None` is the plain box.
pub fn search_box_scoped(
    ui: &mut egui::Ui,
    size: egui::Vec2,
    text: &mut String,
    hint: &str,
    id: egui::Id,
    chip: Option<(&str, &str, &str)>,
) -> (egui::Response, bool) {
    let mut widened = false;
    let scale = Scale::of(size.y);
    let pt = scale.text_pt();
    let font = egui::FontId::proportional(pt);
    let frame = edit_frame(ui, &font, size.y - FIELD_BORDER_H, FIELD_PAD_X).left(0.0);
    // The row paints the typing edge (`framed_row`).
    field_row_inset(ui, size, FIELD_PAD_X, 0.0, |ui| {
        ui.spacing_mut().item_spacing.x = SEARCH_GLYPH_GAP;
        // Registered first, so the edit above it wins its own area and this
        // takes only the lead's: the inset and the magnifier, as `lead_focuses`
        // reaches them, with the edit's I-beam. The bare `CLICK` flag:
        // `Sense::click()` adds `FOCUSABLE`, a tab stop in front of the edit.
        let lead = ui.max_rect().with_min_x(ui.max_rect().left() - FIELD_PAD_X);
        let row = ui
            .interact(lead, id.with("row"), egui::Sense::CLICK)
            .on_hover_cursor(egui::CursorIcon::Text);
        ui.label(theme::icon_text(
            icon::MAGNIFYING_GLASS,
            scale.glyph_pt(),
            theme::text::faint(),
        ));
        if let Some((glyph, label, tip)) = chip {
            widened = scope_chip(ui, glyph, label, Some(tip)).is_some_and(|x| x.clicked());
        }
        // The edit stops short of the clear button rather than lying under it, so
        // the text never runs beneath the ✕ and the pointer there is an arrow.
        // Laid out from the right, the ✕ first, so the edit fills what is left
        // and the row is as wide with the ✕ as without it.
        let clearable = !text.is_empty();
        let (mut edit, cleared) = ui
            .with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let cleared = clearable && {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.add_space(SEARCH_CLEAR_INSET);
                    field_clear(ui, size.y)
                };
                let edit = frame.add(
                    ui,
                    f32::INFINITY,
                    egui::TextEdit::singleline(text)
                        .id(id)
                        .font(font)
                        .hint_text(egui::RichText::new(hint).size(pt)),
                );
                (edit, cleared)
            })
            .inner;
        if row.clicked() {
            edit.request_focus();
        }
        if cleared {
            text.clear();
            edit.mark_changed();
            edit.request_focus();
            // The edit was drawn holding the old text.
            ui.ctx().request_repaint();
        }
        if widened {
            edit.request_focus();
        }
        (edit, widened)
    })
}

/// The chip that names a search's scope inside its field: the accent-washed
/// glyph and word of the command palette's *Layers* and *Documents*, and a
/// project in the library's search. The player's mode picked by width wears it
/// too. `close` adds a ✕ with that tooltip, whose
/// response is returned; without one the answer is `None`.
pub fn scope_chip(
    ui: &mut egui::Ui,
    glyph: &str,
    label: &str,
    close: Option<&str>,
) -> Option<egui::Response> {
    let closable = close.is_some();
    const PAD: f32 = 7.0;
    const GLYPH: f32 = 12.0;
    const GAP: f32 = 5.0;
    let font = egui::FontId::proportional(SMALL_PT);
    let galley = ui
        .painter()
        .layout_no_wrap(label.into(), font, color::accent_100());
    let close_w = if closable { GLYPH + GAP } else { 0.0 };
    let size = egui::vec2(PAD + GLYPH + GAP + galley.size().x + close_w + PAD, 20.0);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::empty());
    let p = ui.painter();
    p.rect(
        rect,
        egui::CornerRadius::same(BUTTON_R),
        color::accent_a(56),
        egui::Stroke::new(1.0, color::accent_a(128)),
        egui::StrokeKind::Inside,
    );
    p.text(
        egui::pos2(rect.left() + PAD + GLYPH / 2.0, rect.center().y),
        egui::Align2::CENTER_CENTER,
        glyph,
        theme::icon_font(GLYPH),
        color::accent_100(),
    );
    let text_x = rect.left() + PAD + GLYPH + GAP;
    let text_w = galley.size().x;
    p.galley(
        egui::pos2(text_x, rect.center().y - galley.size().y / 2.0),
        galley,
        color::accent_100(),
    );
    let tip = close?;
    let x = egui::Rect::from_center_size(
        egui::pos2(text_x + text_w + GAP + GLYPH / 2.0, rect.center().y),
        egui::Vec2::splat(GLYPH + 2.0),
    );
    let resp = ui.interact(
        x,
        ui.scope_id().with(("scope-chip-x", label)),
        egui::Sense::CLICK,
    );
    ui.painter().text(
        x.center(),
        egui::Align2::CENTER_CENTER,
        icon::X,
        theme::icon_font(GLYPH - 2.0),
        match resp.hovered() {
            true => color::text(),
            false => color::accent_200(),
        },
    );
    Some(resp.on_hover_text(tip))
}

/// The ✕ that empties a field `field_h` tall, at its end: a [`search_box`]'s
/// and a file field's. A hover ground and an arrow pointer, no tab stop.
/// Whether it was pressed.
pub fn field_clear(ui: &mut egui::Ui, field_h: f32) -> bool {
    let side = SEARCH_CLEAR.min(field_h - 8.0);
    let glyph = Scale::of(field_h).glyph_pt() - 2.0;
    ui.spacing_mut().item_spacing.x = 0.0;
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(side, side), egui::Sense::CLICK);
    let hovered = resp.hovered();
    if hovered {
        ui.painter()
            .rect_filled(rect, egui::CornerRadius::same(BUTTON_R), color::hover());
        ui.ctx().set_cursor_icon(egui::CursorIcon::Default);
    }
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        icon::X,
        theme::icon_font(glyph),
        match hovered {
            true => color::text(),
            false => theme::text::dim(),
        },
    );
    resp.on_hover_text("Clear").clicked()
}

/// The inset of an [`inline_edit`]'s text from its rect's left edge; a caller
/// places the rect this far left of where the label it replaces was drawn.
pub const INLINE_EDIT_PAD_X: f32 = 6.0;

/// A rename field laid over a list row or card (a document card, a version): the
/// field ground filling `rect`, the row's own height rather than [`CONTROL_H`],
/// text at [`CONTROL_PT`], and [`typing_edge`] while it holds focus.
pub fn inline_edit(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    text: &mut String,
    id: egui::Id,
) -> egui::Response {
    paint_inline_ground(ui, rect);
    let resp = label_edit(ui, rect, text, id);
    if resp.has_focus() {
        typing_edge(ui, rect);
    }
    resp
}

/// An [`inline_edit`]'s ground over `rect`, for a field composed around its own
/// entry. Under test it notes `rect`, which `control_audit` reads as a ground off
/// the height scale by design (`inline_grounds`).
pub fn paint_inline_ground(ui: &egui::Ui, rect: egui::Rect) {
    ui.painter()
        .rect_filled(rect, egui::CornerRadius::same(BUTTON_R), color::field());
    #[cfg(test)]
    ui.ctx().data_mut(|d| {
        d.get_temp_mut_or_default::<Vec<egui::Rect>>(inline_grounds_id())
            .push(rect);
    });
}

#[cfg(test)]
fn inline_grounds_id() -> egui::Id {
    egui::Id::unique("ui-inline-grounds")
}

/// The rects [`paint_inline_ground`] painted since [`forget_inline_grounds`].
#[cfg(test)]
pub(crate) fn inline_grounds(ctx: &egui::Context) -> Vec<egui::Rect> {
    ctx.data(|d| d.get_temp::<Vec<egui::Rect>>(inline_grounds_id()))
        .unwrap_or_default()
}

/// Empty [`inline_grounds`]' list, before a frame whose grounds are read.
#[cfg(test)]
pub(crate) fn forget_inline_grounds(ctx: &egui::Context) {
    ctx.data_mut(|d| d.remove_temp::<Vec<egui::Rect>>(inline_grounds_id()));
}

/// [`inline_edit`] with no ground and no edge: the label itself turns editable
/// where it was drawn, caret and selection only. For a name typed over in place
/// in a tree (the layers' and pages' rows), where a field would cover the row.
/// The label must be drawn at [`CONTROL_PT`] for the text not to move.
pub fn label_edit(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    text: &mut String,
    id: egui::Id,
) -> egui::Response {
    label_edit_set(ui, rect, text, id, CONTROL_PT, egui::Align::Min)
}

/// [`label_edit`] over a label drawn at `pt` and set to `align` inside the
/// inset: a chart data cell, whose numbers stand against its right edge.
pub fn label_edit_set(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    text: &mut String,
    id: egui::Id,
    pt: f32,
    align: egui::Align,
) -> egui::Response {
    let font = egui::FontId::proportional(pt);
    let frame = edit_frame(ui, &font, rect.height(), INLINE_EDIT_PAD_X);
    ui.put(
        rect,
        frame
            .on(egui::TextEdit::singleline(text))
            .id(id)
            .desired_width(rect.width() - INLINE_EDIT_PAD_X * 2.0)
            .align(egui::Align2([align, egui::Align::Center]))
            .font(font),
    )
}

/// The frame a frameless `TextEdit` in a field row takes, for a row whose content
/// is `h` tall, with `x` on either side for a row whose own inset is zero. The
/// edit fills the row's height and its line sits on the row's centre, where the
/// labels and glyphs beside it sit; the padding is the edit's, so a press
/// anywhere on that height focuses it and the pointer is an I-beam there. With
/// `Frame::NONE` the edit is one line tall and the bands above and below it are
/// dead.
pub fn edit_frame(ui: &egui::Ui, font: &egui::FontId, h: f32, x: f32) -> EditFrame {
    let row = ui.fonts_mut(|f| f.row_height(font));
    // Rounded down: a point over `h` would grow the row.
    let y = ((h - row).max(0.0) / 2.0).floor() as i8;
    EditFrame {
        frame: egui::Frame::NONE.inner_margin(egui::Margin {
            left: x as i8,
            right: x as i8,
            top: y,
            bottom: y,
        }),
        h,
    }
}

/// An [`edit_frame`]: whole-point padding, the same above and below the line, and
/// the row height it was made for.
///
/// A line is not whole points, so the padding alone leaves the edit short of the
/// row, and padding uneven by a point puts the line half a point off the row's
/// centre. So the edit is always stretched over a box of the row's height, with
/// its line centred in it: [`Self::show`] lays that box in a row, and
/// [`Self::on`] is for an edit `put` or `place`d over a box already.
#[derive(Clone, Copy, Debug)]
pub struct EditFrame {
    frame: egui::Frame,
    h: f32,
}

impl EditFrame {
    /// The inset before the text, for a row whose lead (a glyph, a prefix) is
    /// part of the edit.
    pub fn left(mut self, x: f32) -> Self {
        self.frame.inner_margin.left = x as i8;
        self
    }

    /// The inset after the text.
    pub fn right(mut self, x: f32) -> Self {
        self.frame.inner_margin.right = x as i8;
        self
    }

    /// `edit` in this frame, its line centred in the box it is stretched over.
    pub fn on<'t>(self, edit: egui::TextEdit<'t>) -> egui::TextEdit<'t> {
        edit.frame(self.frame).align(egui::Align2::LEFT_CENTER)
    }

    /// A one-line edit of `text` in this frame: the entry a composed field row
    /// lays inside the ground and typing edge it paints itself (a hex entry, a
    /// glyph-led field, a field with toggles at its end).
    pub fn single_line<'t>(self, text: &'t mut dyn egui::TextBuffer) -> egui::TextEdit<'t> {
        self.on(egui::TextEdit::singleline(text))
    }

    /// `edit` in this frame, laid in `ui` over a box `w` wide (at most what is
    /// left) and the row's height.
    pub fn show(
        self,
        ui: &mut egui::Ui,
        w: f32,
        edit: egui::TextEdit<'_>,
    ) -> egui::text_edit::TextEditOutput {
        let size = egui::vec2(w.min(ui.available_width()), self.h);
        let stretch = egui::Layout::centered_and_justified(egui::Direction::TopDown);
        ui.allocate_ui_with_layout(size, stretch, |ui| {
            self.on(edit).desired_width(size.x).show(ui)
        })
        .inner
    }

    /// [`Self::show`]'s response.
    pub fn add(self, ui: &mut egui::Ui, w: f32, edit: egui::TextEdit<'_>) -> egui::Response {
        self.show(ui, w, edit).response.response
    }
}

/// A colour's typed entry inside a paint row the caller grounds: `w` wide
/// ([`HEX_FIELD_W`] for a hex), the row `h` tall, cut at [`COLOUR_CHAR_LIMIT`].
pub fn hex_edit(ui: &mut egui::Ui, w: f32, h: f32, text: &mut String) -> egui::Response {
    let font = egui::FontId::proportional(CONTROL_PT);
    let pad = edit_frame(ui, &font, h - FIELD_BORDER_H, 0.0);
    let edit = pad
        .single_line(text)
        .char_limit(COLOUR_CHAR_LIMIT)
        .font(font);
    pad.add(ui, w, edit)
}

/// How many characters a colour field accepts: room for any CSS colour anyone
/// pastes (`crate::colour_text`), since a field that refuses to hold one refuses
/// the paste outright.
pub const COLOUR_CHAR_LIMIT: usize = 64;

/// Whether a text field's edit has ended and is meant to be kept: the frame it
/// lost focus, unless `Escape` is what took the focus away.
///
/// egui does not revert a `TextEdit` on `Escape`; it hands back what was typed and
/// surrenders focus, so `resp.lost_focus()` alone would apply the edit. It reads
/// the key because `Escape` clears focus in `Memory::begin_pass`: only the frame
/// `lost_focus()` fires still has the press. Numeric fields use
/// `app::MastikApp::edit_valve` instead; this is a text field's share of that rule
/// (`inspector::paint_list::paint_hex_field_tests::escape_abandons_a_typed_hex_instead_of_committing_it`).
pub fn defocus_commits(resp: &egui::Response) -> bool {
    resp.lost_focus() && !resp.ctx.input(|i| i.key_pressed(egui::Key::Escape))
}

/// A text field's typed, uncommitted text, kept from pass to pass: the layer
/// it is for (`key`), the text, and why a commit was refused, if one was. It
/// lives only while its field is drawn: a field that stops being drawn (the
/// selection moved on mid-typing) never reports losing focus, so a draft that
/// missed a pass is gone rather than shown later as if saved. A refused one
/// stays until it is fixed or `Escape` drops it.
#[derive(Clone, Debug)]
pub struct Draft<K, R = ()> {
    pub key: K,
    pub text: String,
    pub refused: Option<R>,
    seen: u64,
}

impl<K: PartialEq + Copy, R> Draft<K, R> {
    /// A draft for `key` holding `text`, seen this pass.
    pub fn new(ctx: &egui::Context, key: K, text: String) -> Self {
        Self {
            key,
            text,
            refused: None,
            seen: ctx.cumulative_pass_nr(),
        }
    }

    /// This draft with its commit refused for `why`.
    pub fn refuse(self, why: R) -> Self {
        Self {
            refused: Some(why),
            ..self
        }
    }

    /// The draft in `slot` for `key` when it is still live, marked seen this
    /// pass. Its field calls this every pass it is drawn; a draft that missed
    /// one, refused aside, is dropped from `slot` whichever field asks.
    pub fn live<'a>(
        slot: &'a mut Option<Self>,
        ctx: &egui::Context,
        key: K,
    ) -> Option<&'a mut Self> {
        let pass = ctx.cumulative_pass_nr();
        if slot
            .as_ref()
            .is_some_and(|d| d.refused.is_none() && d.seen + 1 < pass)
        {
            *slot = None;
        }
        match slot {
            Some(d) if d.key == key => {
                d.seen = pass;
                Some(d)
            }
            _ => None,
        }
    }

    /// The text field's side of a draft in `slot`, after the field `resp`
    /// drew `text` for `key`: typing (or focusing with no draft held) keeps a
    /// draft, and a committing defocus takes it out as the text to commit.
    /// `Escape` drops it. A caller that refuses the text puts it back refused.
    pub fn follow(
        slot: &mut Option<Self>,
        resp: &egui::Response,
        key: K,
        text: &str,
    ) -> Option<String> {
        let held = slot.as_ref().is_some_and(|d| d.key == key);
        // Typing only keeps the draft; the commit is the defocus below.
        // valve-gate-not-a-commit
        if resp.changed() || (resp.gained_focus() && !held) {
            *slot = Some(Self::new(&resp.ctx, key, text.to_owned()));
        }
        if !resp.lost_focus() {
            return None;
        }
        // Taken before `defocus_commits`, so `Escape` drops it too.
        let draft = slot.take().filter(|d| d.key == key)?;
        defocus_commits(resp).then_some(draft.text)
    }
}

/// Select the whole of a hex field the moment it takes focus, so typing replaces
/// the colour (as `DragValue` does; a plain `TextEdit` drops a caret). Call with
/// the field's own response: stored after the field has run, it takes effect next
/// frame and overwrites the focusing click's caret.
pub fn select_all_on_focus(ui: &egui::Ui, resp: &egui::Response, text: &str) {
    if resp.gained_focus() {
        select_all(ui, resp, text);
    }
}

/// Select all of the text field `resp`'s `text` now — for a field given focus
/// by code, which [`select_all_on_focus`] does not see gain it.
pub fn select_all(ui: &egui::Ui, resp: &egui::Response, text: &str) {
    let mut state = egui::TextEdit::load_state(ui.ctx(), resp.id).unwrap_or_default();
    state
        .cursor
        .set_char_range(Some(egui::text::CCursorRange::two(
            egui::text::CCursor::default(),
            egui::text::CCursor::new(text.chars().count()),
        )));
    state.store(ui.ctx(), resp.id);
}

#[cfg(test)]
mod text_area_tests {
    use super::*;

    /// A `text_area` grows with its lines up to `max_rows`, then scrolls.
    /// flip: `text_area` without its scroll area's `max_height` → fails at the cap.
    #[test]
    fn a_text_area_stops_growing_at_its_last_row() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let height = |lines: usize| {
            let mut text = vec!["line"; lines].join("\n");
            let mut h = 0.0;
            for _ in 0..3 {
                let _ = ctx.run_ui(Default::default(), |ui| {
                    let mut area = TextArea::new("", 2);
                    area.bare = true;
                    area.id = Some(egui::Id::unique(("area", lines)));
                    let top = ui.cursor().top();
                    text_area(ui, &mut text, area);
                    h = ui.cursor().top() - top;
                });
            }
            h
        };
        assert!(height(6) > height(3), "it grows with its lines");
        let row = laid_line(&ctx);
        let cap = TEXT_AREA_MAX_ROWS as f32 * row;
        let long = height(40);
        assert!(
            long <= cap + ctx.global_style().spacing.item_spacing.y + 0.5,
            "40 lines stop at {TEXT_AREA_MAX_ROWS} rows: {long} vs {cap}"
        );
        assert!(long > cap - row, "and fill them: {long} vs {cap}");
    }

    /// A field capped at its own rows, short of egui's 64pt scrolled minimum,
    /// keeps its height once its text overflows the cap.
    /// flip: `text_area` without `min_scrolled_height` → fails at "held".
    #[test]
    fn a_short_capped_text_area_holds_its_height_past_the_cap() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let height = |lines: usize| {
            let mut text = vec!["line"; lines].join("\n");
            let mut h = 0.0;
            for _ in 0..3 {
                let _ = ctx.run_ui(Default::default(), |ui| {
                    let mut area = TextArea::new("hint", 3);
                    area.max_rows = 3;
                    area.id = Some(egui::Id::unique(("capped", lines)));
                    let top = ui.cursor().top();
                    text_area(ui, &mut text, area);
                    h = ui.cursor().top() - top;
                });
            }
            h
        };
        let full = height(3);
        assert!(
            full < 64.0,
            "the cap is under egui's minimum, or this pins nothing: {full}"
        );
        for lines in [4, 6, 12] {
            assert_eq!(height(lines), full, "held at {lines} lines");
        }
    }

    /// A laid-out line's height at the control size, as `text_area` measures it.
    fn laid_line(ctx: &egui::Context) -> f32 {
        let font = egui::FontId::proportional(CONTROL_PT);
        ctx.fonts_mut(|f| f.layout_no_wrap("x".into(), font, egui::Color32::PLACEHOLDER))
            .size()
            .y
    }

    /// A framed `text_area` of three rows keeps its height until a fourth line,
    /// and writes its first line at the top of the field, not its middle.
    /// flip: `text_area` sizing its rows by the font's row height → fails at
    /// "three lines fit"; its edit centred vertically → fails at "at the top".
    #[test]
    fn a_framed_text_area_holds_its_rows_with_its_text_on_top() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let probe = |lines: usize| {
            let mut text = vec!["line"; lines].join("\n");
            let (mut h, mut field_top, mut ink_top) = (0.0, 0.0, f32::INFINITY);
            for _ in 0..3 {
                let out = ctx.run_ui(Default::default(), |ui| {
                    let mut area = TextArea::new("hint", 3);
                    area.id = Some(egui::Id::unique(("framed", lines)));
                    let top = ui.cursor().top();
                    field_top = text_area(ui, &mut text, area).rect.top();
                    h = ui.cursor().top() - top;
                });
                ink_top = out
                    .shapes
                    .iter()
                    .filter_map(|c| match &c.shape {
                        egui::Shape::Text(t) => Some(t.pos.y),
                        _ => None,
                    })
                    .fold(f32::INFINITY, f32::min);
            }
            (h, ink_top - field_top)
        };
        let (empty, _) = probe(0);
        let (one, one_ink) = probe(1);
        let (three, _) = probe(3);
        let (four, _) = probe(4);
        assert_eq!(empty, one, "the hint and a line are one height");
        assert_eq!(
            one, three,
            "three lines fit its three rows: {one} vs {three}"
        );
        assert!(four > three, "a fourth grows it: {four} vs {three}");
        assert!(
            one_ink < laid_line(&ctx),
            "one line sits at the top of three rows: {one_ink} below the edit's top"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::test_support::{CARD, H, grounds, press};

    /// An `edit_frame`d edit fills its row's height with its line on the row's
    /// centre, both shown in a field row beside a label and `put` over a box.
    ///
    /// flip: `edit_frame` padding one point more below the line than above, or
    /// `EditFrame::on` without its centred `align` → fails at the row's line.
    #[test]
    fn an_edit_frames_line_sits_on_the_rows_centre() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        // At 2× a half point is a whole pixel, so the edit's own rounding of its
        // line to the pixel grid leaves a half-point error in place to be seen.
        ctx.set_pixels_per_point(2.0);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let font = egui::FontId::proportional(CONTROL_PT);
        let boxed = egui::Rect::from_min_size(egui::pos2(10.0, 100.0), egui::vec2(200.0, 22.0));
        let (mut row, mut put) = (None, None);
        let out = ctx.run_ui(Default::default(), |ui| {
            let (mut a, mut b) = ("In a row".to_string(), "In a box".to_string());
            field_row(ui, egui::vec2(200.0, CONTROL_H), |ui| {
                ui.label(egui::RichText::new("Label").font(font.clone()));
                let pad = edit_frame(ui, &font, CONTROL_H - FIELD_BORDER_H, 0.0);
                row = Some(pad.add(
                    ui,
                    f32::INFINITY,
                    egui::TextEdit::singleline(&mut a).font(font.clone()),
                ));
            });
            let pad = edit_frame(ui, &font, boxed.height(), 0.0);
            put = Some(
                ui.put(
                    boxed,
                    pad.on(egui::TextEdit::singleline(&mut b))
                        .font(font.clone()),
                ),
            );
        });
        let mid = |want: &str| drawn_text(&out, want).center().y;
        assert!(
            (mid("In a row") - mid("Label")).abs() < 0.01,
            "row: {} against the label's {}",
            mid("In a row"),
            mid("Label")
        );
        let line = drawn_text(&out, "In a box").height();
        let want = drawn_centre(boxed.center().y, line, out.pixels_per_point);
        assert!(
            (mid("In a box") - want).abs() < 0.01,
            "box: {} against {want}",
            mid("In a box"),
        );
        assert_eq!(
            put.expect("the box drew").rect,
            boxed,
            "the edit takes the whole box"
        );
        assert_eq!(
            row.expect("the row drew").rect.height(),
            CONTROL_H - FIELD_BORDER_H,
            "the edit takes the row's whole height"
        );
    }

    /// **A text field takes a press anywhere on its height**, not only on its
    /// line of text, and shows the I-beam there.
    ///
    /// flip: `text_field` giving its edit `Frame::NONE` rather than `edit_frame`
    /// → fails at the edit spanning the row (one 15-point line in 26).
    #[test]
    fn a_text_field_takes_a_press_on_its_whole_height() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut text = String::new();
        let mut pass = |events: Vec<egui::Event>| {
            let mut field = None;
            let out = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    let resp = text_field(ui, egui::vec2(200.0, CONTROL_H), &mut text, "Name");
                    field = Some((resp.rect, resp.has_focus()));
                },
            );
            let (rect, focused) = field.expect("drawn");
            (rect, focused, out.platform_output.cursor_icon)
        };
        let (rect, ..) = pass(Vec::new());
        assert!(
            rect.height() >= CONTROL_H - FIELD_BORDER_H - 0.5,
            "the edit spans the row: {rect:?}"
        );
        // Three points under the hairline, well above the line of text.
        let at = egui::pos2(rect.left() + 30.0, rect.top() + 3.0);
        for _ in 0..3 {
            pass(vec![egui::Event::PointerMoved(at)]);
        }
        let (.., icon) = pass(vec![egui::Event::PointerMoved(at)]);
        assert_eq!(icon, egui::CursorIcon::Text);
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        pass(vec![button(true)]);
        pass(vec![button(false)]);
        let (_, focused, _) = pass(Vec::new());
        assert!(focused, "the press focused the field");
    }

    /// A press on a glyph field's or a colour field's lead — the inset and the
    /// glyph or chip — focuses its edit, as one in a text field's inset does.
    /// flip: `lead_focuses` doing nothing → fails at "the glyph's lead".
    #[test]
    fn a_press_on_a_fields_lead_focuses_it() {
        for kind in ["the glyph's lead", "the chip's lead"] {
            let ctx = crate::theme::test_context();
            crate::theme::install(&ctx);
            let mut text = String::new();
            let mut pass = |events: Vec<egui::Event>| {
                let mut field = None;
                let _ = ctx.run_ui(
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        let size = egui::vec2(200.0, CONTROL_H);
                        let resp = match kind {
                            "the glyph's lead" => {
                                let glyph = GlyphField::new(icon::MAGNIFYING_GLASS, "Address");
                                text_field_glyph(ui, size, &mut text, glyph).0
                            }
                            _ => colour_text_field(ui, size, &mut text, egui::Color32::RED),
                        };
                        field = Some((resp.rect, resp.has_focus()));
                    },
                );
                field.expect("drawn")
            };
            let (rect, _) = pass(Vec::new());
            // Three points in from the field's hairline, left of the edit.
            let at = egui::pos2(rect.left() - 6.0, rect.center().y);
            for _ in 0..3 {
                pass(vec![egui::Event::PointerMoved(at)]);
            }
            let button = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            pass(vec![button(true)]);
            pass(vec![button(false)]);
            let (_, focused) = pass(Vec::new());
            assert!(focused, "{kind}");
        }
    }

    /// A search box's inset left of its magnifier shows the I-beam and focuses
    /// the edit, as a text field's does.
    /// flip: `search_box_scoped`'s row sensing only its content rect → fails at
    /// "the inset's I-beam".
    #[test]
    fn a_press_on_a_search_boxs_inset_focuses_it() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut text = String::new();
        let id = egui::Id::unique("search-inset");
        let mut pass = |events: Vec<egui::Event>| {
            let mut field = None;
            let out = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    let left = ui.cursor().min.x;
                    let resp = search_box(ui, egui::vec2(200.0, CONTROL_H), &mut text, "Find", id);
                    field = Some((left, resp.rect.center().y, resp.has_focus()));
                },
            );
            let (left, y, focused) = field.expect("drawn");
            (left, y, focused, out.platform_output.cursor_icon)
        };
        let (left, y, ..) = pass(Vec::new());
        // Four points in from the field's hairline, before the magnifier.
        let at = egui::pos2(left + 4.0, y);
        let mut cursor = egui::CursorIcon::Default;
        for _ in 0..3 {
            cursor = pass(vec![egui::Event::PointerMoved(at)]).3;
        }
        assert_eq!(cursor, egui::CursorIcon::Text, "the inset's I-beam");
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        pass(vec![button(true)]);
        pass(vec![button(false)]);
        assert!(pass(Vec::new()).2, "focused");
    }

    /// A refused field keeps its row's width, its edit shortened by the slot
    /// that draws the warning glyph inside its right end.
    /// flip: `refusable_field` giving the edit the whole row when refused →
    /// fails at "the row's width", the glyph's slot pushed past it.
    #[test]
    fn a_refused_field_says_why_inside_its_own_width() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut text = "Fadion".to_string();
        let mut seen = None;
        let out = ctx.run_ui(Default::default(), |ui| {
            let left = ui.cursor().min.x;
            let resp = refusable_field(
                ui,
                egui::vec2(200.0, CONTROL_H),
                &mut text,
                "",
                Some("Not a word expressions know"),
            );
            seen = Some((left, resp.rect, ui.min_rect()));
        });
        let (left, edit, row) = seen.expect("drawn");
        assert!(
            (row.width() - 200.0).abs() < 0.5,
            "the row's width: {row:?}"
        );
        assert!(
            edit.right() <= left + 200.0 - REFUSAL_SLOT_W + 0.5,
            "the edit leaves the glyph its slot: {edit:?}"
        );
        let glyph = out.shapes.iter().any(|s| match &s.shape {
            egui::Shape::Text(t) => {
                t.galley.job.text == icon::WARNING && t.pos.x > left + 200.0 - REFUSAL_SLOT_W
            }
            _ => false,
        });
        assert!(glyph, "the warning glyph inside the right end");
    }

    /// A refused field whose text is wider than it, scrolled to the caret at its
    /// end, underlines its fault under the glyphs drawn there, inside the field.
    /// flip: `field_underline` measuring from the field's inset rather than
    /// where the scrolled text starts → fails at "inside the field".
    #[test]
    fn a_scrolled_fields_fault_is_underlined_where_it_is_drawn() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut text = format!("{} + oops", "{checkout_total} * {discount} ".repeat(3));
        let fault = text.len() - 4..text.len();
        let mut drawn = None;
        let mut frame = |ctx: &egui::Context, text: &mut String| {
            ctx.run_ui(Default::default(), |ui| {
                let (resp, left) = refusable_field_at(
                    ui,
                    egui::vec2(160.0, CONTROL_H),
                    text,
                    "",
                    Some("Not a name"),
                );
                if !resp.has_focus() {
                    resp.request_focus();
                    let mut state =
                        egui::text_edit::TextEditState::load(ui.ctx(), resp.id).unwrap_or_default();
                    let end = egui::text::CCursor::new(text.chars().count());
                    state
                        .cursor
                        .set_char_range(Some(egui::text::CCursorRange::one(end)));
                    state.store(ui.ctx(), resp.id);
                }
                field_underline(ui, &resp, CONTROL_H, text, fault.clone(), left);
                drawn = Some(resp.rect);
            })
        };
        let mut out = frame(&ctx, &mut text);
        for _ in 0..4 {
            out = frame(&ctx, &mut text);
        }
        let field = drawn.expect("drawn");
        let line = out
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::LineSegment { points, stroke } if stroke.color == color::error() => {
                    Some(*points)
                }
                _ => None,
            })
            .expect("the underline");
        let (start, word) = out
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.job.text == text => Some((
                    t.pos.x + t.galley.rect.left(),
                    t.pos.x + t.galley.rect.right(),
                )),
                _ => None,
            })
            .expect("the text");
        assert!(start < field.left(), "fixture: the text scrolled: {start}");
        assert!(
            line[0].x >= field.left() && line[1].x <= field.right(),
            "inside the field: {line:?} in {field:?}"
        );
        assert!(
            (line[1].x - word).abs() < 2.0,
            "ends where the text does: {} vs {word}",
            line[1].x
        );
    }

    /// A search box holding text shows a clear button with an arrow pointer; a
    /// press on it empties the field, reports a change and keeps the keyboard.
    ///
    /// flip: `search_box` laying its row out left to right, so the edit takes the
    /// whole row before the ✕ → fails at the arrow pointer.
    #[test]
    fn a_search_box_clears_from_its_button() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let id = egui::Id::unique("search-clear-test");
        let mut text = "card".to_owned();
        let mut pass = |events: Vec<egui::Event>| {
            let mut seen = None;
            let out = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    let resp = search_box(ui, egui::vec2(200.0, CONTROL_H), &mut text, "Find", id);
                    seen = Some((resp.changed(), resp.has_focus(), text.clone()));
                },
            );
            let (changed, focused, now) = seen.expect("drawn");
            (changed, focused, now, out.platform_output.cursor_icon)
        };
        pass(Vec::new());
        ctx.memory_mut(|m| m.request_focus(id));
        pass(Vec::new());
        // The ✕ sits at the field's right, its inset in from the edge.
        let at = egui::pos2(
            200.0 - SEARCH_CLEAR_INSET - SEARCH_CLEAR / 2.0,
            CONTROL_H / 2.0,
        );
        for _ in 0..3 {
            pass(vec![egui::Event::PointerMoved(at)]);
        }
        let (.., icon) = pass(vec![egui::Event::PointerMoved(at)]);
        assert_eq!(icon, egui::CursorIcon::Default, "an arrow over the ✕");
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        pass(vec![button(true)]);
        let (changed, _, now, _) = pass(vec![button(false)]);
        assert_eq!(now, "", "the press emptied the field");
        assert!(changed, "and the caller heard it");
        let (_, focused, ..) = pass(Vec::new());
        assert!(focused, "the keyboard stays in the field");
    }

    /// A search box is as wide holding text, ✕ and all, as it is empty.
    ///
    /// flip: `search_box` laying its row out left to right, the edit sized short of
    /// the ✕ → fails at the width. Sizing the edit wrong inside the right-to-left
    /// row does not bite: the row spans the magnifier to the ✕ either way.
    #[test]
    fn a_search_box_keeps_its_width_when_the_clear_button_shows() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        // The painted ground: the row's allocation is `size` whatever its frame does.
        let width = |text: &str| {
            let mut text = text.to_owned();
            let mut out = None;
            for _ in 0..2 {
                out = Some(ctx.run_ui(Default::default(), |ui| {
                    let id = egui::Id::unique("search-width-test");
                    search_box(ui, egui::vec2(200.0, CONTROL_H), &mut text, "Find", id);
                }));
            }
            let field = color::field();
            out.expect("ran")
                .shapes
                .iter()
                .filter_map(|c| match &c.shape {
                    egui::Shape::Rect(r) if r.fill == field => Some(r.rect.width()),
                    _ => None,
                })
                .fold(0.0, f32::max)
        };
        let empty = width("");
        assert!(
            empty > 190.0,
            "fixture: the empty field fills its row, {empty}"
        );
        assert_eq!(width("card"), empty, "the ✕ costs the field no width");
    }

    /// A search box's hint stands as far from its magnifier in a `Ui` with no
    /// item spacing as in one with the theme's.
    ///
    /// flip: `search_box` not setting `SEARCH_GLYPH_GAP` → fails at "the same gap".
    #[test]
    fn a_search_boxs_text_keeps_its_gap_whatever_the_callers_spacing() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let gap = |spacing: Option<f32>| {
            let mut text = String::new();
            let mut out = None;
            for _ in 0..2 {
                out = Some(ctx.run_ui(Default::default(), |ui| {
                    if let Some(x) = spacing {
                        ui.spacing_mut().item_spacing.x = x;
                    }
                    let id = egui::Id::unique("search-gap-test");
                    search_box(ui, egui::vec2(200.0, CONTROL_H), &mut text, "Find", id);
                }));
            }
            let texts: Vec<(String, f32)> = out
                .expect("ran")
                .shapes
                .iter()
                .filter_map(|c| match &c.shape {
                    egui::Shape::Text(t) => Some((t.galley.text().to_owned(), t.pos.x)),
                    _ => None,
                })
                .collect();
            let at = |s: &str| {
                texts
                    .iter()
                    .find(|(t, _)| t == s)
                    .map(|(_, x)| *x)
                    .unwrap_or_else(|| panic!("{s:?} is drawn: {texts:?}"))
            };
            at("Find") - at(icon::MAGNIFYING_GLASS)
        };
        let themed = gap(None);
        assert!(
            themed > 10.0,
            "fixture: the hint is after the glyph, {themed}"
        );
        assert_eq!(gap(Some(0.0)), themed, "the same gap");
    }

    /// A colour typed into a hex field replaces the one there; driven with real events.
    #[test]
    fn a_hex_field_is_retyped_rather_than_inserted_into() {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let mut text = "6D8CD9".to_owned();
        let run = |events: Vec<egui::Event>, text: &mut String| {
            let mut rect = egui::Rect::NOTHING;
            let _ = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    let resp = ui.add(
                        egui::TextEdit::singleline(text)
                            .char_limit(COLOUR_CHAR_LIMIT)
                            .desired_width(62.0),
                    );
                    select_all_on_focus(ui, &resp, text);
                    rect = resp.rect;
                },
            );
            rect
        };
        let at = run(vec![], &mut text).center(); // learn the geometry
        run(
            vec![
                egui::Event::PointerMoved(at),
                press(at, true),
                press(at, false),
            ],
            &mut text,
        );
        // The selection is stored behind that frame's caret placement, so typing lands a frame later.
        run(vec![egui::Event::Text("F".to_owned())], &mut text);
        assert_eq!(
            text, "F",
            "typing into a focused hex field should replace the colour, not extend it"
        );
    }

    /// The ghost is the first name the text starts, ignoring case, and only one
    /// longer than the text.
    /// flip: `suggestion` without its length test → fails at the whole name.
    #[test]
    fn a_suggestion_is_the_first_longer_name_the_text_starts() {
        let names = ["haiku", "sonnet", "opus"];
        assert_eq!(suggestion("s", &names), Some(1));
        assert_eq!(suggestion("SO", &names), Some(1), "ignoring case");
        assert_eq!(suggestion("h", &names), Some(0));
        assert_eq!(
            suggestion("sonnet", &names),
            None,
            "a whole name offers nothing"
        );
        assert_eq!(suggestion("x", &names), None);
        assert_eq!(suggestion("", &names), None, "no text, no ghost");
        let open = ["opencode/claude-sonnet-5", "opencode/gpt-5"];
        assert_eq!(
            suggestion("openc", &open),
            Some(0),
            "the first in list order"
        );
        assert_eq!(suggestion("opencode/g", &open), Some(1));
    }

    /// One frame of a `suggest_field` over three names; answers the edit's rect.
    fn suggest_frame(
        ctx: &egui::Context,
        text: &mut String,
        events: Vec<egui::Event>,
    ) -> egui::Rect {
        let mut rect = egui::Rect::NOTHING;
        let _ = ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                // The app's own `Tab` handling, as a card holding it runs it.
                let _focus = KeyboardFocus::begin(ui.ctx(), false);
                hold_tab(ui);
                let names = ["haiku", "sonnet", "opus"];
                let size = egui::vec2(220.0, CONTROL_H);
                rect =
                    suggest_field(ui, size, text, "Its default", &names, "Suggested models").rect;
            },
        );
        rect
    }

    fn key_event(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    /// A focused `suggest_field` with `typed` typed into it, a frame settled.
    fn suggest_typed(ctx: &egui::Context, text: &mut String, typed: &str) -> Option<egui::Id> {
        theme::install(ctx);
        let at = suggest_frame(ctx, text, vec![]).center();
        let click = vec![
            egui::Event::PointerMoved(at),
            press(at, true),
            press(at, false),
        ];
        suggest_frame(ctx, text, click);
        if !typed.is_empty() {
            suggest_frame(ctx, text, vec![egui::Event::Text(typed.to_owned())]);
        }
        suggest_frame(ctx, text, vec![]);
        ctx.memory(|m| m.focused())
    }

    /// `Tab` fills the ghost, spelled as the name is, and keeps the focus; with
    /// nothing left to fill, `Tab` walks on.
    /// flip: `suggest_field` not calling `keep_tab` → fails at "filled": the
    /// surface's `KeyboardFocus` moves the focus before the field reads the key.
    #[test]
    fn tab_fills_the_ghost_and_keeps_the_focus() {
        let ctx = crate::theme::test_context();
        let mut text = String::new();
        let field = suggest_typed(&ctx, &mut text, "SO");
        assert!(field.is_some(), "the fixture: the click focused the field");
        assert_eq!(text, "SO");
        suggest_frame(
            &ctx,
            &mut text,
            vec![key_event(egui::Key::Tab, egui::Modifiers::NONE)],
        );
        assert_eq!(text, "sonnet", "filled, spelled as the name is");
        assert_eq!(ctx.memory(|m| m.focused()), field, "the focus stays");
        suggest_frame(&ctx, &mut text, vec![]);
        assert_eq!(ctx.memory(|m| m.focused()), field, "and settles there");
        suggest_frame(
            &ctx,
            &mut text,
            vec![key_event(egui::Key::Tab, egui::Modifiers::NONE)],
        );
        suggest_frame(&ctx, &mut text, vec![]);
        assert_eq!(text, "sonnet");
        assert_ne!(
            ctx.memory(|m| m.focused()),
            field,
            "a whole name: Tab walks on"
        );
    }

    /// `Alt+↓` opens the list lit on the value's row, `↓` moves the light and
    /// `Enter` takes it; `Escape` closes the list and keeps the text and focus.
    /// flip: drop the `Escape` arm of `suggest_field`'s open-list keys → fails at
    /// "Escape closes the list".
    #[test]
    fn the_list_is_driven_by_the_keys() {
        let ctx = crate::theme::test_context();
        let mut text = String::new();
        let field = suggest_typed(&ctx, &mut text, "");
        let list = |ctx: &egui::Context| {
            let id = field.expect("focused").with("list");
            ctx.data(|d| d.get_temp::<SuggestList>(id))
                .unwrap_or_default()
        };
        suggest_frame(
            &ctx,
            &mut text,
            vec![key_event(egui::Key::ArrowDown, egui::Modifiers::ALT)],
        );
        assert!(list(&ctx).open, "Alt+↓ opens it");
        assert_eq!(
            list(&ctx).lit,
            Some(0),
            "lit on the empty value's row, the hint's"
        );
        suggest_frame(
            &ctx,
            &mut text,
            vec![key_event(egui::Key::ArrowDown, egui::Modifiers::NONE)],
        );
        suggest_frame(
            &ctx,
            &mut text,
            vec![key_event(egui::Key::ArrowDown, egui::Modifiers::NONE)],
        );
        assert_eq!(list(&ctx).lit, Some(2));
        suggest_frame(
            &ctx,
            &mut text,
            vec![key_event(egui::Key::Enter, egui::Modifiers::NONE)],
        );
        suggest_frame(&ctx, &mut text, vec![]);
        assert_eq!(text, "sonnet", "Enter takes the lit row");
        assert!(!list(&ctx).open, "and closes the list");

        suggest_frame(
            &ctx,
            &mut text,
            vec![key_event(egui::Key::ArrowDown, egui::Modifiers::ALT)],
        );
        assert!(list(&ctx).open);
        suggest_frame(
            &ctx,
            &mut text,
            vec![key_event(egui::Key::Escape, egui::Modifiers::NONE)],
        );
        suggest_frame(&ctx, &mut text, vec![]);
        assert!(!list(&ctx).open, "Escape closes the list");
        assert_eq!(text, "sonnet", "and keeps the text");
        assert_eq!(ctx.memory(|m| m.focused()), field, "and the focus");
    }

    /// Opened from the keyboard on the chevron (`Tab` to it, `Space`), the list
    /// answers `↓` and `Escape`, which closes the list and goes no further.
    /// flip: `suggest_field` not focusing the edit when the chevron opens the
    /// list → fails at "↓ moves the light".
    #[test]
    fn the_chevron_opened_from_the_keyboard_hands_the_keys_to_the_list() {
        let ctx = crate::theme::test_context();
        let mut text = String::new();
        let field = suggest_typed(&ctx, &mut text, "");
        let list = |ctx: &egui::Context| {
            let id = field.expect("focused").with("list");
            ctx.data(|d| d.get_temp::<SuggestList>(id))
                .unwrap_or_default()
        };
        let none = egui::Modifiers::NONE;
        suggest_frame(&ctx, &mut text, vec![key_event(egui::Key::Tab, none)]);
        suggest_frame(&ctx, &mut text, vec![]);
        let chevron = ctx.memory(|m| m.focused());
        assert!(
            chevron.is_some() && chevron != field,
            "the fixture: Tab reached the chevron"
        );
        suggest_frame(&ctx, &mut text, vec![key_event(egui::Key::Space, none)]);
        suggest_frame(&ctx, &mut text, vec![]);
        assert!(list(&ctx).open, "Space opens it");
        assert_eq!(list(&ctx).lit, Some(0), "lit on the value's row");
        suggest_frame(&ctx, &mut text, vec![key_event(egui::Key::ArrowDown, none)]);
        assert_eq!(list(&ctx).lit, Some(1), "↓ moves the light");
        let mut escaped = false;
        let _ = ctx.run_ui(
            egui::RawInput {
                events: vec![key_event(egui::Key::Escape, none)],
                ..Default::default()
            },
            |ui| {
                let _focus = KeyboardFocus::begin(ui.ctx(), false);
                hold_tab(ui);
                let names = ["haiku", "sonnet", "opus"];
                let size = egui::vec2(220.0, CONTROL_H);
                suggest_field(
                    ui,
                    size,
                    &mut text,
                    "Its default",
                    &names,
                    "Suggested models",
                );
                // What a modal reads after its body, as Settings does.
                escaped = ui.input(|i| i.key_pressed(egui::Key::Escape));
            },
        );
        assert!(!list(&ctx).open, "Escape closes the list");
        assert!(!escaped, "and is spent there, so the card stays open");
    }

    /// Typing the start of a name draws the rest of it as a ghost after the text.
    /// flip: room for the ghost measured to `text_clip_rect` → fails at "the ghost
    /// is drawn": that rect hugs the text.
    #[test]
    fn typing_draws_the_ghost() {
        let ctx = crate::theme::test_context();
        let mut text = String::new();
        suggest_typed(&ctx, &mut text, "hai");
        assert_eq!(text, "hai", "the fixture: typed into the field");
        let out = ctx.run_ui(Default::default(), |ui| {
            let _focus = KeyboardFocus::begin(ui.ctx(), false);
            hold_tab(ui);
            let names = ["haiku", "sonnet", "opus"];
            let size = egui::vec2(220.0, CONTROL_H);
            suggest_field(
                ui,
                size,
                &mut text,
                "Its default",
                &names,
                "Suggested models",
            );
        });
        let texts: Vec<String> = out
            .shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Text(t) => Some(t.galley.text().to_owned()),
                _ => None,
            })
            .collect();
        assert!(
            texts.iter().any(|t| t == "ku"),
            "the ghost is drawn: {texts:?}"
        );
    }

    /// A paint row leaves exactly the eye button's width beside it and shares its baseline (`FIELD_BORDER_H`).
    #[test]
    fn a_paint_row_and_its_eye_fill_the_card_on_one_baseline() {
        const ROW_GAP: f32 = 6.0;
        let bs = grounds(|ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = ROW_GAP;
                let size = egui::vec2(ui.available_width() - H - ROW_GAP, H);
                field_row(ui, size, |ui| {
                    // As the real row: a `field_row` shrink-wraps, so the right-aligned group fills it.
                    ui.label("E9E9ED");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label("100%");
                    });
                });
                field_button(ui, icon::EYE, H, FieldButton::Off);
            });
        });
        assert_eq!(bs.len(), 2, "the row and its eye: {bs:?}");
        assert_eq!(bs[1].width(), H, "the eye is not square");
        assert_eq!(bs[0].min.y, bs[1].min.y, "off the row's baseline: {bs:?}");
        assert_eq!(bs[0].height(), bs[1].height(), "different heights: {bs:?}");
        assert!(
            (bs[1].max.x - bs[0].min.x - CARD).abs() < 0.01,
            "the row does not fill the card: {bs:?}"
        );
    }
}
