use super::*;

/// How far a value field's number travels per point of pointer movement,
/// as a multiple of the rate the field asks for.
///
/// The one number to turn when scrubbing feels wrong.
pub const SCRUB_SCALE: f64 = 0.5;

/// A field's drag speed: the rate it asks for, at the current [`SCRUB_SCALE`].
pub fn scrub(base: f64) -> f64 {
    base * SCRUB_SCALE
}

/// The largest magnitude any [`Scrub`] field reaches, typed or dragged: the
/// document's own geometry limit, so a field never offers a number the model
/// would clamp.
pub const FIELD_LIMIT: f64 = mastik_core::build::GEOMETRY_LIMIT;

/// How a [`value_field`] behaves under the hand.
///
/// The speed and the rounding rule travel together: [`value_field`] needs the
/// speed for a drag on the prefix and the rule to round the result.
#[derive(Clone, Debug)]
pub struct Scrub {
    speed: f64,
    /// Decimal places a drag settles to. Typing is never rounded. Stated rather
    /// than inferred so a `DragValue`'s own drag and the prefix strip's agree.
    decimals: u32,
    range: std::ops::RangeInclusive<f64>,
}

impl Scrub {
    /// Whole units under the hand, any number within [`FIELD_LIMIT`] from the
    /// keyboard.
    ///
    /// The default for anything in the document's own units. Rounding is keyed on
    /// the drag, never on focus, which would round a typed 1.5 away on blur.
    pub fn whole(base: f64) -> Self {
        Self {
            speed: scrub(base),
            decimals: 0,
            range: -FIELD_LIMIT..=FIELD_LIMIT,
        }
    }

    /// `decimals` places under the hand, for numbers where a fraction is the point
    /// (a line-height multiplier). Typing is still unrestricted.
    pub fn fine(base: f64, decimals: u32) -> Self {
        Self {
            decimals,
            ..Self::whole(base)
        }
    }

    /// Clamp the value to `range`, both while dragging and when typed, and never
    /// past [`FIELD_LIMIT`] (`0..=f64::MAX` means "not negative").
    ///
    /// An inverted range is swapped, as `DragValue` does, because `f64::clamp`
    /// panics on `min > max`. A NaN bound falls back to the field limit, since
    /// `f64::min` would pin the field to one number.
    pub fn range(mut self, range: std::ops::RangeInclusive<f64>) -> Self {
        let (a, b) = (*range.start(), *range.end());
        let limit = |v: f64| v.clamp(-FIELD_LIMIT, FIELD_LIMIT);
        self.range = if a.is_nan() || b.is_nan() {
            -FIELD_LIMIT..=FIELD_LIMIT
        } else {
            limit(a.min(b))..=limit(a.max(b))
        };
        self
    }

    /// `v` as this rule would leave it after a drag.
    fn settle(&self, v: f64) -> f64 {
        let scale = 10_f64.powi(self.decimals as i32);
        ((v * scale).round() / scale).clamp(*self.range.start(), *self.range.end())
    }

    /// The `DragValue`'s speed: the scrub speed under the hand, and one unit of
    /// the rule's last place while typed into, since egui steps a typed-into
    /// field by its speed on `↑`/`↓` (X 100 → 101, not 100.2).
    fn speed_for(&self, typing: bool) -> f64 {
        match typing {
            true => 10_f64.powi(-(self.decimals as i32)),
            false => self.speed,
        }
    }
}

/// Take a typed-into field's `↑`/`↓` before its `DragValue` sees them: `value`
/// steps `unit` a press, held by `clamp`. Matched as egui matches them, so
/// `Shift` or `Alt` held still step. The `DragValue` then finds a value its
/// typed text does not belong to and formats it afresh, so a clamped step reads
/// as the bound. The step is marked on the field `id` for the edit valve
/// (`ui::arrow_stepped`). Whether an arrow was taken.
fn take_arrow_step(
    ctx: &egui::Context,
    id: egui::Id,
    value: &mut f64,
    unit: f64,
    clamp: impl Fn(f64) -> f64,
) -> bool {
    let (up, down) = ctx.input_mut(|i| {
        (
            i.count_and_consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp),
            i.count_and_consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown),
        )
    });
    if up == 0 && down == 0 {
        return false;
    }
    *value = clamp(*value + unit * (up as f64 - down as f64));
    crate::ui::arrow_stepped(ctx, id);
    true
}

/// Format a field's number at most `decimals` places, trailing zeros trimmed, so
/// `160` stays `160` while `411.672736…` reads `411.67`. For
/// `DragValue::custom_formatter`: it would otherwise derive its precision from the
/// drag speed, fifteen places on a cursor wrap's zero-speed pass.
pub fn number(decimals: usize) -> impl Fn(f64, std::ops::RangeInclusive<usize>) -> String {
    move |v, _| {
        let s = format!("{v:.decimals$}");
        let trimmed = match s.contains('.') {
            true => {
                let t = s.trim_end_matches('0');
                t.strip_suffix('.').unwrap_or(t)
            }
            false => &s,
        };
        // A value rounded to zero from below formats as `-0`.
        match trimmed {
            "-0" => "0".to_owned(),
            t => t.to_owned(),
        }
    }
}

// --- infinite scrub (cursor wrapping) --------------------------------------

/// How close to the window's edge the pointer gets before a scrub wraps it to the
/// other side: wide enough that a fast hand cannot clear it between two frames.
pub(in crate::ui) const WRAP_EDGE: f32 = 24.0;

/// How many passes a requested teleport is waited for before giving up.
///
/// A platform that refuses `set_cursor_position` reports nothing back, so without
/// a deadline one unanswered request would block every later wrap.
pub(in crate::ui) const WRAP_GIVE_UP: u64 = 20;

/// Where the state for [`wrap_scrub`] lives. One slot, because only one field can be
/// dragged at a time.
fn wrap_id() -> egui::Id {
    egui::Id::unique("scrub-wrap")
}

/// A teleport that has been asked for and not yet seen to land.
#[derive(Clone, Copy)]
struct Wrap {
    /// The pass it was requested on, for [`WRAP_GIVE_UP`].
    asked_on: u64,
    /// How far the pointer was asked to jump, in points along x.
    distance: f32,
}

/// The teleport in flight, if one has been asked for.
fn wrap_pending(ctx: &egui::Context) -> Option<Wrap> {
    ctx.data(|d| d.get_temp(wrap_id()))
}

/// Whether this pass's pointer delta is a teleport landing rather than the hand moving.
///
/// A teleport is one enormous flick of `drag_delta`, spent on a zero speed
/// ([`scrub_speed_for`]). Recognised by size, not timing: the OS posts the move
/// several passes late.
fn wrap_landed(ctx: &egui::Context, pending: Wrap) -> bool {
    let dx = ctx.input(|i| i.pointer.delta().x);
    dx.abs() >= pending.distance * 0.5
}

/// [`scrub_speed_for`] as a bare number, for the prefix strip. A pure read:
/// clearing the pending wrap is left to [`wrap_scrub`].
fn scrub_speed_for_value(ctx: &egui::Context, speed: f64) -> f64 {
    match wrap_pending(ctx) {
        Some(p) if wrap_landed(ctx, p) => 0.0,
        _ => speed,
    }
}

/// The `DragValue` with its speed zeroed on the pass a teleport landed on.
fn scrub_speed_for<'a>(ctx: &egui::Context, value: egui::DragValue<'a>) -> egui::DragValue<'a> {
    match wrap_pending(ctx) {
        Some(p) if wrap_landed(ctx, p) => {
            // Zero rather than skipping the widget, so the gesture survives.
            value.speed(0.0)
        }
        _ => value,
    }
}

/// Puts the two-way resize cursor back over a scrubbed `DragValue` that is not
/// being typed into. egui picks a one-way cursor at either end of the range,
/// which macOS draws as a single arrow (Windows draws both alike), so a field at
/// its limit would point differently from its own prefix strip.
fn scrub_cursor(resp: &egui::Response) {
    if !resp.ctx.memory(|m| m.has_focus(resp.id)) && (resp.hovered() || resp.dragged()) {
        resp.ctx.set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }
}

/// Apply a prefix strip's drag to `value`, as `DragValue` does its own: the
/// unrounded value carries across the gesture and only what is shown is settled.
///
/// Settling each pass's delta on its own would drop a slow field's slivers: at
/// 0.05 a point, a hand moving under ten points a frame never reaches a whole unit.
/// Until the gesture travels it writes nothing, so a still press held past egui's
/// click window does not round a stored fraction. Whether the gesture has travelled.
fn scrub_strip(
    ctx: &egui::Context,
    strip: &egui::Response,
    scrub: &Scrub,
    value: &mut f64,
) -> bool {
    let id = strip.id.with("precise");
    // Only while it still settles to the shown value, so a value changed from
    // elsewhere mid-gesture restarts the count from what is there.
    let carried = match strip.drag_started() {
        true => None,
        false => ctx
            .data(|d| d.get_temp::<f64>(id))
            .filter(|p| scrub.settle(*p) == *value),
    };
    if carried.is_none() && strip.drag_delta().x == 0.0 {
        // Nor is an earlier gesture's count left to be picked up.
        ctx.data_mut(|d| d.remove::<f64>(id));
        return false;
    }
    // `Shift` scrubs ten times finer, as egui's `DragValue` does on the digits.
    let fine = match ctx.input(|i| i.modifiers.shift_only()) {
        true => 0.1,
        false => 1.0,
    };
    let speed = scrub_speed_for_value(ctx, scrub.speed) * fine;
    // Clamped, so travel past a bound is not owed back before the value moves.
    let precise = (carried.unwrap_or(*value) + f64::from(strip.drag_delta().x) * speed)
        .clamp(*scrub.range.start(), *scrub.range.end());
    ctx.data_mut(|d| d.insert_temp(id, precise));
    *value = scrub.settle(precise);
    true
}

/// Teleport the pointer to the far side of the window if a live scrub has run it into
/// an edge, so the drag can carry on indefinitely.
///
/// The x axis only, though `DragValue` also scrubs vertically: a field near the
/// window's top would start every drag inside the trigger and teleport at once.
fn wrap_scrub(ctx: &egui::Context) {
    let pass = ctx.cumulative_pass_nr();
    // A request in flight blocks new ones, or the wrap would bounce between edges.
    if let Some(p) = wrap_pending(ctx) {
        if !wrap_landed(ctx, p) && pass <= p.asked_on + WRAP_GIVE_UP {
            return; // still waiting
        }
        ctx.data_mut(|d| d.remove::<Wrap>(wrap_id()));
    }
    let Some(p) = ctx.input(|i| i.pointer.latest_pos()) else {
        return;
    };
    // The viewport, not `content_rect`: a cursor position is window-relative.
    let screen = ctx.viewport_rect();
    // Land one band inside the opposite trigger band so it does not wrap back.
    let inset = WRAP_EDGE * 2.0;
    // A window too narrow for two bands and a gap has nowhere to wrap to.
    if screen.width() < inset * 3.0 {
        return;
    }
    let x = if p.x <= screen.left() + WRAP_EDGE {
        screen.right() - inset
    } else if p.x >= screen.right() - WRAP_EDGE {
        screen.left() + inset
    } else {
        return;
    };
    let to = egui::pos2(x, p.y);
    ctx.send_viewport_cmd(egui::ViewportCommand::CursorPosition(to));
    // Read before the `data_mut`, never inside it: nested context accessors deadlock.
    let pending = Wrap {
        asked_on: pass,
        distance: (to.x - p.x).abs(),
    };
    ctx.data_mut(|d| d.insert_temp(wrap_id(), pending));
    // The teleport arrives as an event, which wakes egui only if a repaint is asked for.
    ctx.request_repaint();
}

/// What a [`value_field`] puts in front of its number.
///
/// A word (`X`, `LH`) or an icon glyph, both in the same 38%-of-text grey. One
/// enum so a call site cannot pick the wrong size or grey.
#[derive(Clone, Copy)]
pub enum Prefix {
    /// A symbol or an abbreviation in capitals — `X`, `W`, `LH`, `#` — at
    /// [`PREFIX_PT`]. Nothing with a lowercase letter: that is a word, a `Label`.
    Text(&'static str),
    /// An icon glyph.
    Icon(&'static str),
    /// A word — `Amount`, `Delay`, `flex-grow` — at the unit's size rather than
    /// [`PREFIX_PT`], so a whole word does not take the number's width.
    Label(&'static str),
}

/// Type size of a [`Prefix::Text`].
///
/// 13: at 10.5 a capital inks 8pt tall against an icon
/// glyph's 11; 13 inks 10pt, and matching fully would out-shout the value.
pub(in crate::ui) const PREFIX_PT: f32 = 13.0;
/// Type size of a [`Prefix::Icon`].
pub(in crate::ui) const PREFIX_ICON_PT: f32 = 15.0;
/// Space between a prefix and the number it labels.
pub(in crate::ui) const PREFIX_GAP: f32 = GLYPH_TEXT_GAP;
/// How far past its own text a clickable [`Suffix`]'s hit box reaches on each side.
const SUFFIX_HIT_PAD: f32 = 4.0;
/// Type size of the unit itself, smaller than [`PREFIX_PT`] on purpose: it sits
/// alone at the far end of a field and must not compete with the number.
pub(in crate::ui) const SUFFIX_PT: f32 = SMALL_PT;
/// How far the chip hangs past the field's content box into its own padding, so
/// the chip finishes inside the hairline and belongs to the field.
const SUFFIX_BLEED: f32 = 4.0;
/// The room a unit leaves its number before it is cut short with an ellipsis:
/// four digits at the field's type size.
const UNIT_DIGITS_MIN: f32 = 28.0;

/// The width a field reserves for its prefix's run `lead` and the gap after it;
/// none for a bare field (`Prefix::Text("")`), whose number then sits as far in
/// as it does from the right. Rounded so the reserved space and the paint point
/// are one number.
fn prefix_inset(lead: &egui::Galley) -> f32 {
    match lead.size().x > 0.0 {
        true => (lead.size().x + PREFIX_GAP).round(),
        false => 0.0,
    }
}

/// [`value_field`]'s prefix strip for a field drawn in another face (a bound
/// field's chip, its retype buffer, the *Mixed* capsule), reserved as
/// [`value_field`] reserves it, with the row's item spacing zeroed after it.
/// Senses nothing; answers the strip and the prefix's run for the caller to paint,
/// through [`paint_prefix`] at rest.
pub fn prefix_strip(
    ui: &mut egui::Ui,
    prefix: Prefix,
) -> (egui::Rect, std::sync::Arc<egui::Galley>) {
    let lead = prefix.galley(ui);
    let inset = prefix_inset(&lead);
    let (strip, _) = ui.allocate_exact_size(
        egui::vec2(inset, CONTROL_H - FIELD_BORDER_H),
        egui::Sense::hover(),
    );
    ui.spacing_mut().item_spacing.x = 0.0;
    (strip, lead)
}

/// A [`prefix_strip`]'s prefix in `ink`, where [`value_field`] paints its own:
/// at the strip's left, centred down it.
pub fn paint_prefix(
    painter: &egui::Painter,
    strip: egui::Rect,
    lead: std::sync::Arc<egui::Galley>,
    ink: egui::Color32,
) -> egui::Pos2 {
    let at = egui::pos2(strip.left(), prefix_top(&lead, strip.center().y));
    painter.galley(at, lead, ink);
    at
}

/// The top of a prefix's run, centred down a field whose middle is `centre_y`.
/// Every icon is drawn centred in its em box, so no glyph needs its own nudge.
fn prefix_top(lead: &egui::Galley, centre_y: f32) -> f32 {
    centre_y - lead.size().y / 2.0
}

impl Prefix {
    /// The prefix as styled text: the 38% grey, with size and family per variant.
    fn rich_text(self) -> egui::RichText {
        match self {
            Prefix::Text(t) => egui::RichText::new(t)
                .size(PREFIX_PT)
                .color(theme::text::faint()),
            Prefix::Icon(g) => theme::icon_text(g, PREFIX_ICON_PT, theme::text::faint()),
            Prefix::Label(t) => egui::RichText::new(t)
                .size(SUFFIX_PT)
                .color(theme::text::faint()),
        }
    }

    /// The prefix as a laid-out run, so [`value_field`] can reserve its width
    /// before the number and paint it back afterwards.
    fn galley(self, ui: &egui::Ui) -> std::sync::Arc<egui::Galley> {
        egui::WidgetText::from(self.rich_text()).into_galley(
            ui,
            Some(egui::TextWrapMode::Extend),
            f32::INFINITY,
            egui::TextStyle::Body,
        )
    }
}

/// A numeric field with a dimmed prefix: a 28pt recessed row holding
/// a small label or glyph and the value beside it. The prefix is painted by hand
/// because `DragValue::prefix` renders it in the number's colour and font.
///
/// The whole row scrubs, the prefix included: the strip is outside the
/// `DragValue`'s box, so a second claimant senses the drag there, which is why
/// this function owns the number (`&mut`, [`Scrub`]). Focus is drawn on the row,
/// since a focused `TextEdit` frames itself, nesting a box in a box.
pub fn value_field<N: egui::emath::Numeric>(
    ui: &mut egui::Ui,
    size: egui::Vec2,
    prefix: Prefix,
    value: &mut N,
    scrub: Scrub,
    build: impl FnOnce(egui::DragValue<'_>) -> egui::DragValue<'_>,
) -> egui::Response {
    value_field_suffixed(ui, size, prefix, None, value, scrub, build).0
}

/// A unit written at the right-hand end of a value field, in the prefix's grey.
///
/// Its own widget, not `DragValue::suffix`, which sits in the number's text run
/// and can be neither dimmed nor clicked.
#[derive(Clone, Copy)]
pub struct Suffix<'a> {
    pub text: &'a str,
    /// Whether clicking it means something. A clickable suffix gets a hover
    /// tooltip and lights under the pointer; an inert one is a label.
    pub clickable: bool,
    pub tooltip: &'a str,
}

/// [`value_field`] with a unit at the right-hand end.
///
/// The second return value is whether the suffix was clicked. That converts the
/// value rather than editing it, so a caller commits it directly, not through the
/// drag valve.
pub fn value_field_suffixed<N: egui::emath::Numeric>(
    ui: &mut egui::Ui,
    size: egui::Vec2,
    prefix: Prefix,
    suffix: Option<Suffix<'_>>,
    value: &mut N,
    scrub: Scrub,
    build: impl FnOnce(egui::DragValue<'_>) -> egui::DragValue<'_>,
) -> (egui::Response, bool) {
    let (resp, unit) = value_field_unit(ui, size, prefix, suffix, value, scrub, build);
    (resp, unit.is_some_and(|u| u.clicked()))
}

/// [`value_field_suffixed`], handing back the clickable unit's own response rather
/// than whether it was clicked — `None` when there is no unit or it is inert.
///
/// For a caller that opens something from the unit: a popup anchored on the
/// field's response would open at the far end of the field.
pub fn value_field_unit<N: egui::emath::Numeric>(
    ui: &mut egui::Ui,
    size: egui::Vec2,
    prefix: Prefix,
    suffix: Option<Suffix<'_>>,
    value: &mut N,
    scrub: Scrub,
    build: impl FnOnce(egui::DragValue<'_>) -> egui::DragValue<'_>,
) -> (egui::Response, Option<egui::Response>) {
    let (resp, unit, _) =
        value_field_unit_marked(ui, size, prefix, suffix, None, value, scrub, build);
    (resp, unit)
}

/// [`value_field_unit`] with an override mark ([`FieldMark`]), or without one when
/// `mark` is `None`; the third return value is whether the mark's ↺ was clicked.
#[allow(clippy::too_many_arguments)]
pub fn value_field_unit_marked<N: egui::emath::Numeric>(
    ui: &mut egui::Ui,
    size: egui::Vec2,
    prefix: Prefix,
    suffix: Option<Suffix<'_>>,
    mark: Option<FieldMark<'_>>,
    value: &mut N,
    scrub: Scrub,
    build: impl FnOnce(egui::DragValue<'_>) -> egui::DragValue<'_>,
) -> (egui::Response, Option<egui::Response>, bool) {
    let mut v = value.to_f64();
    let (resp, unit, act) = value_field_f64_marked(
        ui, size, prefix, suffix, None, mark, None, &mut v, scrub, build,
    );
    let reset = act.reset;
    // Only on a real change, so an `f32` field keeps no round-trip error.
    if v != value.to_f64() {
        *value = N::from_f64(v);
    }
    (resp, unit, reset)
}

/// A field's key state in Motion mode, drawn at the field's far end in place of a
/// `px` unit ([`KEY_TAKES_UNIT`]) and hidden while the number is typed into. The
/// prefix keeps its label, its scrub and an override's ↺. On a keyable field the
/// unit is inert, a label: what it would open is not for Motion mode.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum KeyMark<'a> {
    /// Keyable, with no track: a hollow diamond on hover.
    Free,
    /// Keyed: the field washed in the accent and its diamond always shown, filled
    /// while a key sits at the playhead.
    Keyed { at_key: bool },
    /// Not keyable: no diamond, and the prefix's tooltip says why.
    Refused(&'a str),
}

/// What a [`value_field_keyed`]'s prefix and key were asked to do.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SlotAct {
    /// The override's ↺: its click, or the right-click menu's reset.
    pub reset: bool,
    /// The key: add one at the playhead, or remove the one there.
    pub key: bool,
}

/// The unit a keyable field's key takes the place of in Motion mode: `px`, which
/// a length has unless it says otherwise, so the number reads the same without
/// it. Any other unit stays, beside the key.
pub const KEY_TAKES_UNIT: &str = "px";

/// Width of a [`key_button`], in a value field and on a timeline row alike.
pub const KEY_SLOT_W: f32 = 18.0;

/// A [`key_button`]'s diamond, from its centre to each point.
const KEY_R: f32 = 4.0;

/// Draws `f` with every control under it refusing a key for `why`, while `why`
/// is given (Motion mode, over a card no track can reach): a value field shows
/// [`KeyMark::Refused`], and a dropdown, segmented row, button or switch adds
/// *Not keyable: …* under its own tooltip. `None` draws `f` as it is.
pub fn refusing<R>(
    ui: &mut egui::Ui,
    why: Option<&'static str>,
    f: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let Some(why) = why else {
        return f(ui);
    };
    let id = refused_id();
    let before = refused(ui);
    ui.ctx().data_mut(|d| d.insert_temp(id, Some(why)));
    let out = f(ui);
    ui.ctx().data_mut(|d| d.insert_temp(id, before));
    out
}

/// The refusal [`refusing`] holds while its controls draw.
pub fn refused(ui: &egui::Ui) -> Option<&'static str> {
    ui.ctx()
        .data(|d| d.get_temp::<Option<&'static str>>(refused_id()))
        .flatten()
}

fn refused_id() -> egui::Id {
    egui::Id::unique("ui-refused-key")
}

/// `resp` with *Not keyable: …* under its tooltip inside [`refusing`]: the
/// primitives' own, and a hand-drawn control's that no primitive fits (the
/// gradient's stop handles).
pub fn refuse_tip(ui: &egui::Ui, resp: egui::Response) -> egui::Response {
    match refused(ui) {
        Some(why) => resp.on_hover_text(format!("Not keyable: {why}")),
        None => resp,
    }
}

/// [`value_field_unit_marked`] with a key state ([`KeyMark`]) as well as an
/// override mark, for a field that may be keyed in Motion mode.
#[allow(clippy::too_many_arguments)]
pub fn value_field_keyed<N: egui::emath::Numeric>(
    ui: &mut egui::Ui,
    size: egui::Vec2,
    prefix: Prefix,
    suffix: Option<Suffix<'_>>,
    key: Option<KeyMark<'_>>,
    mark: Option<FieldMark<'_>>,
    value: &mut N,
    scrub: Scrub,
    build: impl FnOnce(egui::DragValue<'_>) -> egui::DragValue<'_>,
) -> (egui::Response, SlotAct) {
    let mut v = value.to_f64();
    let (resp, _, act) = value_field_f64_marked(
        ui, size, prefix, suffix, None, mark, key, &mut v, scrub, build,
    );
    if v != value.to_f64() {
        *value = N::from_f64(v);
    }
    (resp, act)
}

/// [`value_field_keyed`] handing back the clickable unit's own response too, as
/// [`value_field_unit`] does: a size field whose unit opens its modes.
#[allow(clippy::too_many_arguments)]
pub fn value_field_unit_keyed<N: egui::emath::Numeric>(
    ui: &mut egui::Ui,
    size: egui::Vec2,
    prefix: Prefix,
    suffix: Option<Suffix<'_>>,
    key: Option<KeyMark<'_>>,
    mark: Option<FieldMark<'_>>,
    value: &mut N,
    scrub: Scrub,
    build: impl FnOnce(egui::DragValue<'_>) -> egui::DragValue<'_>,
) -> (egui::Response, Option<egui::Response>, SlotAct) {
    let mut v = value.to_f64();
    let (resp, unit, act) = value_field_f64_marked(
        ui, size, prefix, suffix, None, mark, key, &mut v, scrub, build,
    );
    if v != value.to_f64() {
        *value = N::from_f64(v);
    }
    (resp, unit, act)
}

/// A diamond `r` from its centre to each point, filled or drawn as a 1-pt line.
pub fn diamond(p: &egui::Painter, at: egui::Pos2, r: f32, filled: bool, ink: egui::Color32) {
    let pts = vec![
        at + egui::vec2(0.0, -r),
        at + egui::vec2(r, 0.0),
        at + egui::vec2(0.0, r),
        at + egui::vec2(-r, 0.0),
    ];
    match filled {
        true => p.add(egui::Shape::convex_polygon(pts, ink, egui::Stroke::NONE)),
        false => p.add(egui::Shape::closed_line(pts, egui::Stroke::new(1.0, ink))),
    };
}

/// The alpha of the accent a [`value_field_metered`] bar is painted in: 16%, a
/// wash because the bar sits under the field's label and value.
const METER_ALPHA: u8 = 41;

/// Width of the tick marking a metered field's zero, in points: a hairline so a
/// neutral value, which draws no bar, does not read as an empty box.
const METER_TICK_W: f32 = 1.0;

/// The accent wash a metered field's bar and its zero tick share.
fn meter_wash() -> egui::Color32 {
    egui::Color32::from_rgba_unmultiplied(
        color::accent_400().r(),
        color::accent_400().g(),
        color::accent_400().b(),
        METER_ALPHA,
    )
}

/// What a [`value_field_metered`] bar measures.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Meter {
    /// An offset either way from a neutral middle, `-1..=1`: negative fills left
    /// of the centre, positive right, and a hairline marks zero.
    Signed(f32),
    /// An amount with no opposite, `0..=1`, filling from the left edge across the
    /// whole field, as an opacity does: no half of the field is dead.
    Amount(f32),
}

/// A [`value_field`] with a bar painted across its ground, for the image
/// adjustments and the Filters effect ([`Meter`] says from where it grows). The
/// bar sits between the ground and the content (a bar drawn after the text would
/// tint it); the value is right-aligned so it does not read as a bar label.
pub fn value_field_metered(
    ui: &mut egui::Ui,
    size: egui::Vec2,
    prefix: Prefix,
    meter: Meter,
    value: &mut f64,
    scrub: Scrub,
    build: impl FnOnce(egui::DragValue<'_>) -> egui::DragValue<'_>,
) -> egui::Response {
    value_field_f64(
        ui,
        size,
        prefix,
        None,
        Some(meter),
        None,
        value,
        scrub,
        build,
    )
    .0
}

/// A read-only [`value_field_metered`]: the field's ground and hairline, the
/// accent wash filled from the left to `share`'s part of its whole, `label` on
/// the left, `counts` faint and the percentage, rounded down, right-aligned after
/// it. `width` wide and [`CONTROL_H`] tall; hovered as a button is, and
/// clickable, for a caller that selects what the meter counts. A whole of zero
/// draws no wash and a dash.
pub fn meter_readout(
    ui: &mut egui::Ui,
    width: f32,
    label: &str,
    counts: &str,
    share: (usize, usize),
) -> egui::Response {
    let (part, whole) = share;
    let share = (whole > 0).then(|| (part.min(whole), whole));
    /// The percentage's column, room for "100%" at [`CONTROL_PT`].
    const PERCENT_W: f32 = 34.0;
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, CONTROL_H), egui::Sense::click());
    let p = ui.painter();
    let round = egui::CornerRadius::same(BUTTON_R);
    let ground = match resp.hovered() {
        true => color::hover(),
        false => color::field(),
    };
    p.rect_filled(rect, round, ground);
    if let Some((part, whole)) = share.filter(|(part, _)| *part > 0) {
        let f = part as f32 / whole as f32;
        let bar = egui::Rect::from_min_size(rect.min, egui::vec2(rect.width() * f, rect.height()));
        let corner = egui::CornerRadius {
            nw: 5,
            sw: 5,
            ne: if f >= 1.0 { 5 } else { 0 },
            se: if f >= 1.0 { 5 } else { 0 },
        };
        p.rect_filled(bar, corner, meter_wash());
    }
    p.rect_stroke(
        rect,
        round,
        egui::Stroke::new(1.0, color::field_border()),
        egui::StrokeKind::Inside,
    );
    let y = rect.center().y;
    let font = egui::FontId::proportional(CONTROL_PT);
    p.text(
        egui::pos2(rect.left() + FIELD_PAD_X, y),
        egui::Align2::LEFT_CENTER,
        label,
        font.clone(),
        theme::text::muted(),
    );
    let right = rect.right() - FIELD_PAD_X;
    let percent = share.map_or("–".to_string(), |(part, whole)| {
        format!("{}%", part * 100 / whole)
    });
    p.text(
        egui::pos2(right, y),
        egui::Align2::RIGHT_CENTER,
        percent,
        font.clone(),
        color::text(),
    );
    p.text(
        egui::pos2(right - PERCENT_W - FIELD_PAD_X, y),
        egui::Align2::RIGHT_CENTER,
        counts,
        egui::FontId::proportional(CAPTION_PT),
        theme::text::faint(),
    );
    resp
}

/// An overridden field's mark: the label at full brightness with a 4-pt dot beside
/// it, and with the pointer on the field the label's slot turns into ↺, whose
/// click is the reset. `tip` is the hover text naming the main's value.
#[derive(Clone, Copy)]
pub struct FieldMark<'a> {
    pub tip: &'a str,
}

/// [`value_field`] with an override mark, or without one when `mark` is `None`.
/// The second return value is whether the ↺ was clicked.
///
/// The ↺ is the prefix strip's own press: a click with no drag on the label slot.
pub fn value_field_marked(
    ui: &mut egui::Ui,
    size: egui::Vec2,
    prefix: Prefix,
    mark: Option<FieldMark<'_>>,
    value: &mut f64,
    scrub: Scrub,
    build: impl FnOnce(egui::DragValue<'_>) -> egui::DragValue<'_>,
) -> (egui::Response, bool) {
    let (resp, _, act) = value_field_f64_marked(
        ui, size, prefix, None, None, mark, None, value, scrub, build,
    );
    (resp, act.reset)
}

/// Height of a [`badge_field`], the size badge's own pill height.
pub const BADGE_FIELD_H: f32 = 20.0;
/// Type size inside a badge pill, and the gap between its label and its value.
pub const BADGE_PT: f32 = CAPTION_PT;
const BADGE_FIELD_GAP: f32 = 5.0;
/// Padding inside a badge pill, matching `canvas::draw_size_badge`'s.
const BADGE_FIELD_PAD_X: f32 = 7.0;
/// How much of the badge's ink the label carries, a multiplier rather than a
/// second colour.
const BADGE_LABEL_ALPHA: f32 = 0.7;

/// Everything in a [`badge_field`] that is not the number: the padding either side,
/// the label, and the gap between label and value.
pub fn badge_field_chrome_w(ctx: &egui::Context, label: &str) -> f32 {
    let label_w = ctx.fonts_mut(|f| {
        f.layout_no_wrap(
            label.to_string(),
            egui::FontId::proportional(BADGE_PT),
            egui::Color32::WHITE,
        )
        .size()
        .x
    });
    BADGE_FIELD_PAD_X * 2.0 + label_w + BADGE_FIELD_GAP
}

/// A numeric field drawn as a canvas badge: the size badge's pill, with a dimmed
/// one-letter label and a value that scrubs, types and takes arithmetic. Upright
/// where the badge follows the shape's angle (an egui widget cannot be rotated).
/// `width` is the whole pill's and the caller's, not shrink-wrapped, so a pill
/// does not slide out from under the pointer mid-drag.
pub fn badge_field(
    ui: &mut egui::Ui,
    label: &str,
    width: f32,
    value: &mut f64,
    scrub: Scrub,
    build: impl FnOnce(egui::DragValue<'_>) -> egui::DragValue<'_>,
) -> egui::Response {
    let lead = egui::WidgetText::from(
        egui::RichText::new(label)
            .size(BADGE_PT)
            .color(theme::color::BADGE_INK.gamma_multiply(BADGE_LABEL_ALPHA)),
    )
    .into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Body,
    );
    let size = egui::vec2(width, BADGE_FIELD_H);
    // Sensed as nothing: the two claimants below own every press (see `icon_button_padded`).
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::empty());
    ui.painter()
        .rect_filled(rect, egui::CornerRadius::same(4), theme::color::BADGE);

    let chrome = badge_field_chrome_w(ui.ctx(), label);
    let strip = egui::Rect::from_min_size(
        rect.min + egui::vec2(BADGE_FIELD_PAD_X, 0.0),
        egui::vec2(
            chrome - BADGE_FIELD_PAD_X * 2.0 - BADGE_FIELD_GAP,
            rect.height(),
        ),
    );
    let lead_resp = ui
        .interact(
            strip,
            ui.auto_id_with("badge-label-scrub"),
            // Not `click_and_drag()`, which is `FOCUSABLE` and adds a dead tab stop.
            egui::Sense::CLICK | egui::Sense::DRAG,
        )
        .on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
    let before = *value;
    let mut nudged = false;
    if lead_resp.dragged() {
        nudged = scrub_strip(ui.ctx(), &lead_resp, &scrub, value);
        wrap_scrub(ui.ctx());
    }

    let number = egui::Rect::from_min_max(
        egui::pos2(strip.right() + BADGE_FIELD_GAP, rect.top()),
        egui::pos2(rect.right() - BADGE_FIELD_PAD_X, rect.bottom()),
    );
    let mut resp = ui
        .scope_builder(egui::UiBuilder::new().max_rect(number), |ui| {
            // The pill is the ground, so the `DragValue`'s own faces go.
            strip_drag_value_chrome(ui);
            // Dark ink on a light pill; the panel's text colour would be unreadable.
            ui.visuals_mut().override_text_color = Some(theme::color::BADGE_INK);
            ui.spacing_mut().button_padding = egui::Vec2::ZERO;
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.spacing_mut().interact_size = number.size();
            // `add_sized`'s own child, made here so the number's id is known
            // before it runs: typed text is held as in `value_field`.
            let layout = egui::Layout::centered_and_justified(ui.layout().main_dir());
            let mut boxed = ui.new_child(egui::UiBuilder::new().max_rect(number).layout(layout));
            let id = boxed.next_auto_id();
            let read = *value;
            let held = hold_typed(boxed.ctx(), id, value);
            let typing = boxed.memory(|m| m.has_focus(id))
                && egui::TextEdit::load_state(boxed.ctx(), id).is_some();
            if typing {
                take_arrow_step(boxed.ctx(), id, value, scrub.speed_for(true), |v| {
                    scrub.settle(v)
                });
            }
            let dv = build(
                egui::DragValue::new(&mut *value)
                    .speed(scrub.speed_for(typing))
                    .range(scrub.range.clone())
                    // As in `value_field_f64`: egui would otherwise rewrite a stored
                    // out-of-range value every frame.
                    .clamp_existing_to_range(false)
                    .custom_parser(crate::ui::field_math::eval),
            );
            let resp = boxed.add(scrub_speed_for(boxed.ctx(), dv));
            keep_typed(boxed.ctx(), id, read, held, value);
            ui.advance_cursor_after_rect(number);
            resp
        })
        .inner;
    scrub_cursor(&resp);
    if resp.dragged() {
        wrap_scrub(ui.ctx());
    }
    // Only a value the drag moved: a still press past the click window is a drag too.
    if (resp.dragged() || resp.drag_stopped()) && *value != before {
        let settled = scrub.settle(*value);
        if settled != *value {
            *value = settled;
        }
    }
    // Painted after the value, so a selection block cannot land on the label.
    ui.painter().galley(
        egui::pos2(strip.left(), prefix_top(&lead, rect.center().y)),
        lead,
        theme::color::BADGE_INK,
    );
    resp = resp.union(lead_resp);
    if nudged || *value != before {
        resp.mark_changed();
    } else if resp.dragged() {
        crate::ui::drag_moved_nothing(ui.ctx(), resp.id);
    }
    resp
}

#[allow(clippy::too_many_arguments)]
fn value_field_f64(
    ui: &mut egui::Ui,
    size: egui::Vec2,
    prefix: Prefix,
    suffix: Option<Suffix<'_>>,
    meter: Option<Meter>,
    mark: Option<FieldMark<'_>>,
    value: &mut f64,
    scrub: Scrub,
    build: impl FnOnce(egui::DragValue<'_>) -> egui::DragValue<'_>,
) -> (egui::Response, Option<egui::Response>) {
    let (resp, unit, _) = value_field_f64_marked(
        ui, size, prefix, suffix, meter, mark, None, value, scrub, build,
    );
    (resp, unit)
}

/// [`value_field_f64`], also answering what a marked field's ↺ ([`FieldMark`])
/// and a keyable field's key ([`KeyMark`]) were asked to do.
#[allow(clippy::too_many_arguments)]
fn value_field_f64_marked(
    ui: &mut egui::Ui,
    size: egui::Vec2,
    prefix: Prefix,
    suffix: Option<Suffix<'_>>,
    meter: Option<Meter>,
    mark: Option<FieldMark<'_>>,
    key: Option<KeyMark<'_>>,
    value: &mut f64,
    scrub: Scrub,
    build: impl FnOnce(egui::DragValue<'_>) -> egui::DragValue<'_>,
) -> (egui::Response, Option<egui::Response>, SlotAct) {
    let mut act = SlotAct::default();
    let key = key.or_else(|| refused(ui).map(KeyMark::Refused));
    let slot_key = key.filter(|k| !matches!(k, KeyMark::Refused(_)));
    let scope = ui.scope(|ui| {
        field_row(ui, size, |ui| {
            // Two flat slots rather than one `Shape::Vec`, which would hide the bar
            // from `meter_tests`. The tick is first so the bar paints over it.
            let meter_slots = meter.map(|_| {
                (
                    ui.painter().add(egui::Shape::Noop),
                    ui.painter().add(egui::Shape::Noop),
                )
            });
            let lead = prefix.galley(ui);
            let inset = prefix_inset(&lead);

            strip_drag_value_chrome(ui);
            // The height is the content box: the hairline is already counted.
            let full = ui.available_width();
            let inner_h = size.y - FIELD_BORDER_H;
            // The prefix's width is reserved by advancing the cursor, not padding:
            // `button_padding` applies to both sides, which left dead space on the
            // right and let the resting face grow the field and the inspector.
            //
            // Not a `DragValue::prefix` atom: atoms are laid out by the resting
            // `Button` only, so the glyph would vanish on focus
            // (`focusing_a_value_field_outlines_the_row_and_leaves_the_value_put`).
            // The unit's strip at the far end is reserved the same way.
            let strip_id = ui.auto_id_with("prefix-scrub");
            let key_id = strip_id.with("key");
            // Last frame's: whether the number is typed into is known only once it
            // is laid out, and the key must give its room back before then.
            let typing_id = strip_id.with("typing");
            let was_typing = ui.data(|d| d.get_temp::<bool>(typing_id)).unwrap_or(false);
            let key_focus = ui.memory(|m| m.has_focus(key_id));
            let row_rect = egui::Rect::from_min_size(
                ui.cursor().min - egui::vec2(FIELD_PAD_X, 0.0),
                egui::vec2(full + FIELD_PAD_X * 2.0, inner_h),
            );
            let over = key_focus || ui.rect_contains_pointer(row_rect);
            let animated = matches!(slot_key, Some(KeyMark::Keyed { .. }));
            let key_shown = slot_key.is_some() && !was_typing && (over || animated);
            let key_w = match key_shown {
                true => KEY_SLOT_W,
                false => 0.0,
            };
            let suffix = suffix.filter(|s| !(key_shown && s.text == KEY_TAKES_UNIT));
            let trail = suffix.map(|s| {
                // `PLACEHOLDER` defers the colour to paint time; an unset colour
                // becomes the style's white. Cut to the room the digits leave: a
                // long unit made the number's box negative, and egui panics on that.
                let room =
                    (full - inset - UNIT_DIGITS_MIN - PREFIX_GAP + SUFFIX_BLEED - key_w).max(0.0);
                let galley = egui::WidgetText::from(
                    egui::RichText::new(s.text)
                        .size(SUFFIX_PT)
                        .color(egui::Color32::PLACEHOLDER),
                )
                .into_galley(
                    ui,
                    Some(egui::TextWrapMode::Truncate),
                    room,
                    egui::TextStyle::Body,
                );
                (s, galley)
            });
            // The unit and the key side by side, hanging `SUFFIX_BLEED` into the
            // field's padding as the unit alone does.
            let ink_w = trail.as_ref().map_or(0.0, |(_, g)| g.size().x) + key_w;
            let trail_w = match ink_w > 0.0 {
                true => (ink_w - SUFFIX_BLEED + PREFIX_GAP).round(),
                false => 0.0,
            };

            ui.spacing_mut().button_padding.x = 0.0;
            // Every gap here is measured by hand, so egui adds none.
            ui.spacing_mut().item_spacing.x = 0.0;
            // Floored: a field narrower than its own prefix would ask for a negative box.
            let digits_w = (full - inset - trail_w).max(0.0);
            ui.spacing_mut().interact_size = egui::vec2(digits_w, inner_h);

            // Sensed before the number is laid out, so its drag is already in the
            // value and the digits do not trail by a frame. Its own id, not the
            // `DragValue`'s (an id clash); `auto_id_with`, not `id().with`, because
            // `Ui::scope_id` is shared by two fields in one `horizontal`
            // (`a_row_of_value_fields_has_no_id_clash`).
            let strip = egui::Rect::from_min_size(ui.cursor().min, egui::vec2(inset, inner_h));
            if let (Some(slots), Some(meter)) = (meter_slots, meter) {
                // The ink box: the content width plus both paddings, inside the border.
                let ink = egui::Rect::from_min_size(
                    ui.cursor().min - egui::vec2(FIELD_PAD_X, 0.0),
                    egui::vec2(full + FIELD_PAD_X * 2.0, inner_h),
                );
                paint_meter(ui.painter(), ink, meter, slots);
            }
            // A scrub strip is no tab stop (the number is); a marked field's ↺ is
            // one, ahead of the number, so the keyboard can reset it too. It stays
            // one while focused, or the reset would drop the focus with the mark.
            let keyboard = ui.memory(|m| m.has_focus(strip_id));
            let pressable = mark.is_some();
            let lead_resp = ui.interact(
                strip,
                strip_id,
                match pressable || keyboard {
                    true => egui::Sense::CLICK | egui::Sense::DRAG | egui::Sense::FOCUSABLE,
                    false => egui::Sense::CLICK | egui::Sense::DRAG,
                },
            );
            // The plain arrow while the slot is a ↺, unless dragging.
            let cursor = match pressable {
                true if !lead_resp.dragged() => egui::CursorIcon::Default,
                _ => egui::CursorIcon::ResizeHorizontal,
            };
            let lead_resp = lead_resp.on_hover_cursor(cursor);
            let lead_resp = match (mark, key) {
                (Some(m), _) => {
                    if lead_resp.clicked() || mark_menu(&lead_resp) {
                        act.reset = true;
                    }
                    lead_resp.on_hover_text(m.tip)
                }
                (None, Some(KeyMark::Refused(why))) => {
                    lead_resp.on_hover_text(format!("Not keyable: {why}"))
                }
                _ => lead_resp,
            };
            let mut nudged = false;
            if lead_resp.dragged() {
                nudged = scrub_strip(ui.ctx(), &lead_resp, &scrub, value);
                wrap_scrub(ui.ctx());
            }

            // `left_to_right` would centre the number; it sits beside the prefix, or
            // at the far end in a metered field.
            let main = match meter.is_some() {
                true => egui::Align::Max,
                false => egui::Align::Min,
            };
            ui.add_space(inset);
            // A number longer than its box never widens the field: egui grows a
            // `DragValue` to its text, which pushed the inspector's columns off
            // screen. At rest it is cut at the box, its press too (egui senses a
            // widget only inside its clip rect); while typed into it may run past,
            // so the caret stays in sight. Either way the row advances by the box.
            let digits = egui::Rect::from_min_size(ui.cursor().min, egui::vec2(digits_w, inner_h));
            let mut boxed =
                ui.new_child(egui::UiBuilder::new().max_rect(digits).layout(
                    egui::Layout::left_to_right(egui::Align::Center).with_main_align(main),
                ));
            let number_id = boxed.next_auto_id();
            let before = *value;
            let held = hold_typed(ui.ctx(), number_id, value);
            let typing = boxed.memory(|m| m.has_focus(number_id))
                && egui::TextEdit::load_state(boxed.ctx(), number_id).is_some();
            if typing {
                take_arrow_step(ui.ctx(), number_id, value, scrub.speed_for(true), |v| {
                    scrub.settle(v)
                });
            }
            let dv = build(
                egui::DragValue::new(value)
                    .speed(scrub.speed_for(typing))
                    .range(scrub.range.clone())
                    // The range bounds what a gesture can reach, not what the document
                    // holds: egui's default rewrites a stored out-of-range value every
                    // frame and `mark_changed` below would report a user edit.
                    .clamp_existing_to_range(false)
                    // Set before `build`, so a caller's own parser wins.
                    .custom_parser(typed_parser(ui.ctx(), number_id)),
            );
            let dv = scrub_speed_for(ui.ctx(), dv);
            if typing != was_typing {
                ui.data_mut(|d| d.insert_temp(typing_id, typing));
                ui.ctx().request_repaint();
            }
            if !typing {
                boxed.shrink_clip_rect(digits);
            }
            let mut resp = boxed.add(dv);
            keep_typed(ui.ctx(), number_id, before, held, value);
            note_typed_commit(ui.ctx(), number_id, &resp);
            scrub_cursor(&resp);
            ui.advance_cursor_after_rect(digits);
            if resp.dragged() {
                wrap_scrub(ui.ctx());
            }
            // `settle` also re-clamps, since a rounded value can step outside a bound.
            // Only a value the drag moved: a still press past the click window is a
            // drag too.
            if (resp.dragged() || resp.drag_stopped()) && *value != before {
                let settled = scrub.settle(*value);
                if settled != *value {
                    *value = settled;
                }
            }
            // Read before the union, which answers for both.
            let reset_focused = lead_resp.has_focus();
            resp = resp.union(lead_resp);
            if nudged || *value != before {
                resp.mark_changed();
            } else if resp.dragged() {
                crate::ui::drag_moved_nothing(ui.ctx(), resp.id);
            }
            // Painted after the value, so a selection block cannot land on the label.
            let at = egui::pos2(strip.left(), prefix_top(&lead, resp.rect.center().y));
            if animated {
                // The tint: the whole field, under its hairline.
                ui.painter()
                    .rect_filled(row_rect, 5, theme::color::accent_a(18));
            }
            // The box, not the number's rect, which a long number runs past.
            let reset_shown = reset_focused || ui.rect_contains_pointer(strip.union(digits));
            paint_lead(ui.painter(), at, strip, lead, mark.is_some(), reset_shown);

            if trail_w > 0.0 {
                // Allocated, not just painted into: `field_frame` shrink-wraps.
                ui.allocate_exact_size(egui::vec2(trail_w, inner_h), egui::Sense::empty());
            }
            let band = egui::Rect::from_min_max(
                egui::pos2(row_rect.left(), resp.rect.top()),
                egui::pos2(
                    full_rect_right(ui) + SUFFIX_BLEED,
                    resp.rect.top() + inner_h,
                ),
            );
            if let Some(k) = slot_key.filter(|_| key_shown) {
                act.key = key_slot(ui, band, k, key_id);
            }

            let unit = trail.and_then(|(s, galley)| {
                let pressable = s.clickable && slot_key.is_none();
                unit_suffix(ui, band.right() - key_w, band, s, galley, pressable)
            });
            (resp, unit)
        })
    });

    // The row paints the typing edge (`framed_row`): the number's focus only, as a
    // focused ↺ is keyboard focus, which the ring shows.
    let (resp, unit) = scope.inner;
    (resp, unit, act)
}

/// Paints `meter`'s bar across `ink`, the field's content box with both paddings,
/// into `slots` (the zero tick's, then the bar's), reserved under the content so
/// the bar does not tint the text and paints over the tick.
fn paint_meter(
    p: &egui::Painter,
    ink: egui::Rect,
    meter: Meter,
    (tick_slot, slot): (egui::layers::ShapeIdx, egui::layers::ShapeIdx),
) {
    // Where the bar starts, and the fraction of the field each side it
    // reaches: a signed bar from the middle over half the width, an
    // amount from the left edge over all of it.
    let (zero, reach, frac) = match meter {
        Meter::Signed(f) => (ink.center().x, ink.width() / 2.0, f.clamp(-1.0, 1.0)),
        Meter::Amount(f) => (ink.left(), ink.width(), f.clamp(0.0, 1.0)),
    };
    let tip = zero + reach * frac;
    let bar = egui::Rect::from_min_max(
        egui::pos2(zero.min(tip), ink.top()),
        egui::pos2(zero.max(tip), ink.bottom()),
    );
    // A pair of corners rounds only when the bar reaches that end: an
    // amount always touches the left edge.
    let r = 5;
    let end = |touching: bool| match touching {
        true => r,
        false => 0,
    };
    let west = match meter {
        Meter::Signed(_) => frac <= -1.0,
        Meter::Amount(_) => frac > 0.0,
    };
    let corner = egui::CornerRadius {
        nw: end(west),
        sw: end(west),
        ne: end(frac >= 1.0),
        se: end(frac >= 1.0),
    };
    // The zero tick, under the bar so it does not cut a line through
    // it; an amount's zero is the field's own left edge.
    if matches!(meter, Meter::Signed(_)) {
        p.set(
            tick_slot,
            egui::epaint::RectShape::filled(
                egui::Rect::from_min_size(
                    egui::pos2(zero - METER_TICK_W / 2.0, ink.top()),
                    egui::vec2(METER_TICK_W, ink.height()),
                ),
                egui::CornerRadius::ZERO,
                meter_wash(),
            ),
        );
    }
    p.set(
        slot,
        egui::epaint::RectShape::filled(bar, corner, meter_wash()),
    );
}

/// Paints a value field's label `lead` at `at` in its `strip`: faint on a plain
/// field; on a marked one, strong with the override dot, or the ↺ in its place
/// when `reset_shown`.
fn paint_lead(
    p: &egui::Painter,
    at: egui::Pos2,
    strip: egui::Rect,
    lead: std::sync::Arc<egui::Galley>,
    marked: bool,
    reset_shown: bool,
) {
    match (marked, reset_shown) {
        (false, _) => {
            p.galley(at, lead, theme::text::faint());
        }
        (true, true) => {
            p.text(
                strip.left_center() + egui::vec2(lead.size().x / 2.0, 0.0),
                egui::Align2::CENTER_CENTER,
                icon::ARROW_COUNTER_CLOCKWISE,
                theme::icon_font(crate::ui::RESET_GLYPH_PT),
                theme::text::strong(),
            );
        }
        (true, false) => {
            let w = lead.size().x;
            p.galley(at, lead, theme::text::strong());
            override_dot(p, at + egui::vec2(w + 1.5, 3.0));
        }
    }
}

/// A value field's unit, ending at `text_right` in `band` and centred in it, and
/// its response when `pressable`. Text that lights up, not a chip (`%` and `px` do
/// not fill a box alike); it hangs `SUFFIX_BLEED` into the field's padding, or sits
/// left of the key.
fn unit_suffix(
    ui: &mut egui::Ui,
    text_right: f32,
    band: egui::Rect,
    s: Suffix<'_>,
    galley: std::sync::Arc<egui::Galley>,
    pressable: bool,
) -> Option<egui::Response> {
    let hit_rect = egui::Rect::from_min_max(
        egui::pos2(text_right - galley.size().x - SUFFIX_HIT_PAD, band.top()),
        egui::pos2(text_right + SUFFIX_HIT_PAD, band.bottom()),
    );
    let mut ink = theme::text::faint();
    let mut unit = None;
    if pressable {
        // Sensed before it is painted, so the ink is this frame's answer;
        // wide, since two characters are small to aim at. A tab stop after
        // the number: some units (a size's Fixed, Hug, Fill) have no other way in.
        let hit = ui.interact(
            hit_rect,
            ui.auto_id_with("unit-suffix"),
            egui::Sense::click(),
        );
        let hit = if s.tooltip.is_empty() {
            hit
        } else {
            hit.on_hover_text(s.tooltip)
        };
        if hit.is_pointer_button_down_on() {
            ink = color::text();
        } else if hit.hovered() {
            ink = theme::text::strong();
        }
        unit = Some(hit);
    }
    let at = egui::pos2(
        text_right - galley.size().x,
        band.center().y - galley.size().y / 2.0,
    );
    ui.painter().galley(at, galley, ink);
    unit
}

/// The right edge of the content box the unit sits against; `ui.cursor()` has
/// already advanced past the number.
fn full_rect_right(ui: &egui::Ui) -> f32 {
    ui.max_rect().right()
}

/// A value field's key at the right end of `band`, answering whether it was clicked.
fn key_slot(ui: &mut egui::Ui, band: egui::Rect, k: KeyMark<'_>, key_id: egui::Id) -> bool {
    let rect =
        egui::Rect::from_min_max(egui::pos2(band.right() - KEY_SLOT_W, band.top()), band.max);
    key_button(ui, rect, k, key_id)
}

/// A key button filling `rect`: a diamond, hollow to add a key at the playhead
/// and filled to remove the one there. A value field's key and a Motion
/// timeline row's are this one control. Answers whether it was clicked.
pub fn key_button(ui: &mut egui::Ui, rect: egui::Rect, k: KeyMark<'_>, key_id: egui::Id) -> bool {
    let at_key = matches!(k, KeyMark::Keyed { at_key: true, .. });
    let hit = ui
        .interact(rect, key_id, egui::Sense::click())
        .on_hover_cursor(egui::CursorIcon::Default)
        .on_hover_text(match at_key {
            true => "Remove the key at the playhead",
            false => "Add a key at the playhead",
        });
    let ink = match (hit.hovered() || hit.has_focus(), k) {
        (true, _) => theme::text::strong(),
        (false, KeyMark::Keyed { .. }) => color::accent_200(),
        (false, _) => theme::text::faint(),
    };
    diamond(ui.painter(), rect.center(), KEY_R, at_key, ink);
    hit.clicked()
}

// --- the slider ------------------------------------------------------------

/// The row a [`slider`] allocates: the knob's diameter.
///
/// The knob's shadow is a `half`-radius disc one point lower, so a slider paints
/// `SLIDER_H + 1` of ink into the row it reserves, bleeding into the caller's row
/// gap (`a_sliders_shadow_leaves_the_row_by_exactly_one_point`). Unlike
/// `panels::picker`'s track, travel is clamped so the knob stays on the rail.
pub const SLIDER_H: f32 = 11.0;
/// The rail's thickness: a hairline track with a bead riding on it.
pub(crate) const SLIDER_RAIL_H: f32 = 3.0;

/// A value between two bounds: a hairline rail, filled in accent to the knob.
/// Hand-painted: this rail and knob are out of reach of `Spacing` and
/// `Visuals` without restyling every `egui::Slider`. The knob's centre travels
/// between `half..width - half` so a knob touching the end never reads as short.
/// Focused, `←`/`→` move it a hundredth of the range, a tenth with `Shift`.
pub fn slider(
    ui: &mut egui::Ui,
    width: f32,
    value: &mut f64,
    range: std::ops::RangeInclusive<f64>,
) -> egui::Response {
    let (rect, mut resp) =
        ui.allocate_exact_size(egui::vec2(width, SLIDER_H), egui::Sense::click_and_drag());
    let (lo, hi) = (*range.start(), *range.end());
    let half = SLIDER_H / 2.0;
    let travel = (rect.width() - SLIDER_H).max(1.0);

    // Absolute: jumps to where it is pressed, then follows the pointer.
    if let Some(pos) = primary_press_pos(ui, &resp)
        && hi > lo
    {
        let t = f64::from(((pos.x - rect.left() - half) / travel).clamp(0.0, 1.0));
        let next = lo + t * (hi - lo);
        if next != *value {
            *value = next;
            resp.mark_changed();
        }
    }
    // Focused, ←/→ step a hundredth of the range, a tenth with `Shift`.
    let keys = arrow_keys(ui, &resp, true, false);
    if keys.any() && hi > lo {
        let step = (hi - lo) / if keys.coarse { 10.0 } else { 100.0 };
        let next = (*value + f64::from(keys.x) * step).clamp(lo, hi);
        if next != *value {
            *value = next;
            resp.mark_changed();
        }
    }

    let t = if hi > lo {
        (((*value - lo) / (hi - lo)).clamp(0.0, 1.0)) as f32
    } else {
        0.0
    };
    let knob_x = rect.left() + half + travel * t;
    let p = ui.painter();
    let rail = paint_slider_rail(p, rect.x_range(), rect.center().y, theme::color::text_a(33));
    if knob_x > rail.left() {
        p.rect_filled(
            egui::Rect::from_min_max(rail.min, egui::pos2(knob_x, rail.max.y)),
            egui::CornerRadius::same(SLIDER_RAIL_H as u8),
            color::accent_600(),
        );
    }
    // Brighter under the pointer in the dark theme; the light one's knob is
    // already white, so it tints instead.
    let knob = if resp.is_pointer_button_down_on() || resp.hovered() {
        color::by_theme(color::text(), color::accent_800())
    } else {
        color::on_accent()
    };
    paint_slider_knob(p, egui::pos2(knob_x, rect.center().y), knob);
    resp
}

/// A [`slider`]'s rail across `span`, centred on `cy`, in `ink`. Answers its rect.
fn paint_slider_rail(
    p: &egui::Painter,
    span: egui::Rangef,
    cy: f32,
    ink: egui::Color32,
) -> egui::Rect {
    let rail = egui::Rect::from_x_y_ranges(
        span,
        egui::Rangef::new(cy - SLIDER_RAIL_H / 2.0, cy + SLIDER_RAIL_H / 2.0),
    );
    p.rect_filled(rail, egui::CornerRadius::same(SLIDER_RAIL_H as u8), ink);
    rail
}

/// A [`slider`]'s knob at `at` in `ink`, over one soft disc a point lower, as
/// `box-shadow: 0 1px 3px rgba(0,0,0,.4)`.
fn paint_slider_knob(p: &egui::Painter, at: egui::Pos2, ink: egui::Color32) {
    let half = SLIDER_H / 2.0;
    p.circle_filled(
        at + egui::vec2(0.0, 1.0),
        half,
        egui::Color32::from_black_alpha(60),
    );
    p.circle_filled(at, half, ink);
}

/// A number as the app's readouts write it: to two places, without a trailing
/// `.0`.
pub fn number_text(x: f64) -> String {
    number(2)(x, 0..=0)
}

// --- the limit rail ----------------------------------------------------------

/// The row a [`limit_rail`] allocates: the [`slider`]'s rail and knob, and a
/// caption line of numbers under it.
pub const LIMIT_RAIL_H: f32 = SLIDER_H + 15.0;

/// A layer's size against its limits on one axis, in px: the allowed band, a
/// tick at each limit set, and the [`slider`]'s knob where the layer is now. A
/// limit the layer is held at ticks in the warning ink, so a layer that will not
/// grow says why. With no limit set it is drawn disabled, the rail and the
/// knob alone. A picture: it only tips.
pub fn limit_rail(
    ui: &mut egui::Ui,
    width: f32,
    min: Option<f64>,
    max: Option<f64>,
    now: Option<f64>,
    tip: &str,
) -> egui::Response {
    let (rect, resp) =
        ui.allocate_exact_size(egui::vec2(width, LIMIT_RAIL_H), egui::Sense::hover());
    let half = SLIDER_H / 2.0;
    let travel = (rect.width() - SLIDER_H).max(1.0);
    // 0 to a quarter past the largest number, so the band never runs to the end.
    let top = [min, max, now].into_iter().flatten().fold(1.0, f64::max) * 1.25;
    let x = |v: f64| rect.left() + half + travel * (v / top).clamp(0.0, 1.0) as f32;
    let cy = rect.top() + half;
    let p = ui.painter_at(rect.expand(1.0));
    let off = min.is_none() && max.is_none();
    let rail_ink = theme::color::text_a(if off { 16 } else { 33 });
    paint_slider_rail(&p, rect.x_range(), cy, rail_ink);
    let held = |limit: f64| now.is_some_and(|n| (n - limit).abs() < 0.5);
    let small = egui::FontId::proportional(CAPTION_PT);
    let label_y = rect.bottom() - CAPTION_PT / 2.0 - 1.0;
    let mut taken: Vec<egui::Rect> = Vec::new();
    let mut label = |at: f32, text: String, ink: egui::Color32| {
        let g = p.layout_no_wrap(text, small.clone(), ink);
        let w = g.size().x;
        let left = (at - w / 2.0).clamp(rect.left(), rect.right() - w);
        let r = egui::Rect::from_min_size(egui::pos2(left, label_y - g.size().y / 2.0), g.size());
        if taken
            .iter()
            .any(|t| t.expand2(egui::vec2(3.0, 0.0)).intersects(r))
        {
            return;
        }
        taken.push(r);
        p.galley(r.min, g, ink);
    };
    if off {
        if let Some(n) = now {
            let at = egui::pos2(x(n), cy);
            p.circle_filled(at, half, theme::text::disabled());
            label(
                at.x,
                format!("{} now", number_text(n)),
                theme::text::disabled(),
            );
        }
        return resp.on_hover_text(tip);
    }
    let (lo, hi) = (x(min.unwrap_or(0.0)), max.map_or(rect.right() - half, x));
    if hi > lo {
        let band = egui::Rect::from_min_max(egui::pos2(lo, cy - 3.5), egui::pos2(hi, cy + 3.5));
        p.rect_filled(band, 3.0, color::accent_a(56));
        p.rect_stroke(
            band,
            3.0,
            egui::Stroke::new(1.0, color::accent_a(140)),
            egui::StrokeKind::Inside,
        );
    }
    let ink = |limit: f64| match held(limit) {
        true => color::warn(),
        false => color::accent_300(),
    };
    let limits = [min, max].into_iter().flatten();
    for limit in limits.clone() {
        p.rect_filled(
            egui::Rect::from_center_size(egui::pos2(x(limit), cy), egui::vec2(2.0, SLIDER_H + 4.0)),
            1.0,
            ink(limit),
        );
    }
    // Where the labels meet, the first laid wins: now's, then the limits'.
    if let Some(n) = now {
        let at = egui::pos2(x(n), cy);
        paint_slider_knob(&p, at, color::on_accent());
        let held_ink = limits.clone().find(|l| held(*l)).map(ink);
        label(
            at.x,
            format!("{} now", number_text(n)),
            held_ink.unwrap_or_else(theme::text::faint),
        );
    }
    for limit in limits {
        label(x(limit), number_text(limit), ink(limit));
    }
    resp.on_hover_text(tip)
}

/// Strip a `DragValue`'s own grounds and borders, so it floats on whatever the
/// caller has already drawn (see [`value_field_f64`], [`badge_field`],
/// [`bare_drag_value`]). Both its faces ground themselves: the resting `Button`
/// from `bg_fill`/`weak_bg_fill`/`bg_stroke`, the keyboard `TextEdit` from
/// `extreme_bg_color` and, focused, `selection.stroke`.
///
/// `selection.stroke` loses its width, not its colour: selected glyphs are
/// repainted in it, so `Stroke::NONE` would make them invisible. The selection
/// fill stays: it shows the field is being typed into.
fn strip_drag_value_chrome(ui: &mut egui::Ui) {
    let w = &mut ui.visuals_mut().widgets;
    for ws in [&mut w.inactive, &mut w.hovered, &mut w.active, &mut w.open] {
        ws.bg_fill = egui::Color32::TRANSPARENT;
        ws.weak_bg_fill = egui::Color32::TRANSPARENT;
        ws.bg_stroke = egui::Stroke::NONE;
    }
    ui.visuals_mut().extreme_bg_color = egui::Color32::TRANSPARENT;
    let selected_ink = ui.visuals().selection.stroke.color;
    ui.visuals_mut().selection.stroke = egui::Stroke::new(0.0, selected_ink);
}

/// While the `DragValue` `id` is typed into, and on the frame it lets go, hand it
/// the value it held last frame ([`keep_typed`]) rather than the one its caller
/// read back, and answer that value. egui keeps a typed number's text, and
/// commits it on defocus, only while it is handed the value it last held; a
/// caller whose value lags the typing (a multi-selection's union, a binding
/// written on commit) would lose the text to the old value and the next digit
/// would land after it. Not on `Escape`, which abandons the number.
fn hold_typed(ctx: &egui::Context, id: egui::Id, value: &mut f64) -> Held {
    let key = id.with("typed-value");
    let pass = ctx.cumulative_pass_nr();
    // Kept on the pass before: typed into then, and so now or letting go now.
    let held = ctx
        .data(|d| d.get_temp::<(u64, f64)>(key))
        .filter(|(at, _)| at + 1 == pass)
        .map(|(_, v)| v);
    let typing = ctx.memory(|m| m.has_focus(id));
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        ctx.data_mut(|d| d.remove::<(u64, f64)>(key));
        return Held {
            value: None,
            typing,
        };
    }
    if let Some(v) = held {
        *value = v;
    }
    Held {
        value: held,
        typing,
    }
}

/// `field_math::eval`, also leaving the text it reads under the `DragValue` `id`, where
/// a field's doors find what is being typed (`--` opens the binding list): egui
/// keeps that text to itself, and parses it on every keystroke. [`keep_typed`]
/// forgets it once the field lets go.
fn typed_parser(ctx: &egui::Context, id: egui::Id) -> impl Fn(&str) -> Option<f64> + use<> {
    let ctx = ctx.clone();
    move |text| {
        ctx.data_mut(|d| d.insert_temp(id, text.to_owned()));
        crate::ui::field_math::eval(text)
    }
}

/// What [`hold_typed`] handed a `DragValue`, and whether it was typed into as
/// the frame began.
#[derive(Clone, Copy)]
struct Held {
    value: Option<f64>,
    typing: bool,
}

/// After the `DragValue` `id` ran: remember what it holds while it is typed into,
/// for [`hold_typed`] next frame, and forget it once it lets go. A frame begun
/// typing on which it set nothing (no keystroke; `Enter` letting go) hands its
/// caller back the value the caller read, `read`, as egui did while it kept the
/// text itself. A keystroke's number, and the text egui commits on the frame
/// after it lets go, pass through.
fn keep_typed(ctx: &egui::Context, id: egui::Id, read: f64, held: Held, value: &mut f64) {
    let key = id.with("typed-value");
    if ctx.memory(|m| m.has_focus(id)) {
        let pass = ctx.cumulative_pass_nr();
        ctx.data_mut(|d| d.insert_temp(key, (pass, *value)));
    } else {
        ctx.data_mut(|d| {
            d.remove::<(u64, f64)>(key);
            d.remove::<String>(id);
        });
    }
    if held.typing && held.value == Some(*value) {
        *value = read;
    }
}

/// Track whether the `DragValue` `id`, as `resp`, is let go holding a number
/// typed into it, for [`typed_commit`]: a keystroke while it has focus arms it,
/// and the pass it loses focus other than by `Escape` answers it.
fn note_typed_commit(ctx: &egui::Context, id: egui::Id, resp: &egui::Response) {
    let (armed, commit) = (id.with("typed-keys"), id.with("typed-commit"));
    if resp.gained_focus() {
        ctx.data_mut(|d| d.remove::<bool>(armed));
    }
    if resp.has_focus() {
        // The valve's own test of a keystroke, so the two never disagree (an
        // IME's committed digits among them).
        let keyed = ctx.input(|i| i.events.iter().any(crate::ui::edits_text));
        if keyed {
            ctx.data_mut(|d| d.insert_temp(armed, true));
        }
    }
    if resp.lost_focus() {
        let typed = ctx
            .data_mut(|d| d.remove_temp::<bool>(armed))
            .unwrap_or(false);
        if typed && !ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            let pass = ctx.cumulative_pass_nr();
            ctx.data_mut(|d| d.insert_temp(commit, pass));
        }
    }
}

/// Whether value field `resp` let go this pass holding a number typed into it:
/// `Enter`, `Tab` or a click away after a keystroke, never `Escape` nor a bare
/// focus and blur. A field over a set that disagrees shows a word, so a typed
/// number equal to the one it read back is still an edit, which `changed`
/// cannot say.
pub fn typed_commit(resp: &egui::Response) -> bool {
    let pass = resp.ctx.cumulative_pass_nr();
    resp.ctx
        .data(|d| d.get_temp::<u64>(resp.id.with("typed-commit")))
        == Some(pass)
}

/// A `DragValue` with every ground and border of its own stripped off, so it
/// floats on whatever row it sits in.
///
/// The paint rows and the picker's hex row already are fields, and a second
/// bordered box for the opacity inside one reads as bolted on. `build` sets the
/// range, speed and text; typed text is held as in [`value_field`], so a value
/// that reads back a hair off (an `f32` alpha) keeps a typed decimal point.
/// Its numbers are whole (every caller's is a percentage): typed into, `↑`/`↓`
/// step one, held to the caller's range.
pub fn bare_drag_value(
    ui: &mut egui::Ui,
    value: &mut f64,
    build: impl FnOnce(egui::DragValue<'_>) -> egui::DragValue<'_>,
) -> egui::Response {
    bare_drag_value_with(ui, value, 1.0, build, crate::ui::field_math::eval)
}

/// [`bare_drag_value`] reading typed text with `parser` rather than plain
/// arithmetic — the picker's channel fields, which also take a whole colour.
/// Typed into, `↑`/`↓` step `unit`, the smallest step the field shows.
pub fn bare_drag_value_parsed(
    ui: &mut egui::Ui,
    value: &mut f64,
    unit: f64,
    build: impl FnOnce(egui::DragValue<'_>) -> egui::DragValue<'_>,
    parser: impl Fn(&str) -> Option<f64>,
) -> egui::Response {
    bare_drag_value_with(ui, value, unit, build, parser)
}

/// The bare number, its typed-into arrows stepping `unit`, kept on a whole
/// number of units.
fn bare_drag_value_with(
    ui: &mut egui::Ui,
    value: &mut f64,
    unit: f64,
    build: impl FnOnce(egui::DragValue<'_>) -> egui::DragValue<'_>,
    parser: impl Fn(&str) -> Option<f64>,
) -> egui::Response {
    ui.scope(|ui| {
        strip_drag_value_chrome(ui);
        let id = ui.next_auto_id();
        let before = *value;
        let held = hold_typed(ui.ctx(), id, value);
        let typing =
            ui.memory(|m| m.has_focus(id)) && egui::TextEdit::load_state(ui.ctx(), id).is_some();
        // The range is the caller's, so the step is held to it below, by egui.
        let unstepped = *value;
        let stepped =
            typing && take_arrow_step(ui.ctx(), id, value, unit, |v| (v / unit).round() * unit);
        #[expect(
            clippy::disallowed_methods,
            reason = "the primitive the composed field rows' numbers are built on"
        )]
        let dv = build(egui::DragValue::new(&mut *value));
        // No clamping of a stored value outside a caller's `.range(0.0..=100.0)`:
        // egui's default would rewrite it each frame and report a user edit. But
        // on an arrow's step, a user edit, it clamps the step into the range.
        // Both go on last, the `DragValue` being finished.
        let dv = scrub_speed_for(ui.ctx(), dv)
            .custom_parser(parser)
            .clamp_existing_to_range(stepped);
        let mut resp = ui.add(dv);
        // egui saw the stepped value as its starting one.
        if stepped && *value != unstepped {
            resp.mark_changed();
        } else if resp.dragged() && *value == before {
            crate::ui::drag_moved_nothing(ui.ctx(), resp.id);
        }
        keep_typed(ui.ctx(), id, before, held, value);
        scrub_cursor(&resp);
        if resp.dragged() {
            wrap_scrub(ui.ctx());
        }
        resp
    })
    .inner
}

#[cfg(test)]
mod number_tests {
    use super::*;

    /// A value rounded to zero from below reads `0` at every precision, and the
    /// readout form agrees with the field's. flip: `number` returning before its
    /// `-0` fold when the text has no `.` → fails at "whole".
    #[test]
    fn negative_zero_reads_zero() {
        assert_eq!(number(0)(-0.4, 0..=0), "0", "whole");
        assert_eq!(number(2)(-0.001, 0..=0), "0", "two places");
        assert_eq!(number_text(-0.001), "0", "the readout");
        assert_eq!(number_text(1.5), "1.5");
        assert_eq!(number_text(160.0), "160");
    }
}

#[cfg(test)]
mod refusing_tests {
    use super::{refused, refusing};

    /// `refusing` holds its reason for the controls it draws and puts back the
    /// one around it after, so a refused card inside another keeps each its own.
    ///
    /// flip: `refusing` leaving its reason set after `f` → fails at "the outer one
    /// back".
    #[test]
    fn refusing_holds_its_reason_only_while_it_draws() {
        let ctx = crate::theme::test_context();
        let _ = ctx.run_ui(Default::default(), |ui| {
            assert_eq!(refused(ui), None);
            refusing(ui, Some("outer"), |ui| {
                assert_eq!(refused(ui), Some("outer"));
                refusing(ui, Some("inner"), |ui| {
                    assert_eq!(refused(ui), Some("inner"))
                });
                assert_eq!(refused(ui), Some("outer"), "the outer one back");
                refusing(ui, None, |ui| assert_eq!(refused(ui), Some("outer")));
            });
            assert_eq!(refused(ui), None, "gone after");
        });
    }
}

#[cfg(test)]
mod prefix_tests {
    use super::*;

    /// No `Prefix::Text` outside this file holds a lowercase letter: a word is a
    /// `Prefix::Label`, drawn at the unit's size. `ui/field/value.rs` itself is
    /// skipped, as its tests drive a long word through `Text` on purpose.
    /// flip: `Prefix::Text("Delay")` back in `prototype/interactions.rs` → fails at "is a word".
    #[test]
    fn a_word_prefix_is_a_label() {
        fn scan(dir: &std::path::Path, bad: &mut Vec<String>) {
            for entry in std::fs::read_dir(dir).expect("src reads") {
                let path = entry.expect("entry").path();
                if path.is_dir() {
                    scan(&path, bad);
                    continue;
                }
                if path.extension().is_none_or(|e| e != "rs") || path.ends_with("ui/field/value.rs")
                {
                    continue;
                }
                let text = std::fs::read_to_string(&path).expect("source reads");
                for (n, line) in text.lines().enumerate() {
                    let mut rest = line;
                    while let Some(at) = rest.find("Prefix::Text(\"") {
                        rest = &rest[at + "Prefix::Text(\"".len()..];
                        let word = rest.split('"').next().unwrap_or_default();
                        if word.chars().any(char::is_lowercase) {
                            bad.push(format!("{}:{} {word}", path.display(), n + 1));
                        }
                    }
                }
            }
        }
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut bad = Vec::new();
        scan(&src, &mut bad);
        assert!(bad.is_empty(), "is a word, so a Prefix::Label: {bad:#?}");
    }

    /// The rows a one-glyph run inks, top and bottom, in points within the run,
    /// read from the font atlas rather than the glyph's padded quad.
    fn ink_rows(ctx: &egui::Context, lead: &egui::Galley) -> (f32, f32) {
        let img = ctx.fonts(|f| f.image());
        let w = img.width();
        let row = &lead.rows[0];
        let vs = &row.visuals.mesh.vertices;
        let fold = |f: fn(&egui::epaint::Vertex) -> f32| {
            vs.iter()
                .map(f)
                .fold((f32::MAX, f32::MIN), |(a, b), v| (a.min(v), b.max(v)))
        };
        let (p0, p1) = fold(|v| v.pos.y);
        let (u0, u1) = fold(|v| v.uv.x);
        let (v0, v1) = fold(|v| v.uv.y);
        let (sx, sy) = if v1 <= 1.0 {
            (img.width() as f32, img.height() as f32)
        } else {
            (1.0, 1.0)
        };
        let (tx0, tx1) = ((u0 * sx) as usize, (u1 * sx) as usize);
        let (ty0, ty1) = ((v0 * sy) as usize, (v1 * sy) as usize);
        let inked: Vec<usize> = (ty0..ty1)
            .filter(|y| (tx0..tx1).any(|x| img.pixels()[y * w + x].a() > 40))
            .collect();
        let k = (p1 - p0) / (ty1 - ty0) as f32;
        let top = row.pos.y + p0 + (inked[0] - ty0) as f32 * k;
        let bottom = row.pos.y + p0 + (inked[inked.len() - 1] + 1 - ty0) as f32 * k;
        (top, bottom)
    }

    /// At 100% a round prefix glyph inks centred on the same line as the square
    /// prefix glyphs, with no nudge of its own.
    ///
    /// flip: a one-pixel lift for `SQUIRCLE` in `prefix_top` → fails at the squircle's
    /// centre assertion.
    #[test]
    fn a_round_prefix_sits_level_with_the_others() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let mut centres = Vec::new();
        let _ = ctx.run_ui(Default::default(), |ui| {
            for g in [icon::CORNERS_OUT, icon::ROTATE_RIGHT, icon::SQUIRCLE] {
                let lead = Prefix::Icon(g).galley(ui);
                let top = prefix_top(&lead, 14.0).round();
                let (ink_top, ink_bottom) = ink_rows(ui.ctx(), &lead);
                centres.push(top + (ink_top + ink_bottom) / 2.0);
            }
        });
        assert!(
            (centres[0] - centres[1]).abs() <= 0.5,
            "fixture: the square glyphs agree: {centres:?}"
        );
        assert!(
            (centres[2] - centres[0]).abs() <= 0.5,
            "the squircle's ink centre: {centres:?}"
        );
    }
}

#[cfg(test)]
mod scrub_tests {
    use super::*;
    use crate::theme::icon;

    /// Drags `dx` horizontally from the prefix or the digits and returns the resulting value.
    fn drag(scrub: Scrub, start_in_prefix: bool, dx: f32) -> f64 {
        drag_in_steps(scrub, start_in_prefix, dx, 1)
    }

    /// `drag`, with the travel split over `steps` passes, as a slow hand delivers it.
    fn drag_in_steps(scrub: Scrub, start_in_prefix: bool, dx: f32, steps: u32) -> f64 {
        drag_holding(scrub, start_in_prefix, dx, steps, egui::Modifiers::NONE)
    }

    /// `drag_in_steps` with `modifiers` held throughout.
    fn drag_holding(
        scrub: Scrub,
        start_in_prefix: bool,
        dx: f32,
        steps: u32,
        modifiers: egui::Modifiers,
    ) -> f64 {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let mut v = 100.0_f64;
        let mut field = |ctx: &egui::Context, events: Vec<egui::Event>| {
            let out = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    value_field(
                        ui,
                        egui::vec2(120.0, 28.0),
                        Prefix::Icon(icon::LINE_SEGMENT),
                        &mut v,
                        scrub.clone(),
                        |d| d.custom_formatter(number(2)),
                    );
                },
            );
            // The painted ground, not the response rect: that shrinks if the prefix strip stops sensing.
            out.shapes
                .iter()
                .find_map(|c| match &c.shape {
                    egui::Shape::Rect(r) if (r.rect.height() - 28.0).abs() < 0.51 => Some(r.rect),
                    _ => None,
                })
                .expect("the field paints its ground")
        };
        field(&ctx, vec![egui::Event::ModifiersChanged(modifiers)]);
        let rect = field(&ctx, Vec::new());
        let from = if start_in_prefix {
            egui::pos2(rect.left() + FIELD_PAD_X + 4.0, rect.center().y)
        } else {
            rect.center()
        };
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        let to = egui::pos2(from.x + dx, from.y);
        field(
            &ctx,
            vec![egui::Event::PointerMoved(from), button(from, true)],
        );
        for step in 1..=steps {
            let at = egui::pos2(from.x + dx * step as f32 / steps as f32, from.y);
            field(&ctx, vec![egui::Event::PointerMoved(at)]);
        }
        field(&ctx, vec![button(to, false)]);
        v
    }

    /// A press on a whole field holding 10.37, held still for a second and let go:
    /// the value it ends on, and whether any frame reported it changed.
    fn held_still(start_in_prefix: bool) -> (f64, bool) {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let mut v = 10.37_f64;
        let mut time = 0.0;
        let mut changed = false;
        let mut field = |ctx: &egui::Context, events: Vec<egui::Event>| {
            time += 1.0 / 60.0;
            let mut rect = egui::Rect::NOTHING;
            let _ = ctx.run_ui(
                egui::RawInput {
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ui| {
                    let resp = value_field(
                        ui,
                        egui::vec2(120.0, 28.0),
                        Prefix::Icon(icon::LINE_SEGMENT),
                        &mut v,
                        Scrub::whole(0.5),
                        |d| d.custom_formatter(number(2)),
                    );
                    changed |= resp.changed();
                    rect = resp.rect;
                },
            );
            rect
        };
        field(&ctx, Vec::new());
        let rect = field(&ctx, Vec::new());
        let at = match start_in_prefix {
            true => egui::pos2(rect.left() + 3.0, rect.center().y),
            false => rect.right_center() - egui::vec2(20.0, 0.0),
        };
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        field(&ctx, vec![egui::Event::PointerMoved(at), button(true)]);
        // Past egui's `max_click_duration` (0.8 s), when a still press becomes a drag.
        for _ in 0..60 {
            field(&ctx, Vec::new());
        }
        field(&ctx, vec![button(false)]);
        field(&ctx, Vec::new());
        (v, changed)
    }

    /// A still press held past the click window neither rounds a stored fraction
    /// nor reports a change, on the digits or on the prefix.
    /// flip: the digits' settle running on a drag that did not move the value →
    /// fails at "digits"; `scrub_strip` writing before the gesture travels → fails
    /// at "prefix".
    #[test]
    fn a_still_press_leaves_a_fraction_alone() {
        assert_eq!(held_still(false), (10.37, false), "digits");
        assert_eq!(held_still(true), (10.37, false), "prefix");
    }

    /// A drag on the prefix straight down travels without moving the number, so
    /// the valve holds no moved edit: a lossy seed is never previewed or committed.
    /// flip: `ui::moved_by_hand` without its `drag_moved_nothing` term → fails at
    /// "not moved".
    #[test]
    fn a_drag_that_moves_no_number_moves_no_valve() {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let mut v = 8.0_f64;
        let mut moved = false;
        let mut field = |ctx: &egui::Context, events: Vec<egui::Event>| {
            let mut rect = egui::Rect::NOTHING;
            let _ = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    let resp = value_field(
                        ui,
                        egui::vec2(120.0, 28.0),
                        Prefix::Icon(icon::LINE_SEGMENT),
                        &mut v,
                        Scrub::whole(0.5),
                        |d| d,
                    );
                    moved |= crate::ui::valve(&resp).moved;
                    rect = resp.rect;
                },
            );
            rect
        };
        field(&ctx, Vec::new());
        let rect = field(&ctx, Vec::new());
        let from = egui::pos2(rect.left() + 3.0, rect.center().y);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        field(
            &ctx,
            vec![egui::Event::PointerMoved(from), button(from, true)],
        );
        for step in 1..=30 {
            let at = from + egui::vec2(0.0, step as f32);
            field(&ctx, vec![egui::Event::PointerMoved(at)]);
        }
        field(&ctx, vec![button(from + egui::vec2(0.0, 30.0), false)]);
        assert_eq!(v, 8.0, "fixture: the number did not move");
        assert!(!moved, "not moved");
    }

    /// A scrub starting on the prefix strip lands where one starting on the digits does; the two are different arithmetic paths.
    #[test]
    fn a_scrub_starting_on_the_prefix_moves_the_value_the_same_way() {
        // 37px is not a whole number of steps.
        for scrub in [Scrub::whole(0.5), Scrub::whole(0.25), Scrub::fine(0.02, 2)] {
            let digits = drag(scrub.clone(), false, 37.0);
            let prefix = drag(scrub.clone(), true, 37.0);
            assert_ne!(digits, 100.0, "{scrub:?}: the digits did not scrub at all");
            assert_eq!(
                digits, prefix,
                "{scrub:?}: dragging the prefix landed somewhere else than dragging \
                 the number"
            );
        }
    }

    /// With `Shift` held, the prefix scrubs as finely as the digits do.
    /// flip: `scrub_strip` ignoring `Shift` → fails at "Shift on the prefix".
    #[test]
    fn a_shift_scrub_on_the_prefix_is_as_fine_as_on_the_digits() {
        let scrub = Scrub::whole(0.5);
        let shift = egui::Modifiers::SHIFT;
        let digits = drag_holding(scrub.clone(), false, 40.0, 4, shift);
        let prefix = drag_holding(scrub.clone(), true, 40.0, 4, shift);
        assert!(
            digits > 100.0 && digits < 105.0,
            "fixture: Shift slowed the digits, which moved {digits}"
        );
        assert_eq!(prefix, digits, "Shift on the prefix");
    }

    /// A slow hand on a slow field's prefix moves the value as far as on its digits, though no single pass makes a whole unit.
    #[test]
    fn a_slow_scrub_on_the_prefix_keeps_its_fraction_between_passes() {
        // 0.05 a point: 2pt a pass is a tenth of a unit, 80pt is four units.
        let scrub = Scrub::whole(0.1);
        let digits = drag_in_steps(scrub.clone(), false, 80.0, 40);
        let prefix = drag_in_steps(scrub.clone(), true, 80.0, 40);
        assert_eq!(
            digits, 104.0,
            "the digits are the reference and moved {digits}"
        );
        assert_eq!(prefix, digits, "the prefix strip dropped its slivers");
    }

    /// Scrubbing a `Scrub::whole` field lands on whole units, while a fine field keeps its fraction.
    #[test]
    fn scrubbing_a_whole_field_never_lands_on_a_fraction() {
        for dx in [7.0_f32, 13.0, 37.0, -23.0, 101.0] {
            for start_in_prefix in [false, true] {
                let got = drag(Scrub::whole(0.5), start_in_prefix, dx);
                assert_eq!(
                    got,
                    got.round(),
                    "a {dx}px drag (prefix: {start_in_prefix}) left {got}"
                );
            }
        }
        let fine = drag(Scrub::fine(0.02, 2), false, 37.0);
        assert_ne!(fine, fine.round(), "a fine field lost its fraction: {fine}");
    }

    /// `Scrub::settle` rounds a drag to whole units and clamps after rounding; typing is never rounded.
    #[test]
    fn a_whole_field_still_accepts_a_typed_fraction() {
        let scrub = Scrub::whole(0.5);
        assert_eq!(scrub.settle(109.25), 109.0, "a drag settles");
        let bounded = Scrub::whole(0.5).range(0.0..=100.0);
        assert_eq!(bounded.settle(150.0), 100.0);
        assert_eq!(bounded.settle(-5.0), 0.0);
        let fractional = Scrub::whole(0.5).range(0.0..=99.4);
        assert_eq!(fractional.settle(99.4), 99.0);
    }

    /// Two fields in one row share no widget id, asserted through egui's clash overlay.
    #[test]
    fn a_row_of_value_fields_has_no_id_clash() {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        // Set, not read: egui defaults this to `cfg!(debug_assertions)`.
        ctx.options_mut(|o| o.warn_on_id_clash = true);
        assert!(
            ctx.options(|o| o.warn_on_id_clash),
            "the clash warning is off, so this test cannot fail"
        );

        let mut a = 80.0_f64;
        let mut b = 80.0_f64;
        let out = ctx.run_ui(Default::default(), |ui| {
            ui.set_max_width(300.0);
            ui.horizontal(|ui| {
                for (p, v) in [(Prefix::Text("X"), &mut a), (Prefix::Text("Y"), &mut b)] {
                    value_field(ui, egui::vec2(120.0, 28.0), p, v, Scrub::whole(0.5), |d| {
                        d.custom_formatter(number(2))
                    });
                }
            });
        });

        let complaints: Vec<String> = out
            .shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Text(t) if t.galley.text().contains("use of widget") => {
                    Some(t.galley.text().to_string())
                }
                _ => None,
            })
            .collect();
        assert!(
            complaints.is_empty(),
            "egui reported an id clash between two fields in one row: {complaints:?}"
        );
    }

    /// Each field's prefix strip scrubs only its own number.
    #[test]
    fn each_fields_prefix_scrubs_only_its_own_number() {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});

        let (mut a, mut b) = (80.0_f64, 80.0_f64);
        let run = |events: Vec<egui::Event>, a: &mut f64, b: &mut f64| {
            let out = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    ui.set_max_width(300.0);
                    ui.horizontal(|ui| {
                        for (p, v) in [(Prefix::Text("X"), &mut *a), (Prefix::Text("Y"), &mut *b)] {
                            value_field(
                                ui,
                                egui::vec2(120.0, 28.0),
                                p,
                                v,
                                Scrub::whole(0.5),
                                |d| d.custom_formatter(number(2)),
                            );
                        }
                    });
                },
            );
            out.shapes
                .iter()
                .filter_map(|c| match &c.shape {
                    egui::Shape::Rect(r) if (r.rect.height() - 28.0).abs() < 0.51 => Some(r.rect),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        run(Vec::new(), &mut a, &mut b);
        let grounds = run(Vec::new(), &mut a, &mut b);
        assert_eq!(grounds.len(), 2, "expected two field grounds: {grounds:?}");

        // The second field's prefix, so a mis-wired strip moves the first field.
        let from = egui::pos2(grounds[1].left() + FIELD_PAD_X + 4.0, grounds[1].center().y);
        let to = egui::pos2(from.x + 40.0, from.y);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        run(
            vec![egui::Event::PointerMoved(from), button(from, true)],
            &mut a,
            &mut b,
        );
        run(vec![egui::Event::PointerMoved(to)], &mut a, &mut b);
        run(vec![button(to, false)], &mut a, &mut b);

        assert_eq!(a, 80.0, "the first field moved when the second was dragged");
        assert!(b > 80.0, "the second field's prefix did not scrub it: {b}");
    }

    /// A fine field keeps the tenths of the star's 38.2% ratio under a drag, where a whole field destroys them.
    #[test]
    fn a_fine_field_keeps_the_tenths_a_whole_one_destroys() {
        /// Drags 8px right from `start` and collects the distinct values passed through.
        fn sweep(scrub: Scrub, start: f64) -> Vec<f64> {
            let ctx = crate::theme::test_context();
            theme::install(&ctx);
            let _ = ctx.run_ui(Default::default(), |_| {});
            let mut v = start;
            let mut seen = Vec::new();
            let run = |events: Vec<egui::Event>, v: &mut f64| {
                let out = ctx.run_ui(
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        value_field(
                            ui,
                            egui::vec2(120.0, 28.0),
                            Prefix::Icon(crate::theme::icon::ANGLE),
                            v,
                            scrub.clone(),
                            |d| d.suffix("%").max_decimals(1),
                        );
                    },
                );
                out.shapes.iter().find_map(|c| match &c.shape {
                    egui::Shape::Rect(r) if (r.rect.height() - 28.0).abs() < 0.51 => Some(r.rect),
                    _ => None,
                })
            };
            run(Vec::new(), &mut v);
            let rect = run(Vec::new(), &mut v).expect("the field paints its ground");
            let from = rect.center();
            let button = |pos, pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            run(
                vec![egui::Event::PointerMoved(from), button(from, true)],
                &mut v,
            );
            for px in 1..=8 {
                run(
                    vec![egui::Event::PointerMoved(egui::pos2(
                        from.x + px as f32,
                        from.y,
                    ))],
                    &mut v,
                );
                if seen.last() != Some(&v) {
                    seen.push(v);
                }
            }
            seen
        }

        // The inner-ratio field: every step stays on a tenth and the golden section survives.
        let fine = sweep(Scrub::fine(0.25, 1).range(5.0..=100.0), 38.2);
        for v in &fine {
            assert!(
                ((v * 10.0).round() - v * 10.0).abs() < 1e-9,
                "a tenths field produced {v}: {fine:?}"
            );
        }
        assert!(
            fine.iter().any(|v| (v - 38.2).abs() < 1e-9),
            "the golden section did not survive the start of the drag: {fine:?}"
        );

        // The first entry is the value before egui's drag threshold, so assert on what follows.
        let whole = sweep(Scrub::whole(0.25).range(5.0..=100.0), 38.2);
        let after: Vec<f64> = whole.iter().copied().skip(1).collect();
        assert!(!after.is_empty(), "the whole field never moved: {whole:?}");
        assert!(
            after.iter().all(|v| *v == v.round()),
            "a whole field produced a fraction: {whole:?}"
        );
        assert!(
            !after.iter().any(|v| (v - 38.2).abs() < 1e-9),
            "the whole rule was supposed to lose the golden section: {whole:?}"
        );
        assert_ne!(fine, whole, "the two rules are indistinguishable here");
    }

    /// An inverted `Scrub` range is swapped (as egui does) rather than panicking in `f64::clamp`; a NaN bound falls back to the field limit.
    ///
    /// A document-derived bound (an image fill's Crop scale) can invert.
    ///
    /// flip: restoring `self.range = range` → the first assertion panics inside `f64::clamp`.
    #[test]
    fn an_inverted_scrub_range_is_put_the_right_way_round_rather_than_fatal() {
        let inverted = Scrub::fine(0.5, 2).range(12_000.0..=10_000.0);
        assert_eq!(
            inverted.settle(0.0),
            10_000.0,
            "the floor is the smaller of the two, not the one written first"
        );
        assert_eq!(
            inverted.settle(13_000.0),
            12_000.0,
            "and the ceiling is the larger"
        );
        assert_eq!(
            inverted.settle(11_000.0),
            11_000.0,
            "so the interval between them is what the range means"
        );
        // Swapping a `NaN` bound would pin the field to one number.
        let nanny = Scrub::fine(0.5, 2).range(f64::NAN..=10_000.0);
        assert_eq!(
            nanny.settle(99_999.0),
            99_999.0,
            "the field limit, not a pinned bound"
        );

        assert_eq!(
            Scrub::fine(0.5, 2).range(0.0..=10_000.0).settle(12_000.0),
            10_000.0
        );

        let landed = drag(Scrub::fine(0.5, 2).range(12_000.0..=10_000.0), false, 24.0);
        assert!(
            landed.is_finite(),
            "a drag on a field with an inverted range must return a number: {landed}"
        );
        let on_prefix = drag(Scrub::fine(0.5, 2).range(12_000.0..=10_000.0), true, 24.0);
        assert!(
            on_prefix.is_finite(),
            "and so must one started on the prefix strip, which is the other door \
             into `settle`: {on_prefix}"
        );
    }

    /// Every `Scrub` stops at `FIELD_LIMIT`, an open-ended range included.
    /// flip: `Scrub::range` without its `limit` → fails at "no ceiling past the limit".
    #[test]
    fn a_scrub_never_reaches_past_the_field_limit() {
        assert_eq!(Scrub::whole(0.5).settle(1e50), FIELD_LIMIT, "the default");
        assert_eq!(
            Scrub::whole(0.5).range(0.0..=f64::MAX).settle(1e50),
            FIELD_LIMIT,
            "no ceiling past the limit"
        );
        assert_eq!(
            Scrub::whole(0.5).range(0.0..=f64::MAX).settle(-5.0),
            0.0,
            "the caller's floor kept"
        );
    }
}

#[cfg(test)]
mod meter_tests {
    use super::*;

    /// One painted `value_field_metered` with a signed meter as its ground, zero
    /// tick and bar rects, from `.shapes`.
    ///
    /// The tick and bar share a colour and are taken in paint order (the tick first).
    fn parts(frac: f32) -> (egui::Rect, egui::Rect, egui::Rect) {
        let (ground, wash) = painted(Meter::Signed(frac));
        assert_eq!(
            wash.len(),
            2,
            "a metered field paints a tick and a bar, in that order"
        );
        (ground, wash[0], wash[1])
    }

    /// One painted `value_field_metered` as its ground and its wash rects, in paint order.
    fn painted(meter: Meter) -> (egui::Rect, Vec<egui::Rect>) {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let mut value = 40.0_f64;
        let out = ctx.run_ui(Default::default(), |ui| {
            value_field_metered(
                ui,
                egui::vec2(180.0, 26.0),
                Prefix::Text("Contrast"),
                meter,
                &mut value,
                Scrub::whole(0.25).range(-100.0..=100.0),
                |d| d,
            );
        });
        let rects = |want: egui::Color32| -> Vec<egui::Rect> {
            out.shapes
                .iter()
                .filter_map(|c| match &c.shape {
                    egui::Shape::Rect(r) if r.fill == want => Some(r.rect),
                    _ => None,
                })
                .collect()
        };
        (
            rects(color::field())
                .first()
                .copied()
                .expect("the field paints a ground"),
            rects(meter_wash()),
        )
    }

    /// An amount has no tick and fills from the left edge: half at 0.5, the whole
    /// ink at 1, nothing at 0.
    /// flip: `Meter::Amount` measured from the middle as a signed bar is → fails at
    /// "starts at the left edge".
    #[test]
    fn an_amount_fills_from_the_left_edge_across_the_whole_field() {
        let (ground, wash) = painted(Meter::Amount(0.5));
        let ink = ground.shrink(FIELD_BORDER_H / 2.0);
        assert_eq!(wash.len(), 1, "an amount paints its bar and no zero tick");
        let bar = wash[0];
        assert!(
            (bar.left() - ink.left()).abs() < 0.51,
            "the bar starts at the left edge: {bar:?} in {ink:?}"
        );
        assert!(
            (bar.width() - ink.width() / 2.0).abs() < 0.51,
            "half an amount fills half the field: {} of {}",
            bar.width(),
            ink.width()
        );
        let (_, full) = painted(Meter::Amount(1.0));
        assert!(
            (full[0].width() - ink.width()).abs() < 0.51,
            "all of it at 1"
        );
        let (_, empty) = painted(Meter::Amount(0.0));
        assert_eq!(empty[0].width(), 0.0, "nothing at 0");
    }

    /// The bar grows from the middle and the two signs mirror (one sign alone also fits a left-anchored bar).
    #[test]
    fn the_meter_grows_from_the_middle_and_mirrors_across_it() {
        let (ground, _, plus) = parts(0.5);
        let (_, _, minus) = parts(-0.5);
        // Inside the hairline: the bar clears half of `FIELD_BORDER_H` at each edge.
        let ink = ground.shrink(FIELD_BORDER_H / 2.0);
        let mid = ink.center().x;

        assert!(
            ground.contains_rect(plus) && ground.contains_rect(minus),
            "a bar escaped its field: +{plus:?} −{minus:?} in ground {ground:?}"
        );
        assert!(
            (plus.left() - mid).abs() < 0.51 && (minus.right() - mid).abs() < 0.51,
            "the bars must meet at the field's middle ({mid}): + starts at {} and \
             − ends at {}",
            plus.left(),
            minus.right()
        );
        // Half the travel is a quarter of the field.
        for (name, bar) in [("+0.5", plus), ("-0.5", minus)] {
            assert!(
                (bar.width() - ink.width() * 0.25).abs() < 0.51,
                "a bar at {name} is {} wide where a quarter of the field is {}",
                bar.width(),
                ink.width() * 0.25
            );
            assert!(
                (bar.height() - ink.height()).abs() < 0.51,
                "the {name} bar is {} tall in {} of field ink",
                bar.height(),
                ink.height()
            );
        }
    }

    /// A metered field's value is right-aligned (past the field's middle); a plain field's sits by its prefix.
    #[test]
    fn a_metered_fields_value_sits_at_the_far_end_where_a_plain_ones_sits_by_its_label() {
        fn digits_x(metered: bool) -> (f32, egui::Rect) {
            let ctx = crate::theme::test_context();
            theme::install(&ctx);
            let _ = ctx.run_ui(Default::default(), |_| {});
            let mut value = 40.0_f64;
            let mut field = egui::Rect::ZERO;
            let out = ctx.run_ui(Default::default(), |ui| {
                let size = egui::vec2(180.0, 26.0);
                field = match metered {
                    true => value_field_metered(
                        ui,
                        size,
                        Prefix::Text("Contrast"),
                        Meter::Signed(0.4),
                        &mut value,
                        Scrub::whole(0.25).range(-100.0..=100.0),
                        |d| d,
                    ),
                    false => value_field(
                        ui,
                        size,
                        Prefix::Text("Contrast"),
                        &mut value,
                        Scrub::whole(0.25).range(-100.0..=100.0),
                        |d| d,
                    ),
                }
                .rect;
            });
            // The number is the rightmost text; the prefix is laid out first.
            let x = out
                .shapes
                .iter()
                .filter_map(|c| match &c.shape {
                    egui::Shape::Text(t) => Some(t.pos.x),
                    _ => None,
                })
                .fold(f32::NEG_INFINITY, f32::max);
            (x, field)
        }

        let (metered, field) = digits_x(true);
        let (plain, _) = digits_x(false);
        assert!(
            metered > plain,
            "the metered field's number is at {metered} and the plain one's at \
             {plain} — the metered one has to be further right"
        );
        assert!(
            metered > field.center().x,
            "the metered number sits at {metered}, left of the field's middle at {}",
            field.center().x
        );
    }

    /// Zero paints no bar and either extreme fills half the field.
    #[test]
    fn the_meter_is_empty_at_zero_and_fills_one_half_at_each_extreme() {
        let (_, _, empty) = parts(0.0);
        assert_eq!(
            empty.width(),
            0.0,
            "an unadjusted row must draw no bar — only its zero tick"
        );

        for (name, frac) in [("+1", 1.0_f32), ("-1", -1.0)] {
            let (ground, _, full) = parts(frac);
            let ink = ground.shrink(FIELD_BORDER_H / 2.0);
            assert!(
                (full.width() - ink.width() / 2.0).abs() < 0.51,
                "a bar at {name} is {} wide where half the field's ink is {}",
                full.width(),
                ink.width() / 2.0
            );
            assert!(
                ground.contains_rect(full),
                "the {name} bar ran outside its field: {full:?} in {ground:?}"
            );
        }
    }

    /// The zero tick is a hairline at the field's middle at every value, nonzero included, stopping short of the border.
    #[test]
    fn the_zero_tick_is_a_hairline_at_the_middle_whatever_the_value() {
        for (name, frac) in [("0", 0.0_f32), ("+0.4", 0.4), ("-1", -1.0)] {
            let (ground, tick, _) = parts(frac);
            let ink = ground.shrink(FIELD_BORDER_H / 2.0);
            assert!(
                (tick.width() - METER_TICK_W).abs() < 0.01,
                "the tick at {name} is {} wide, not the hairline it has to be",
                tick.width()
            );
            assert!(
                (tick.center().x - ink.center().x).abs() < 0.51,
                "the tick at {name} sits at {} where the field's middle is {}",
                tick.center().x,
                ink.center().x
            );
            assert!(
                (tick.height() - ink.height()).abs() < 0.51,
                "the tick at {name} is {} tall in {} of ink",
                tick.height(),
                ink.height()
            );
            assert!(
                tick.top() > ground.top() && tick.bottom() < ground.bottom(),
                "the tick at {name} touches the field's border: {tick:?} in {ground:?}"
            );
        }
    }

    /// Each pair of bar corners rounds only when the bar reaches that end, for both signs.
    #[test]
    fn a_bars_corners_are_square_except_where_it_meets_an_edge() {
        let corners = |frac: f32| {
            let ctx = crate::theme::test_context();
            theme::install(&ctx);
            let _ = ctx.run_ui(Default::default(), |_| {});
            let mut value = 40.0_f64;
            let out = ctx.run_ui(Default::default(), |ui| {
                value_field_metered(
                    ui,
                    egui::vec2(180.0, 26.0),
                    Prefix::Text("Contrast"),
                    Meter::Signed(frac),
                    &mut value,
                    Scrub::whole(0.25).range(-100.0..=100.0),
                    |d| d,
                );
            });
            // The second wash rect is the bar; the first is the square zero tick.
            let washes: Vec<egui::CornerRadius> = out
                .shapes
                .iter()
                .filter_map(|c| match &c.shape {
                    egui::Shape::Rect(r) if r.fill == meter_wash() => Some(r.corner_radius),
                    _ => None,
                })
                .collect();
            assert_eq!(washes.len(), 2, "a tick and a bar");
            washes[1]
        };

        for (name, frac) in [("+0.5", 0.5_f32), ("-0.5", -0.5)] {
            let part = corners(frac);
            assert_eq!(
                (part.nw, part.sw, part.ne, part.se),
                (0, 0, 0, 0),
                "the {name} bar touches neither edge, so every corner is square — \
                 a rounded one is a capsule floating in the field"
            );
        }

        let right = corners(1.0);
        assert_eq!(
            (right.ne, right.se),
            (5, 5),
            "at +1 the bar meets the field's right corners and must follow them"
        );
        assert_eq!(
            (right.nw, right.sw),
            (0, 0),
            "and its left end is still in the middle of the field"
        );

        let left = corners(-1.0);
        assert_eq!(
            (left.nw, left.sw),
            (5, 5),
            "at −1 it meets the left corners — the pair the old left-anchored bar \
             rounded unconditionally"
        );
        assert_eq!(
            (left.ne, left.se),
            (0, 0),
            "and its right end is the middle"
        );
    }
}

#[cfg(test)]
mod slider_ink_tests {
    //! How far a `slider`'s drawing leaves the row it allocates.

    use super::*;

    /// The knob's shadow bleeds exactly one point below the row and the other three sides are tight.
    ///
    /// flip: shadow offset `center().y + 1.0` to `+ 2.0` → the bottom assertion fails (`2` against `1`); to `center().y` → it fails the other way.
    #[test]
    fn a_sliders_shadow_leaves_the_row_by_exactly_one_point() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut value = 0.5_f64;
        let mut row = egui::Rect::NOTHING;
        let out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(400.0, 200.0),
                )),
                ..Default::default()
            },
            |ui| {
                row = slider(ui, 120.0, &mut value, 0.0..=1.0).rect;
            },
        );
        let ink = out
            .shapes
            .iter()
            .map(|c| c.shape.visual_bounding_rect())
            .filter(|r| r.is_finite() && r.is_positive())
            .reduce(|a, b| a.union(b))
            .expect("the slider painted something");

        assert_eq!(row.height(), SLIDER_H, "the row is the constant");
        assert_eq!(
            (ink.max.y - row.max.y).round(),
            1.0,
            "the shadow's reach below the row moved: row {row:?}, ink {ink:?}"
        );
        for (side, over) in [
            ("top", row.min.y - ink.min.y),
            ("left", row.min.x - ink.min.x),
            ("right", ink.max.x - row.max.x),
        ] {
            assert!(
                over <= 0.0,
                "the drawing grew {side}wards out of its row by {over}: \
                 row {row:?}, ink {ink:?}"
            );
        }
    }
}

#[cfg(test)]
mod selection_tests {
    use super::*;

    /// Selected digits stay opaque in every helper that strips a `DragValue`'s chrome.
    ///
    /// `selection.stroke` is also the colour selected glyphs are repainted in, so a transparent `Stroke::NONE` hides them.
    #[test]
    fn selected_digits_are_never_painted_transparent() {
        for what in ["value_field", "bare_drag_value", "badge_field"] {
            let ctx = crate::theme::test_context();
            crate::theme::install(&ctx);
            let _ = ctx.run_ui(Default::default(), |_| {});

            let mut v = 12345.0_f64;
            let field = |ui: &mut egui::Ui, v: &mut f64| match what {
                "bare_drag_value" => field_row(ui, egui::vec2(120.0, 28.0), |ui| {
                    bare_drag_value(ui, v, |d| d.custom_formatter(number(2)))
                }),
                "badge_field" => badge_field(ui, "W", 120.0, v, Scrub::whole(0.5), |d| {
                    d.custom_formatter(number(2))
                }),
                _ => value_field(
                    ui,
                    egui::vec2(120.0, 28.0),
                    Prefix::Icon(icon::LINE_SEGMENT),
                    v,
                    Scrub::whole(0.5),
                    |d| d.custom_formatter(number(2)),
                ),
            };

            // A double-click puts a `DragValue` into keyboard editing.
            let mut rect = egui::Rect::NOTHING;
            let _ = ctx.run_ui(Default::default(), |ui| rect = field(ui, &mut v).rect);
            let c = rect.center();
            let click = |pressed| egui::Event::PointerButton {
                pos: c,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            let key = |k, modifiers| egui::Event::Key {
                key: k,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            };
            for evs in [
                vec![egui::Event::PointerMoved(c), click(true), click(false)],
                vec![click(true), click(false)],
                // Home, then Shift+End: select everything.
                vec![
                    key(egui::Key::Home, egui::Modifiers::NONE),
                    key(egui::Key::End, egui::Modifiers::SHIFT),
                ],
            ] {
                let _ = ctx.run_ui(
                    egui::RawInput {
                        events: evs,
                        ..Default::default()
                    },
                    |ui| {
                        field(ui, &mut v);
                    },
                );
            }

            let out = ctx.run_ui(Default::default(), |ui| {
                field(ui, &mut v);
            });
            let digits = out
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == "12345" => Some(t.galley.clone()),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("{what}: the field's digits were never painted"));
            let row = &digits.rows[0].row;

            // The selection fill is in this same mesh; without it the opaque-glyph check proves nothing.
            let fill = ctx.style_of(egui::Theme::Dark).visuals.selection.bg_fill;
            let selected = row
                .visuals
                .mesh
                .vertices
                .iter()
                .any(|v| v.color == fill && fill.a() > 0);
            assert!(
                selected,
                "{what}: nothing was selected, so this test proves nothing"
            );

            let glyphs = &row.visuals.mesh.vertices[row.visuals.glyph_vertex_range.clone()];
            assert!(
                glyphs.iter().any(|v| v.color.a() > 0),
                "{what}: every selected glyph was painted transparent — the digits are \
                 invisible behind the selection fill"
            );
        }
    }

    /// Every scrub field shows the two-way resize cursor over its digits, at either
    /// end of its range too, where egui's `DragValue` would pick a one-way one.
    ///
    /// flip: `scrub_cursor` doing nothing → fails at the first case, with
    /// `ResizeEast` at the bottom of the range.
    #[test]
    fn a_scrub_field_at_its_limit_shows_the_two_way_cursor() {
        for what in ["value_field", "bare_drag_value", "badge_field"] {
            for at in [0.0_f64, 100.0, 50.0] {
                let ctx = crate::theme::test_context();
                crate::theme::install(&ctx);
                let _ = ctx.run_ui(Default::default(), |_| {});

                let mut v = at;
                let scrub = || Scrub::whole(0.5).range(0.0..=100.0);
                let field = |ui: &mut egui::Ui, v: &mut f64| match what {
                    "bare_drag_value" => field_row(ui, egui::vec2(120.0, 28.0), |ui| {
                        bare_drag_value(ui, v, |d| d.range(0.0..=100.0).custom_formatter(number(0)))
                    }),
                    "badge_field" => badge_field(ui, "W", 120.0, v, scrub(), |d| {
                        d.custom_formatter(number(0))
                    }),
                    _ => value_field(
                        ui,
                        egui::vec2(120.0, 28.0),
                        Prefix::Icon(icon::LINE_SEGMENT),
                        v,
                        scrub(),
                        |d| d.custom_formatter(number(0)),
                    ),
                };
                let shown = format!("{at}");
                let out = ctx.run_ui(Default::default(), |ui| {
                    field(ui, &mut v);
                });
                let digits = out
                    .shapes
                    .iter()
                    .find_map(|s| match &s.shape {
                        egui::Shape::Text(t) if t.galley.text() == shown => {
                            Some(egui::Rect::from_min_size(t.pos, t.galley.size()).center())
                        }
                        _ => None,
                    })
                    .unwrap_or_else(|| panic!("{what}: the digits {shown} were never painted"));
                let mut icon = egui::CursorIcon::Default;
                for _ in 0..3 {
                    let raw = egui::RawInput {
                        events: vec![egui::Event::PointerMoved(digits)],
                        ..Default::default()
                    };
                    icon = ctx
                        .run_ui(raw, |ui| {
                            field(ui, &mut v);
                        })
                        .platform_output
                        .cursor_icon;
                }
                assert_eq!(
                    icon,
                    egui::CursorIcon::ResizeHorizontal,
                    "{what} at {at}: the two-way cursor over the digits"
                );
            }
        }
    }
}

#[cfg(test)]
mod expr_field_tests {
    use super::*;

    fn button(pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        }
    }

    /// One pass over a lone `value_field`, returning its painted ground for the next pass to aim at.
    fn pass(ctx: &egui::Context, v: &mut f64, events: Vec<egui::Event>) -> egui::Rect {
        let out = ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                value_field(
                    ui,
                    egui::vec2(120.0, 28.0),
                    Prefix::Text("W"),
                    v,
                    Scrub::whole(0.5),
                    |d| d.custom_formatter(number(2)),
                );
            },
        );
        let mut rect = egui::Rect::NOTHING;
        for c in &out.shapes {
            if let egui::Shape::Rect(r) = &c.shape
                && (r.rect.height() - 28.0).abs() < 0.51
            {
                rect = r.rect;
            }
        }
        rect
    }

    /// Types `text` into the field's keyboard face a character at a time, returning the value after each and after Enter.
    fn typed(text: &str) -> Vec<f64> {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut v = 100.0;
        pass(&ctx, &mut v, Vec::new());
        let rect = pass(&ctx, &mut v, Vec::new());
        let at = rect.center();
        // A click with no travel swaps the `DragValue` for a `TextEdit` and selects its digits.
        pass(
            &ctx,
            &mut v,
            vec![egui::Event::PointerMoved(at), button(at, true)],
        );
        pass(&ctx, &mut v, vec![button(at, false)]);
        assert_eq!(v, 100.0, "focusing the field must not have changed it");
        let mut trail = Vec::new();
        for ch in text.chars() {
            pass(&ctx, &mut v, vec![egui::Event::Text(ch.to_string())]);
            trail.push(v);
        }
        pass(
            &ctx,
            &mut v,
            vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }],
        );
        pass(&ctx, &mut v, Vec::new());
        trail.push(v);
        trail
    }

    /// A whole field typed into steps one unit a press of `↑`/`↓`, not by the
    /// scrub speed (which made 100 → 100.2).
    /// flip: `Scrub::speed_for` answering the scrub speed while typing → fails at
    /// "one ↑ is one unit".
    #[test]
    fn an_arrow_in_a_typed_into_field_steps_one_unit() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut v = 100.0;
        pass(&ctx, &mut v, Vec::new());
        let at = pass(&ctx, &mut v, Vec::new()).center();
        pass(
            &ctx,
            &mut v,
            vec![egui::Event::PointerMoved(at), button(at, true)],
        );
        pass(&ctx, &mut v, vec![button(at, false)]);
        let key = |key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        };
        pass(&ctx, &mut v, vec![key(egui::Key::ArrowUp)]);
        pass(&ctx, &mut v, Vec::new());
        assert_eq!(v, 101.0, "one ↑ is one unit");
        pass(&ctx, &mut v, vec![key(egui::Key::ArrowDown)]);
        pass(&ctx, &mut v, vec![key(egui::Key::ArrowDown)]);
        pass(&ctx, &mut v, Vec::new());
        assert_eq!(v, 99.0, "two ↓ are two units");
    }

    /// Focus `draw`'s number with a click, then press `key` (with `modifiers`)
    /// `n` times, returning the value after each press settles.
    fn arrows(
        mut v: f64,
        draw: impl Fn(&mut egui::Ui, &mut f64) -> egui::Response,
        key: egui::Key,
        modifiers: egui::Modifiers,
        n: usize,
    ) -> f64 {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let frame = |v: &mut f64, mut events: Vec<egui::Event>| {
            let mut rect = egui::Rect::NOTHING;
            events.insert(0, egui::Event::ModifiersChanged(modifiers));
            let _ = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| rect = draw(ui, v).rect,
            );
            rect
        };
        frame(&mut v, Vec::new());
        let rect = frame(&mut v, Vec::new());
        // Right of any prefix, on the digits.
        let at = rect.right_center() - egui::vec2(20.0, 0.0);
        frame(
            &mut v,
            vec![egui::Event::PointerMoved(at), button(at, true)],
        );
        frame(&mut v, vec![button(at, false)]);
        for _ in 0..n {
            let press = egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            };
            frame(&mut v, vec![press]);
            frame(&mut v, Vec::new());
        }
        v
    }

    /// Digits an IME commits, then Enter, count as a typed commit, as plainly
    /// typed digits do.
    /// flip: `note_typed_commit` with its own keystroke list (no IME commit) →
    /// fails at "typed".
    #[test]
    fn an_ime_committed_number_is_a_typed_commit() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut v = 100.0;
        let mut typed = false;
        let mut frame = |events: Vec<egui::Event>| {
            let mut rect = egui::Rect::NOTHING;
            let _ = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    let resp = value_field(
                        ui,
                        egui::vec2(120.0, 28.0),
                        Prefix::Text("W"),
                        &mut v,
                        Scrub::whole(0.5),
                        |d| d,
                    );
                    typed |= crate::ui::typed_commit(&resp);
                    rect = resp.rect;
                },
            );
            rect
        };
        frame(Vec::new());
        let at = frame(Vec::new()).right_center() - egui::vec2(20.0, 0.0);
        frame(vec![egui::Event::PointerMoved(at), button(at, true)]);
        frame(vec![button(at, false)]);
        frame(vec![egui::Event::Ime(egui::ImeEvent::Commit("42".into()))]);
        frame(vec![egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        }]);
        frame(Vec::new());
        assert!(typed, "typed");
    }

    /// A typed-into opacity `%` (a `bare_drag_value` as the paint row builds it)
    /// steps one a press, held to its range.
    /// flip: `bare_drag_value` stepping with no unit → fails at "one ↑ is one".
    #[test]
    fn an_arrow_in_a_typed_into_percentage_steps_one() {
        let pct = |ui: &mut egui::Ui, v: &mut f64| {
            ui.spacing_mut().interact_size.x = 60.0;
            bare_drag_value(ui, v, |d| {
                d.suffix("%")
                    .speed(crate::ui::scrub(0.5))
                    .max_decimals(0)
                    .range(0.0..=100.0)
            })
        };
        let none = egui::Modifiers::NONE;
        assert_eq!(
            arrows(50.0, pct, egui::Key::ArrowUp, none, 1),
            51.0,
            "one ↑ is one"
        );
        assert_eq!(arrows(50.0, pct, egui::Key::ArrowDown, none, 2), 48.0);
        assert_eq!(
            arrows(100.0, pct, egui::Key::ArrowUp, none, 1),
            100.0,
            "held to its range"
        );
    }

    /// A typed-into arrow step counts as moved for the edit valve, in a value field
    /// and a bare one, so Enter commits it.
    /// flip: `take_arrow_step` without its `arrow_stepped` mark → fails at "value
    /// field".
    #[test]
    fn an_arrow_step_moves_the_valve() {
        let moved = std::cell::Cell::new(false);
        let field = |ui: &mut egui::Ui, v: &mut f64| {
            let resp = value_field(
                ui,
                egui::vec2(120.0, 28.0),
                Prefix::Text("W"),
                v,
                Scrub::whole(0.5),
                |d| d,
            );
            moved.set(moved.get() | crate::ui::valve(&resp).moved);
            resp
        };
        let none = egui::Modifiers::NONE;
        assert_eq!(arrows(100.0, field, egui::Key::ArrowUp, none, 1), 101.0);
        assert!(moved.take(), "value field");
        let pct = |ui: &mut egui::Ui, v: &mut f64| {
            ui.spacing_mut().interact_size.x = 60.0;
            let resp = bare_drag_value(ui, v, |d| d.suffix("%").max_decimals(0));
            moved.set(moved.get() | crate::ui::valve(&resp).moved);
            resp
        };
        assert_eq!(arrows(50.0, pct, egui::Key::ArrowUp, none, 1), 51.0);
        assert!(moved.take(), "bare field");
    }

    /// A picker channel's arrows step the unit it shows, whatever its scrub speed.
    /// flip: `bare_drag_value_parsed` stepping by the caller's speed → fails at
    /// "two ↑ are two".
    #[test]
    fn an_arrow_in_a_slow_channel_steps_its_unit() {
        let channel = |ui: &mut egui::Ui, v: &mut f64| {
            ui.spacing_mut().interact_size.x = 60.0;
            bare_drag_value_parsed(
                ui,
                v,
                1.0,
                |d| {
                    d.range(0.0..=100.0)
                        .speed(crate::ui::scrub(0.5))
                        .max_decimals(0)
                        .update_while_editing(false)
                },
                crate::ui::field_math::eval,
            )
        };
        let none = egui::Modifiers::NONE;
        assert_eq!(
            arrows(47.0, channel, egui::Key::ArrowUp, none, 2),
            49.0,
            "two ↑ are two"
        );
    }

    /// A drag on a bare number that leaves it where it was moves no valve.
    /// flip: `bare_drag_value_with` without its `drag_moved_nothing` → fails at
    /// "not moved".
    #[test]
    fn a_bare_drag_that_moves_no_number_moves_no_valve() {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let mut v = 40.0_f64;
        let mut moved = false;
        let mut field = |ctx: &egui::Context, events: Vec<egui::Event>| {
            let mut rect = egui::Rect::NOTHING;
            let _ = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    ui.spacing_mut().interact_size.x = 60.0;
                    let resp = bare_drag_value(ui, &mut v, |d| {
                        d.suffix("%")
                            .speed(crate::ui::scrub(0.5))
                            .max_decimals(0)
                            .range(0.0..=100.0)
                    });
                    moved |= crate::ui::valve(&resp).moved;
                    rect = resp.rect;
                },
            );
            rect
        };
        field(&ctx, Vec::new());
        let rect = field(&ctx, Vec::new());
        let from = rect.center();
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        field(
            &ctx,
            vec![egui::Event::PointerMoved(from), button(from, true)],
        );
        // Along `x = y`, where a `DragValue`'s right and up cancel.
        for step in 1..=30 {
            let at = from + egui::vec2(step as f32, step as f32);
            field(&ctx, vec![egui::Event::PointerMoved(at)]);
        }
        field(&ctx, vec![button(from + egui::vec2(30.0, 30.0), false)]);
        assert_eq!(v, 40.0, "fixture: the number did not move");
        assert!(!moved, "not moved");
    }

    /// A value field at its bound stays there under `↑`, with `Shift` held too.
    /// flip: `take_arrow_step` matching bare arrows only → fails at "Shift".
    #[test]
    fn an_arrow_at_a_fields_bound_stays_there() {
        let field = |ui: &mut egui::Ui, v: &mut f64| {
            value_field(
                ui,
                egui::vec2(120.0, 28.0),
                Prefix::Text("W"),
                v,
                Scrub::whole(0.5).range(0.0..=100.0),
                |d| d,
            )
        };
        let up = egui::Key::ArrowUp;
        assert_eq!(arrows(100.0, field, up, egui::Modifiers::NONE, 1), 100.0);
        assert_eq!(
            arrows(100.0, field, up, egui::Modifiers::SHIFT, 1),
            100.0,
            "Shift"
        );
    }

    /// A width field takes `135*2` and reads 270; the trail pins that `135*` is rejected and the value stays 135.
    #[test]
    fn a_width_field_evaluates_the_sum_typed_into_it() {
        assert_eq!(
            typed("135*2"),
            vec![1.0, 13.0, 135.0, 135.0, 270.0, 270.0],
            "135*2 did not come out 270 — the last entry is after Enter"
        );
    }

    /// A plain number typed into a field is the number.
    #[test]
    fn a_plain_number_is_unaffected_by_the_parser_that_can_take_sums() {
        assert_eq!(*typed("42").last().unwrap(), 42.0);
        assert_eq!(*typed("33.5").last().unwrap(), 33.5);
        assert_eq!(*typed("-8").last().unwrap(), -8.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::test_support::{CARD, GAP, H, grounds, press};

    /// A stored value outside a field's range is shown, not rewritten, and an event-free frame reports no change.
    ///
    /// flip: removing `.clamp_existing_to_range(false)` → fails at the first assertion (1000 where 1200 was).
    #[test]
    fn a_stored_value_outside_a_fields_range_is_shown_rather_than_rewritten() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});

        let draw = |v: &mut f64| {
            let mut changed = false;
            let _ = ctx.run_ui(Default::default(), |ui| {
                let r = value_field(
                    ui,
                    egui::vec2(200.0, 28.0),
                    Prefix::Text("R"),
                    v,
                    Scrub::whole(1.0).range(0.0..=1000.0),
                    |d| d,
                );
                changed = r.changed();
            });
            changed
        };

        let mut out_of_range = 1200.0;
        let changed = draw(&mut out_of_range);
        assert_eq!(
            out_of_range, 1200.0,
            "the field draws what the document holds"
        );
        assert!(
            !changed,
            "and a frame nobody touched must not report a user edit"
        );

        // Control: an in-range value is equally quiet.
        let mut in_range = 500.0;
        let changed = draw(&mut in_range);
        assert_eq!(in_range, 500.0);
        assert!(!changed);
    }

    /// Paints one `value_field` in a card; returns the shapes and the field's id.
    fn paint_value_field(
        ctx: &egui::Context,
        prefix: Prefix,
        focus: Option<egui::Id>,
    ) -> (Vec<egui::Shape>, egui::Id) {
        let (shapes, id) = paint_value_field_holding(ctx, prefix, focus, 101.548);
        (shapes.into_iter().map(|c| c.shape).collect(), id)
    }

    /// `paint_value_field` holding `value`, its shapes with their clip rects.
    fn paint_value_field_holding(
        ctx: &egui::Context,
        prefix: Prefix,
        focus: Option<egui::Id>,
        value: f64,
    ) -> (Vec<egui::epaint::ClippedShape>, egui::Id) {
        let mut id = egui::Id::NULL;
        let out = ctx.run_ui(Default::default(), |ui| {
            ui.set_width(284.0);
            card(ui, |ui| {
                let w = ui.available_width();
                ui.horizontal(|ui| {
                    let mut v = value;
                    if let Some(f) = focus {
                        ui.ctx().memory_mut(|m| m.request_focus(f));
                    }
                    id = value_field(
                        ui,
                        egui::vec2(w, 28.0),
                        prefix,
                        &mut v,
                        Scrub::whole(0.5),
                        |d| d,
                    )
                    .id;
                });
            });
        });
        (out.shapes, id)
    }

    /// A field typed into while it holds a number longer than its box keeps the
    /// typing edge, and shows the whole number, caret end included.
    /// flip: `value_field_f64_marked` clipping the number while it is typed into
    /// → fails at "unclipped"; `typing_inside` asking for the whole widget rect →
    /// fails at "edge".
    #[test]
    fn a_long_number_typed_into_keeps_its_edge_and_its_caret_in_sight() {
        let strokes = |shapes: &[egui::epaint::ClippedShape]| {
            shapes
                .iter()
                .filter(|c| matches!(&c.shape, egui::Shape::Rect(r) if r.stroke.width > 0.0))
                .count()
        };
        // A context each: the edit's text buffer outlives a frame.
        let focused = |value: f64| {
            let ctx = crate::theme::test_context();
            theme::install(&ctx);
            let (_, id) = paint_value_field_holding(&ctx, Prefix::Text("W"), None, value);
            paint_value_field_holding(&ctx, Prefix::Text("W"), Some(id), value);
            paint_value_field_holding(&ctx, Prefix::Text("W"), Some(id), value).0
        };
        let short = focused(101.548);
        let long = focused(1e50);
        assert_eq!(strokes(&long), strokes(&short), "edge");
        let text = long
            .iter()
            .find_map(|c| match &c.shape {
                egui::Shape::Text(t) if t.galley.text().starts_with("1000") => {
                    Some((c.clip_rect, t.galley.rect.translate(t.pos.to_vec2())))
                }
                _ => None,
            })
            .expect("the long number is painted");
        assert!(text.0.contains_rect(text.1), "unclipped: {text:?}");
    }

    /// A field keeps the width it was given whatever it holds, a stored `1e50` included.
    /// flip: `value_field_f64_marked` adding the number with `allocate_ui_with_layout`
    /// → fails at "it grew" for `1e50`.
    #[test]
    fn a_value_field_holds_its_width_whatever_it_holds() {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});

        for width in [88.0_f32, 131.0] {
            for value in [
                1.0_f64,
                100.0,
                1000.0,
                9999.0,
                MAX_STROKE_WIDTH,
                -FIELD_LIMIT,
                1e50,
            ] {
                let out = ctx.run_ui(Default::default(), |ui| {
                    ui.set_max_width(300.0);
                    let mut v = value;
                    value_field(
                        ui,
                        egui::vec2(width, 28.0),
                        Prefix::Icon(icon::LINE_SEGMENT),
                        &mut v,
                        Scrub::whole(0.5),
                        |d| d.custom_formatter(number(2)),
                    );
                });
                let painted = out
                    .shapes
                    .iter()
                    .filter_map(|c| match &c.shape {
                        egui::Shape::Rect(r) if (r.rect.height() - 28.0).abs() < 0.51 => {
                            Some(r.rect.width())
                        }
                        _ => None,
                    })
                    .fold(0.0_f32, f32::max);
                assert!(
                    painted <= width + 0.51,
                    "a field asked for {width} painted {painted} holding {value} — it grew, \
                     and the card and the panel grow with it"
                );
            }
        }
    }

    /// The prefix glyph is painted in both the resting and the keyboard face of a field.
    #[test]
    fn a_value_fields_prefix_survives_being_typed_into() {
        for prefix in [Prefix::Text("W"), Prefix::Icon(icon::ROTATE_RIGHT)] {
            let ctx = crate::theme::test_context();
            theme::install(&ctx);
            paint_value_field(&ctx, prefix, None); // warm the font atlas

            let glyphs = |shapes: &[egui::Shape]| {
                shapes
                    .iter()
                    .filter(|s| match s {
                        egui::Shape::Text(t) => !t.galley.text().starts_with("101"),
                        _ => false,
                    })
                    .count()
            };

            let (idle, id) = paint_value_field(&ctx, prefix, None);
            paint_value_field(&ctx, prefix, Some(id)); // focus lands next frame
            let (focused, _) = paint_value_field(&ctx, prefix, Some(id));

            assert!(glyphs(&idle) > 0, "the prefix is not painted at rest");
            assert!(
                glyphs(&focused) > 0,
                "the prefix vanished while the field was being typed into"
            );
        }
    }

    /// Focusing a field does not move the value, and the only outline is the row's own.
    #[test]
    fn focusing_a_value_field_outlines_the_row_and_leaves_the_value_put() {
        for prefix in [Prefix::Text("W"), Prefix::Icon(icon::ROTATE_RIGHT)] {
            let ctx = crate::theme::test_context();
            theme::install(&ctx);
            paint_value_field(&ctx, prefix, None); // warm the font atlas

            let value_x = |shapes: &[egui::Shape]| {
                shapes
                    .iter()
                    .find_map(|s| match s {
                        egui::Shape::Text(t) if t.galley.text().starts_with("101") => Some(t.pos.x),
                        _ => None,
                    })
                    .expect("the value is painted")
            };
            let outlines = |shapes: &[egui::Shape]| {
                shapes
                    .iter()
                    .filter_map(|s| match s {
                        egui::Shape::Rect(r) if r.stroke.width > 0.0 => Some(r.rect),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            };

            let (idle, id) = paint_value_field(&ctx, prefix, None);
            paint_value_field(&ctx, prefix, Some(id)); // focus lands next frame
            let (focused, _) = paint_value_field(&ctx, prefix, Some(id));

            assert!(
                (value_x(&idle) - value_x(&focused)).abs() < 0.01,
                "the value moved on focus: {} -> {}",
                value_x(&idle),
                value_x(&focused)
            );

            let rings = outlines(&focused);
            let row = outlines(&idle)[0];
            assert!(
                rings.iter().all(|r| *r == row),
                "a focused field drew an outline that is not the row's {row:?}: {rings:?}"
            );
            assert!(
                value_x(&focused) - row.min.x >= 9.0,
                "the value sits {}px from the outline",
                value_x(&focused) - row.min.x
            );
        }
    }

    /// The window the wrap tests run in: room for two trigger bands and a gap, which `wrap_scrub` requires.
    const WINDOW: egui::Rect = egui::Rect {
        min: egui::Pos2::ZERO,
        max: egui::pos2(1200.0, 800.0),
    };

    /// Lays out one `value_field` over `v` fed `events`; returns its box and the full output.
    fn drive_value_field_out(
        ctx: &egui::Context,
        v: &mut f64,
        events: Vec<egui::Event>,
    ) -> (egui::Rect, egui::FullOutput) {
        let mut rect = egui::Rect::NOTHING;
        let out = ctx.run_ui(
            egui::RawInput {
                events,
                screen_rect: Some(WINDOW),
                ..Default::default()
            },
            |ui| {
                ui.set_width(284.0);
                rect = value_field(
                    ui,
                    egui::vec2(200.0, 28.0),
                    Prefix::Text("W"),
                    v,
                    Scrub::whole(1.0 / SCRUB_SCALE),
                    |d| d.custom_formatter(number(2)),
                )
                .rect;
            },
        );
        (rect, out)
    }

    fn drive_value_field(ctx: &egui::Context, v: &mut f64, events: Vec<egui::Event>) -> egui::Rect {
        drive_value_field_out(ctx, v, events).0
    }

    /// Where a pass asked the pointer to be moved to, if it did.
    fn wrapped_to(out: &egui::FullOutput) -> Option<egui::Pos2> {
        out.viewport_output.values().find_map(|v| {
            v.commands.iter().find_map(|c| match c {
                egui::ViewportCommand::CursorPosition(p) => Some(*p),
                _ => None,
            })
        })
    }

    /// How many decimal places the field painted this pass, read off the shapes.
    fn digits_shown(out: &egui::FullOutput) -> usize {
        let text = out
            .shapes
            .iter()
            .find_map(|c| match &c.shape {
                egui::Shape::Text(t) => {
                    let s = t.galley.text();
                    s.starts_with(|c: char| c.is_ascii_digit() || c == '-')
                        .then(|| s.to_owned())
                }
                _ => None,
            })
            .expect("the value is painted");
        text.split_once('.').map_or(0, |(_, frac)| frac.len())
    }

    /// A press on the prefix and a drag right moves the number; driven with real pointer events.
    #[test]
    fn dragging_a_value_field_by_its_prefix_moves_the_number() {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let mut v = 100.0_f64;
        let rect = drive_value_field(&ctx, &mut v, vec![]); // warm fonts and geometry

        let on_prefix = egui::pos2(rect.left() + 2.0, rect.center().y);
        drive_value_field(
            &ctx,
            &mut v,
            vec![egui::Event::PointerMoved(on_prefix), press(on_prefix, true)],
        );
        drive_value_field(
            &ctx,
            &mut v,
            vec![egui::Event::PointerMoved(on_prefix + egui::vec2(20.0, 0.0))],
        );
        assert!(
            v > 100.0,
            "a drag starting on the prefix left the value at {v}"
        );
        drive_value_field(
            &ctx,
            &mut v,
            vec![press(on_prefix + egui::vec2(20.0, 0.0), false)],
        );
    }

    /// A scrub that reaches the window's edge asks (via `CursorPosition`) for the pointer on the far side, horizontally only.
    #[test]
    fn a_scrub_that_reaches_an_edge_wraps_the_pointer_to_the_far_side() {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let mut v = 100.0_f64;
        let rect = drive_value_field(&ctx, &mut v, vec![]);
        let start = rect.center();

        drive_value_field(
            &ctx,
            &mut v,
            vec![egui::Event::PointerMoved(start), press(start, true)],
        );
        let at_edge = egui::pos2(WRAP_EDGE - 4.0, start.y);
        let (_, out) =
            drive_value_field_out(&ctx, &mut v, vec![egui::Event::PointerMoved(at_edge)]);

        let to = wrapped_to(&out).expect("reaching the left edge should wrap the pointer");
        assert!(
            to.x > WINDOW.right() - WRAP_EDGE * 3.0 && to.x < WINDOW.right() - WRAP_EDGE,
            "wrapped to {to:?}, which is not just inside the right-hand edge"
        );
        assert_eq!(to.y, at_edge.y, "the vertical axis must not be touched");

        let (_, quiet) = drive_value_field_out(
            &ctx,
            &mut v,
            vec![egui::Event::PointerMoved(egui::pos2(600.0, 400.0))],
        );
        assert!(
            wrapped_to(&quiet).is_none(),
            "a scrub in open space wrapped"
        );
    }

    /// The pass after a wrap does not move the value (`scrub_speed_for` zeroes the teleport's delta), and the next real move scrubs again.
    #[test]
    fn the_pass_after_a_wrap_swallows_the_teleports_own_delta() {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let mut v = 100.0_f64;
        let rect = drive_value_field(&ctx, &mut v, vec![]);
        let start = rect.center();
        drive_value_field(
            &ctx,
            &mut v,
            vec![egui::Event::PointerMoved(start), press(start, true)],
        );

        let at_edge = egui::pos2(WRAP_EDGE - 4.0, start.y);
        let (_, out) =
            drive_value_field_out(&ctx, &mut v, vec![egui::Event::PointerMoved(at_edge)]);
        let to = wrapped_to(&out).expect("the wrap");
        let before = v;

        drive_value_field(&ctx, &mut v, vec![egui::Event::PointerMoved(to)]);
        assert_eq!(
            v,
            before,
            "the teleport moved the value by {} — it must cost nothing but its own pass",
            v - before
        );

        drive_value_field(
            &ctx,
            &mut v,
            vec![egui::Event::PointerMoved(to - egui::vec2(20.0, 0.0))],
        );
        assert!(v < before, "the drag stopped scrubbing after the wrap: {v}");
    }

    /// A teleport is swallowed whenever it arrives, not only on the next pass; real motion in between scrubs normally.
    #[test]
    fn a_teleport_that_lands_late_is_still_swallowed() {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let mut v = 100.0_f64;
        let rect = drive_value_field(&ctx, &mut v, vec![]);
        let start = rect.center();
        drive_value_field(
            &ctx,
            &mut v,
            vec![egui::Event::PointerMoved(start), press(start, true)],
        );

        let edge = egui::pos2(WRAP_EDGE - 4.0, start.y);
        let (_, out) = drive_value_field_out(&ctx, &mut v, vec![egui::Event::PointerMoved(edge)]);
        let to = wrapped_to(&out).expect("the wrap");

        let mut at = edge;
        for _ in 0..4 {
            let before = v;
            at = egui::pos2(at.x + 3.0, at.y);
            let (_, quiet) =
                drive_value_field_out(&ctx, &mut v, vec![egui::Event::PointerMoved(at)]);
            assert!(
                wrapped_to(&quiet).is_none(),
                "a second wrap was requested while the first was still in flight"
            );
            assert!(
                v > before,
                "real movement during the wait stopped scrubbing at {v}"
            );
        }

        let before = v;
        drive_value_field(&ctx, &mut v, vec![egui::Event::PointerMoved(to)]);
        assert_eq!(
            v,
            before,
            "the late teleport moved the value by {}",
            v - before
        );

        drive_value_field(
            &ctx,
            &mut v,
            vec![egui::Event::PointerMoved(to - egui::vec2(15.0, 0.0))],
        );
        assert!(v < before, "the drag stopped scrubbing after the wrap: {v}");
    }

    /// A wrap does not change the digits shown (`number` pins the precision the zeroed speed would blow up).
    #[test]
    fn a_wrap_does_not_change_how_many_digits_a_field_shows() {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let mut v = 411.672_736_201_535_26_f64;
        let rect = drive_value_field(&ctx, &mut v, vec![]);
        let start = rect.center();
        drive_value_field(
            &ctx,
            &mut v,
            vec![egui::Event::PointerMoved(start), press(start, true)],
        );

        let edge = egui::pos2(WRAP_EDGE - 4.0, start.y);
        let (_, out) = drive_value_field_out(&ctx, &mut v, vec![egui::Event::PointerMoved(edge)]);
        let to = wrapped_to(&out).expect("the wrap");
        assert!(digits_shown(&out) <= 2, "before the teleport");

        let (_, landing) = drive_value_field_out(&ctx, &mut v, vec![egui::Event::PointerMoved(to)]);
        assert!(
            digits_shown(&landing) <= 2,
            "the teleport pass showed {} decimals",
            digits_shown(&landing)
        );
    }

    /// A wrap request the platform never answers is given up after `WRAP_GIVE_UP` passes, and a fresh one is allowed.
    #[test]
    fn an_unanswered_wrap_request_is_eventually_given_up_on() {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let mut v = 100.0_f64;
        let rect = drive_value_field(&ctx, &mut v, vec![]);
        let start = rect.center();
        drive_value_field(
            &ctx,
            &mut v,
            vec![egui::Event::PointerMoved(start), press(start, true)],
        );

        let edge = egui::pos2(WRAP_EDGE - 4.0, start.y);
        let (_, out) = drive_value_field_out(&ctx, &mut v, vec![egui::Event::PointerMoved(edge)]);
        assert!(wrapped_to(&out).is_some(), "the first request");

        for _ in 0..WRAP_GIVE_UP {
            drive_value_field(&ctx, &mut v, vec![egui::Event::PointerMoved(edge)]);
        }
        let (_, again) = drive_value_field_out(&ctx, &mut v, vec![egui::Event::PointerMoved(edge)]);
        assert!(
            wrapped_to(&again).is_some(),
            "after giving up, a fresh request should be allowed"
        );
    }

    /// The digits start one prefix width and one gap in from the field's edge.
    #[test]
    fn the_number_still_sits_a_prefix_and_a_gap_from_the_fields_edge() {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        for prefix in [
            Prefix::Text("W"),
            Prefix::Icon(icon::ROTATE_RIGHT),
            Prefix::Label("flex-grow"),
        ] {
            paint_value_field(&ctx, prefix, None); // warm the font atlas
            let (shapes, _) = paint_value_field(&ctx, prefix, None);
            let texts: Vec<_> = shapes
                .iter()
                .filter_map(|s| match s {
                    egui::Shape::Text(t) => Some((t.pos.x, t.galley.text().to_owned())),
                    _ => None,
                })
                .collect();
            let value = texts
                .iter()
                .find(|(_, t)| t.starts_with("101"))
                .expect("the value is painted");
            let label = texts
                .iter()
                .find(|(_, t)| !t.starts_with("101"))
                .expect("the prefix is painted");
            let want = ctx.fonts_mut(|f| {
                let lead = match prefix {
                    Prefix::Text(t) => f.layout_no_wrap(
                        t.to_owned(),
                        egui::FontId::proportional(PREFIX_PT),
                        egui::Color32::WHITE,
                    ),
                    Prefix::Icon(g) => f.layout_no_wrap(
                        g.to_owned(),
                        theme::icon_font(PREFIX_ICON_PT),
                        egui::Color32::WHITE,
                    ),
                    Prefix::Label(t) => f.layout_no_wrap(
                        t.to_owned(),
                        egui::FontId::proportional(SUFFIX_PT),
                        egui::Color32::WHITE,
                    ),
                };
                (lead.size().x + PREFIX_GAP).round()
            });
            assert!(
                (value.0 - label.0 - want).abs() < 0.51,
                "the number is {} from the prefix, not {want}",
                value.0 - label.0
            );
        }
    }

    /// A bare field's number starts where a prefix would, with no gap reserved.
    /// flip: `prefix_inset` reserving the gap for an empty run → fails at "where `W` stands".
    #[test]
    fn a_bare_field_reserves_no_prefix_gap() {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let x_of = |prefix: Prefix, starts: &str| {
            paint_value_field(&ctx, prefix, None);
            let (shapes, _) = paint_value_field(&ctx, prefix, None);
            shapes
                .iter()
                .find_map(|s| match s {
                    egui::Shape::Text(t) if t.galley.text().starts_with(starts) => Some(t.pos.x),
                    _ => None,
                })
                .expect("painted")
        };
        let prefix_at = x_of(Prefix::Text("W"), "W");
        let bare_at = x_of(Prefix::Text(""), "101");
        assert!(
            (bare_at - prefix_at).abs() < 0.51,
            "the bare number is at {bare_at}, not where `W` stands at {prefix_at}"
        );
    }

    /// Fields and the button beside them paint grounds of the requested height on one baseline (`FIELD_BORDER_H`).
    #[test]
    fn a_field_row_is_one_height_on_one_baseline() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});

        const H: f32 = 28.0;
        let out = ctx.run_ui(Default::default(), |ui| {
            let mut a = 101.5_f64;
            let mut b = 202.5_f64;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 7.0;
                value_field(
                    ui,
                    egui::vec2(99.0, H),
                    Prefix::Text("X"),
                    &mut a,
                    Scrub::whole(0.5),
                    |d| d,
                );
                value_field(
                    ui,
                    egui::vec2(99.0, H),
                    Prefix::Text("Y"),
                    &mut b,
                    Scrub::whole(0.5),
                    |d| d,
                );
                field_button(ui, icon::CORNERS_SEPARATE, H, FieldButton::Off);
            });
        });

        let grounds: Vec<egui::Rect> = out
            .shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Rect(r) if r.fill == color::field() => Some(r.rect),
                _ => None,
            })
            .collect();
        assert_eq!(grounds.len(), 3, "expected three grounds, got {grounds:?}");
        for g in &grounds {
            assert_eq!(g.height(), H, "{g:?} is not {H} tall");
            assert_eq!(
                g.min.y, grounds[0].min.y,
                "{g:?} is off the row's baseline {:?}",
                grounds[0]
            );
        }
    }

    /// A unit longer than its field leaves is cut and the field keeps its width (a negative number box panics egui).
    ///
    /// flip: `Extend` back in the unit's `into_galley` → fails the width assertion (124 for 90).
    #[test]
    fn a_unit_wider_than_its_field_is_cut_and_the_field_keeps_its_width() {
        let w = 90.0;
        let rects = grounds(|ui| {
            let mut v = 120.0_f64;
            value_field_suffixed(
                ui,
                egui::vec2(w, H),
                Prefix::Text("H"),
                Some(Suffix {
                    text: "fit content",
                    clickable: true,
                    tooltip: "",
                }),
                &mut v,
                Scrub::whole(0.5),
                |d| d,
            );
        });
        assert_eq!(rects.len(), 1, "one field ground: {rects:?}");
        assert!(
            rects[0].width() <= w + 0.5,
            "the field grew to {} for a {w} slot",
            rects[0].width()
        );
    }

    /// One half-row field with a clickable `unit`, drawn at rest with `key`:
    /// whether the unit's text was painted, and whether it answered as a button.
    fn keyed_frame(ctx: &egui::Context, key: Option<KeyMark<'static>>, unit: &str) -> (bool, bool) {
        let mut clickable = false;
        let full = ctx.run_ui(Default::default(), |ui| {
            ui.set_max_width(CARD);
            let mut v = 120.0_f64;
            let (_, u, _) = value_field_unit_keyed(
                ui,
                egui::vec2((CARD - GAP) / 2.0, H),
                Prefix::Text("W"),
                Some(Suffix {
                    text: unit,
                    clickable: true,
                    tooltip: "",
                }),
                key,
                None,
                &mut v,
                Scrub::whole(0.5),
                |d| d,
            );
            clickable = u.is_some();
        });
        let drawn = full
            .shapes
            .iter()
            .any(|c| matches!(&c.shape, egui::Shape::Text(t) if t.galley.text() == unit));
        (drawn, clickable)
    }

    fn keyed_ctx() -> egui::Context {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        ctx
    }

    /// A keyed field's key takes the place of `px` but not of `%`, and a field
    /// with no track keeps its `px` until hovered.
    ///
    /// flip: `value_field_f64_marked` keeping the suffix whatever the key → fails at "px yields".
    #[test]
    fn a_keyed_fields_key_takes_the_place_of_px_and_not_of_percent() {
        let ctx = keyed_ctx();
        let keyed = Some(KeyMark::Keyed { at_key: true });
        assert!(
            keyed_frame(&ctx, Some(KeyMark::Free), "px").0,
            "a field with no track shows its px at rest"
        );
        assert!(
            !keyed_frame(&ctx, keyed, "px").0,
            "px yields to a keyed field's key"
        );
        assert!(keyed_frame(&ctx, keyed, "%").0, "% stays beside the key");
    }

    /// A keyable field's unit is a label, never a button, in Motion mode; outside
    /// it the same unit is clickable.
    ///
    /// flip: `value_field_f64_marked` sensing the unit whatever the key → fails at "inert".
    #[test]
    fn a_keyable_fields_unit_is_inert() {
        let ctx = keyed_ctx();
        assert!(
            keyed_frame(&ctx, None, "px").1,
            "outside Motion mode the unit is a button"
        );
        let (drawn, clickable) = keyed_frame(&ctx, Some(KeyMark::Free), "px");
        assert!(drawn, "the unit is drawn at rest");
        assert!(!clickable, "a keyable field's unit is inert");
    }

    /// Tab goes from one field's digits to the next field's, then to a clickable
    /// unit, and stops on no other rect (the prefix strip).
    ///
    /// `None` in the sweep is egui's own end-of-list gap.
    #[test]
    fn tabbing_a_row_of_fields_steps_from_digits_to_digits() {
        let (order, unknown) = tab_sweep();
        assert!(
            unknown.is_empty(),
            "tab stopped on {} rect(s) that are not a field's digits or unit: {unknown:?}",
            unknown.len()
        );
        assert_eq!(
            order.iter().flatten().take(3).collect::<Vec<_>>(),
            ["X digits", "Y digits", "Y unit"],
            "X should reach Y in one press, and its unit in the next; full sweep was {order:?}"
        );
    }

    /// Six Tab presses over a plain field and a suffixed one: what was focused
    /// after each, and every focused rect that was neither field's digits.
    fn tab_sweep() -> (Vec<Option<String>>, Vec<String>) {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let fw = (CARD - GAP) / 2.0;
        let mut ids = Vec::new();
        let frame = |events: Vec<egui::Event>, ids: &mut Vec<(egui::Id, String)>| {
            let _ = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    ui.set_max_width(CARD);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = GAP;
                        let mut a = 96.0_f64;
                        let rx = value_field(
                            ui,
                            egui::vec2(fw, H),
                            Prefix::Text("X"),
                            &mut a,
                            Scrub::whole(0.5),
                            |d| d,
                        );
                        let (ry, unit) = value_field_unit(
                            ui,
                            egui::vec2(fw, H),
                            Prefix::Text("Y"),
                            Some(Suffix {
                                text: "px",
                                clickable: true,
                                tooltip: "",
                            }),
                            &mut a,
                            Scrub::whole(0.5),
                            |d| d,
                        );
                        if ids.is_empty() {
                            ids.push((rx.id, "X digits".into()));
                            ids.push((ry.id, "Y digits".into()));
                            ids.push((unit.expect("clickable").id, "Y unit".into()));
                        }
                    });
                },
            );
        };
        frame(Vec::new(), &mut ids);
        let tab = || egui::Event::Key {
            key: egui::Key::Tab,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        };
        let (mut order, mut unknown) = (Vec::new(), Vec::new());
        for _ in 0..6 {
            frame(vec![tab()], &mut ids);
            let name = ctx.memory(|m| m.focused()).map(|id| {
                ids.iter()
                    .find(|(i, _)| *i == id)
                    .map(|(_, n)| n.clone())
                    .unwrap_or_else(|| {
                        // Name the rect and sense: the offender draws nothing, so an `Id` alone says little.
                        let what = ctx
                            .read_response(id)
                            .map(|r| format!("{:?} {:?}", r.rect, r.sense))
                            .unwrap_or_else(|| "no response".into());
                        unknown.push(what.clone());
                        what
                    })
            });
            order.push(name);
        }
        (order, unknown)
    }

    /// W is exactly as wide as X and the W/H/chain row reaches the card's far edge (`FIELD_BORDER_H`).
    #[test]
    fn w_lines_up_with_x_and_the_row_fills_the_card() {
        let fw = (CARD - GAP) / 2.0;

        let xy = grounds(|ui| {
            let mut a = 96.0_f64;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = GAP;
                for _ in 0..2 {
                    value_field(
                        ui,
                        egui::vec2(fw, H),
                        Prefix::Text("X"),
                        &mut a,
                        Scrub::whole(0.5),
                        |d| d,
                    );
                }
            });
        });
        let wh = grounds(|ui| {
            let mut a = 528.0_f64;
            let rest = ui.available_width() - fw - H - GAP * 2.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = GAP;
                value_field(
                    ui,
                    egui::vec2(fw, H),
                    Prefix::Text("W"),
                    &mut a,
                    Scrub::whole(0.5),
                    |d| d,
                );
                value_field(
                    ui,
                    egui::vec2(rest, H),
                    Prefix::Text("H"),
                    &mut a,
                    Scrub::whole(0.5),
                    |d| d,
                );
                field_button(ui, icon::ASPECT_RATIO, H, FieldButton::Off);
            });
        });

        assert_eq!(xy.len(), 2, "X and Y: {xy:?}");
        assert_eq!(wh.len(), 3, "W, H and the chain: {wh:?}");
        assert_eq!(xy[0].width(), wh[0].width(), "W is not as wide as X");
        assert_eq!(xy[0].max.x, wh[0].max.x, "W's right edge is not X's");
        assert!(
            (xy[1].max.x - wh[2].max.x).abs() < 0.01,
            "the rows do not end together: {:?} vs {:?}",
            xy[1],
            wh[2]
        );
    }
}
