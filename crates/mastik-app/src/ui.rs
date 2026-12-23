//! Shared chrome widgets (§9.2).
//!
//! The small vocabulary every panel is built from — cards, eyebrows, icon
//! buttons, fields, segmented controls, colour ramps — one kind per child
//! module, each re-exported here so a caller writes `ui::value_field`. This file
//! keeps the type scale and the sizes every child shares. Nothing here knows
//! about the document but `picture` and `colour`, which draw model values.

#![allow(
    clippy::disallowed_methods,
    reason = "the primitives that wrap egui's raw controls live here"
)]

use crate::theme::{self, color, icon};
use eframe::egui;

mod dialog;
pub use dialog::*;
pub(crate) mod canvas_bar;
pub(crate) mod card_row;
mod glyphs;
pub(crate) use glyphs::{GlyphInk, kind_glyph, node_glyph, node_icon, op_glyph};
mod list_nav;
pub(crate) use list_nav::{Nav, Step, navigate_index, pointer_moved, read_nav};
mod picture;
pub use picture::*;
mod colour;
pub use colour::*;
mod focus;
pub use focus::*;
mod button;
pub use button::*;
mod toggle;
pub use toggle::*;
mod field;
pub use field::*;
pub(crate) mod field_math;
mod menu;
pub use menu::*;
mod head;
pub use head::*;
mod scroll_pace;
pub(crate) use scroll_pace::ScrollPace;
mod surface;
pub use surface::*;
mod words;
pub use words::*;
mod mark;
pub use mark::*;
#[cfg(test)]
pub(crate) mod test_support;
#[cfg(test)]
pub(crate) use test_support::{drawn_centre, drawn_text, painted_override_dots};

/// How opaque a picture dragged out of a panel is under the pointer (a kit
/// component's, an asset's), so the canvas shows through where it will land.
pub const DRAG_GHOST_ALPHA: f32 = 0.8;

/// The horizontal inner margin of a [`card`].
pub const CARD_MARGIN_X: f32 = 14.0;
/// The box of the action icon a [`section_head`] can carry
/// ([`IconButton::Head`]'s).
pub const HEAD_ACTION_W: f32 = 20.0;
/// The glyph size of a head's action icon on its [`HEAD_ACTION_W`] box.
pub const HEAD_ACTION_GLYPH_PT: f32 = 15.0;

/// Empty space around a header's action icon that presses to the icon rather
/// than to the header behind it.
///
/// A hit target, not a margin: only the sensed rect grows, and the header gives
/// up the same band ([`section_head`]) since overlapping targets would both press.
pub const HEAD_ACTION_PAD: f32 = 6.0;

/// The pitch between rows inside a card, which multi-row entries (image fill,
/// stroke pairs, sides rows) measure themselves against.
///
/// Read it, never copy it into a test fixture, or the fixture keeps agreeing with
/// itself while the row moves.
pub const CARD_ROW_GAP: f32 = 9.0;

/// How tall a control is, everywhere: panel fields, popover fields, the colour
/// picker's rows, the buttons beside them.
///
/// A [`segmented`] track paints [`SEGMENT_CELL_H`] plus two points at each end, so
/// hand it that number rather than this one.
pub const CONTROL_H: f32 = 28.0;

/// What to hand [`segmented`] so its track paints [`CONTROL_H`] tall.
///
/// The track adds two points of padding above and below; its hairline comes out
/// of the cells ([`SEGMENT_BORDER`]).
pub const SEGMENT_CELL_H: f32 = CONTROL_H - 4.0;

// --- the type scale ----------------------------------------------------------
//
// Every text size in the chrome is one of these roles. A source scan
// (`tests/all/text_scale.rs`) refuses a literal size outside this file and
// `theme.rs`; a role with a reason of its own names a constant beside its
// painter from one of these. `EYEBROW_PT` is the scale's smallest step.

/// Captions, counts, badges and menu accelerators.
pub const CAPTION_PT: f32 = 10.5;

/// Notes, menu rows and secondary list text.
pub const SMALL_PT: f32 = 11.5;

/// Type size of the text in a control: a button's word, a field's value, a
/// dropdown's choice and its list rows (egui's `TextStyle::Button`).
pub const CONTROL_PT: f32 = 12.0;

/// egui's `TextStyle::Body`: a tooltip's text and a label given no size.
pub const BODY_PT: f32 = CONTROL_PT;

/// A surface's lead line: the inspector's layer name, the tab's document path,
/// the palette's query.
pub const HEAD_PT: f32 = 13.0;

/// A card's or a dialog's title.
pub const TITLE_PT: f32 = 14.0;

/// A screen's heading: the dashboard's section and the import steps' numbers.
pub const HEADING_PT: f32 = 17.0;

/// Size of a glyph in a [`CONTROL_H`] control: a field button's, a prefix's, a
/// segment's, a dropdown's leading glyph. The dropdown chevron is
/// [`COMBO_CHEVRON_PT`].
pub const CONTROL_GLYPH_PT: f32 = 15.0;

/// Between the parts of a list row that opens a popover (grip, glyph, label,
/// note): the Effects card's rows and the Interactions card's action rows.
pub const LIST_ROW_GAP: f32 = 9.0;

/// [`CONTROL_GLYPH_PT`]'s twin in a [`TOOLBAR_H`] control.
pub const TOOLBAR_GLYPH_PT: f32 = 14.0;

/// How tall a control is in a bar laid over the canvas (Compare, Contrast) or a
/// top-bar pill: [`Scale::Toolbar`].
pub const TOOLBAR_H: f32 = 24.0;

/// [`SEGMENT_CELL_H`]'s twin for a [`TOOLBAR_H`] track.
pub const TOOLBAR_CELL_H: f32 = TOOLBAR_H - 4.0;

/// The two control scales. Everything is [`Scale::Card`] but the bars over the
/// canvas; a primitive reads its glyph and type sizes off the height it is given,
/// so a caller cannot pick a size of its own.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scale {
    /// [`CONTROL_H`]: cards, popovers, dialogs, the dashboard.
    Card,
    /// [`TOOLBAR_H`]: the bars over the canvas and the top bar's pills.
    Toolbar,
}

impl Scale {
    /// The scale a control `h` tall belongs to: anything shorter than
    /// [`CONTROL_H`] is drawn at the toolbar's sizes.
    pub fn of(h: f32) -> Self {
        if h < CONTROL_H - 0.5 {
            Self::Toolbar
        } else {
            Self::Card
        }
    }

    /// A glyph's size at this scale.
    pub fn glyph_pt(self) -> f32 {
        match self {
            Self::Card => CONTROL_GLYPH_PT,
            Self::Toolbar => TOOLBAR_GLYPH_PT,
        }
    }

    /// A control's text size at this scale.
    pub fn text_pt(self) -> f32 {
        match self {
            Self::Card => CONTROL_PT,
            Self::Toolbar => SMALL_PT,
        }
    }
}

/// The gap between two controls side by side in one row — [`CARD_ROW_GAP`]'s
/// horizontal twin, set by the gap between the Transform card's X and Y.
///
/// A row that splits the card writes it twice, as `item_spacing.x` and in its own
/// width arithmetic; changing only one wraps the last control onto its own line.
pub const CARD_COL_GAP: f32 = 7.0;

/// Largest stroke weight, per-side width, and dash length or spacing the fields
/// accept, in world units: the model's own limit, so a field never offers a
/// number the model would clamp.
pub const MAX_STROKE_WIDTH: f64 = mastik_core::node::MAX_STROKE_WIDTH;

/// A selectable row's ground in a list that is not a dropdown (Find's results,
/// the compare list, a picker's faces): lit as a [`segmented`] cell is when it is
/// the current one, [`color::hover`] under the pointer, at a menu row's radius.
pub fn list_row_ground(painter: &egui::Painter, rect: egui::Rect, lit: bool, hovered: bool) {
    segment_ground(painter, rect, lit, hovered);
}

/// [`list_row_ground`]'s corner.
pub const LIST_ROW_RADIUS: u8 = 4;

/// [`list_row_ground`]'s fill, or none at rest: for a row whose ground runs on
/// into what it opens below it (Version history's opened row and its body), which
/// paints its own corners.
pub fn list_row_fill(lit: bool, hovered: bool) -> Option<egui::Color32> {
    match (lit, hovered) {
        (true, _) => Some(theme::color::text_a(33)),
        (false, true) => Some(color::hover()),
        (false, false) => None,
    }
}

/// A row standing in for rows folded away (*+3 calls*), `h` tall and the
/// width it is given: a field's ground that takes a list row's hover, its
/// `text` dim. A click opens what it holds; the cursor stays the arrow, as on
/// all chrome.
pub fn more_row(ui: &mut egui::Ui, h: f32, text: &str) -> egui::Response {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, h), egui::Sense::click());
    let p = ui.painter();
    p.rect_filled(
        rect,
        4.0,
        list_row_fill(false, resp.hovered()).unwrap_or(color::field()),
    );
    p.text(
        egui::pos2(rect.left() + 8.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        text,
        egui::FontId::proportional(CAPTION_PT),
        theme::text::dim(),
    );
    resp
}

/// Height of every list row: a dropdown's (a floor over the natural height, set by
/// [`popup_rows`]) and a menu's that allocates its rows exactly (the context menus,
/// `docs/context-menus.md` §8, and the top bar's menus), glyph column or not.
pub const MENU_ROW_H: f32 = 24.0;

/// Like [`egui::Ui::add_enabled_ui`], but idempotent under a disabled parent:
/// `Ui::disable` multiplies opacity by 0.5 every call, so a nested gate would land
/// at 0.25 and look fainter than its neighbours.
pub fn disable_unless<R>(
    ui: &mut egui::Ui,
    enabled: bool,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    ui.add_enabled_ui(enabled || !ui.is_enabled(), add)
}

/// [`disable_unless`] whose dimmed group says `why` under the pointer. A disabled
/// scope reports no hover, so the reason hangs from a `Sense::empty()` claimant
/// over the group, allocated after it so it sits on top. Under a parent that is
/// already disabled the parent's reason stands, and no claimant is added.
pub fn disable_unless_why<R>(
    ui: &mut egui::Ui,
    enabled: bool,
    why: &str,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    let out = disable_unless(ui, enabled, add);
    if !enabled && ui.is_enabled() {
        ui.interact(
            out.response.rect,
            out.response.id.with("why"),
            egui::Sense::empty(),
        )
        .on_hover_text(why);
    }
    out
}

/// Whether anything is happening to a control, i.e. whether its transaction is
/// worth building.
///
/// Not the set [`MastikApp::edit_valve`](crate::app::MastikApp::edit_valve) acts
/// on: a focused, idle field is engaged for the valve but not interacting here.
pub fn interacting(resp: &egui::Response) -> bool {
    // valve-gate-not-a-commit: decides whether to build a transaction; the valves commit on their own latch.
    resp.dragged() || resp.drag_stopped() || resp.lost_focus() || resp.changed()
}

/// Whether this frame's `Escape` abandons the edit a field just let go of, as
/// [`MastikApp::edit_valve`](crate::app::MastikApp::edit_valve) rules: egui does
/// not revert a `DragValue` on it, so a hand-rolled gate that commits on defocus
/// must ask.
pub fn escaped(resp: &egui::Response) -> bool {
    resp.ctx.input(|i| i.key_pressed(egui::Key::Escape))
}

/// One frame of a valve's engagement latch, as [`valve`] reads it. Every
/// preview→commit valve (`edit_valve`, `multi_valve`, `char_valve`) reads this one
/// latch, so they agree on when an edit starts, whether it is one, and when it ends.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Valve {
    /// The control is held: dragged, or focused.
    pub engaged: bool,
    /// The control was engaged last frame and is not now: the edit ended.
    pub fell: bool,
    /// The user moved the value since the control was engaged, this frame
    /// included. A focus, a still press and a window blur move nothing, so a
    /// field whose transaction is lossy (seeded from a rounded or mixed reading)
    /// writes nothing until it is really edited.
    pub moved: bool,
}

impl Valve {
    /// Whether the valve shows the edit this frame.
    pub fn previews(self) -> bool {
        self.engaged && self.moved
    }
}

/// What a valve latch keeps between frames: engaged, and moved while engaged.
#[derive(Clone, Copy, Default)]
struct Latch {
    engaged: bool,
    moved: bool,
}

/// Where a control's valve latch lives in `Context::data`.
fn valve_id(id: egui::Id) -> egui::Id {
    id.with("valve-latch")
}

/// Whether the control `resp` is held for a valve: dragged, or holding the
/// keyboard focus. The focus is `Memory`'s, not [`egui::Response::has_focus`],
/// which also asks whether the window is focused: switching windows mid-typing
/// would end the edit and commit the half-typed number.
pub fn engaged(resp: &egui::Response) -> bool {
    resp.dragged() || resp.ctx.memory(|m| m.has_focus(resp.id))
}

/// Whether the user moved the control `resp`'s value this frame by hand: a drag
/// that travelled, or a keystroke that edits its text while it holds the focus.
/// Not `changed()`, which a still press past the click window, a reparse on
/// defocus or a clamp of a stored value also report; and a keystroke counts even
/// when it lands on the number already there (`0` typed over a keyword's hidden 0).
/// A value field's drag counts only once its number moves ([`drag_moved_nothing`]):
/// the prefix strip scrubs on x alone, the digits on `x − y`.
pub fn moved_by_hand(resp: &egui::Response) -> bool {
    if resp.dragged() && resp.drag_delta() != egui::Vec2::ZERO {
        let pass = resp.ctx.cumulative_pass_nr();
        let still = resp.ctx.data(|d| d.get_temp::<u64>(still_id(resp.id)));
        if still != Some(pass) {
            return true;
        }
    }
    let pass = resp.ctx.cumulative_pass_nr();
    if resp.ctx.data(|d| d.get_temp::<u64>(stepped_id(resp.id))) == Some(pass) {
        return true;
    }
    resp.ctx.memory(|m| m.has_focus(resp.id)) && resp.ctx.input(|i| i.events.iter().any(edits_text))
}

/// Mark the value control `id` stepped by a typed-into `↑`/`↓` this frame. The
/// field consumes the arrow before [`moved_by_hand`] could see its event, so the
/// step is told to it here.
pub(crate) fn arrow_stepped(ctx: &egui::Context, id: egui::Id) {
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| d.insert_temp(stepped_id(id), pass));
}

fn stepped_id(id: egui::Id) -> egui::Id {
    id.with("arrow_stepped")
}

/// Mark the value control `id` dragged this frame with its number unmoved, so
/// [`moved_by_hand`] does not count that pointer travel as an edit.
pub(crate) fn drag_moved_nothing(ctx: &egui::Context, id: egui::Id) {
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| d.insert_temp(still_id(id), pass));
}

fn still_id(id: egui::Id) -> egui::Id {
    id.with("drag_moved_nothing")
}

/// Whether `e` edits a focused field's text or steps its number. The caret keys,
/// `Tab`, `Enter` and `Escape` only move through it or leave it. Also what
/// `typed_commit` counts as typed.
pub(crate) fn edits_text(e: &egui::Event) -> bool {
    match e {
        egui::Event::Text(t) => !t.is_empty(),
        egui::Event::Paste(_) | egui::Event::Cut | egui::Event::Ime(egui::ImeEvent::Commit(_)) => {
            true
        }
        egui::Event::Key {
            key, pressed: true, ..
        } => matches!(
            key,
            egui::Key::Backspace | egui::Key::Delete | egui::Key::ArrowUp | egui::Key::ArrowDown
        ),
        _ => false,
    }
}

/// Read and advance the valve latch of the control `resp`: engaged while
/// [`engaged`], moved once [`moved_by_hand`]. Call it once a frame, before
/// anything can bail: a frame that skips it never sees the edge.
pub fn valve(resp: &egui::Response) -> Valve {
    valve_latch(resp, engaged(resp), moved_by_hand(resp))
}

/// [`valve`] for a control whose press is already a value (a colour plane, a
/// strip, a slider that jumps to the pointer): held down on it counts as moved.
pub fn valve_pressed(resp: &egui::Response) -> Valve {
    let moved = moved_by_hand(resp) || resp.is_pointer_button_down_on();
    valve_latch(resp, engaged(resp), moved)
}

/// The latch itself, told whether the control is engaged and moved this frame,
/// for a control that says so itself (the axis slider, engaged by its press).
pub fn valve_latch(resp: &egui::Response, engaged: bool, moved: bool) -> Valve {
    // Read and written in one accessor: nesting two deadlocks.
    let was = resp.ctx.data_mut(|d| {
        let id = valve_id(resp.id);
        let was = d.get_temp::<Latch>(id).unwrap_or_default();
        let moved = engaged && (was.moved || moved);
        d.insert_temp(id, Latch { engaged, moved });
        was
    });
    Valve {
        engaged,
        fell: was.engaged && !engaged,
        moved: was.moved || moved,
    }
}

/// Whether the control `id` held a moved edit as of its last frame: one the
/// valve would commit on its next falling edge.
pub fn valve_held(ctx: &egui::Context, id: egui::Id) -> bool {
    ctx.data(|d| d.get_temp::<Latch>(valve_id(id)))
        .is_some_and(|l| l.engaged && l.moved)
}

/// Drop the control `id`'s valve latch, for a control that stops being drawn
/// while held: a latch left set would commit on the frame the id next runs.
pub fn forget_valve(ctx: &egui::Context, id: egui::Id) {
    ctx.data_mut(|d| d.remove::<Latch>(valve_id(id)));
}

/// Set the control `id`'s valve latch as holding a moved edit, for a test of a
/// door that reads it.
#[cfg(test)]
pub fn hold_valve(ctx: &egui::Context, id: egui::Id) {
    let held = Latch {
        engaged: true,
        moved: true,
    };
    ctx.data_mut(|d| d.insert_temp(valve_id(id), held));
}

#[cfg(test)]
mod dim_tests {
    use super::*;

    /// `Ui::disable` fades grounds, strokes and glyphs alike by `disabled_alpha`, explicitly-coloured text included.
    ///
    /// Reads the galley's mesh vertices: `job.sections[..].format.color` is the layout input, never adjusted.
    #[test]
    fn disabling_a_scope_fades_everything_including_explicitly_coloured_text() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let draw = |off: bool| {
            ctx.run_ui(Default::default(), |ui| {
                ui.scope(|ui| {
                    if off {
                        ui.disable();
                    }
                    ui.label(egui::RichText::new("A").color(theme::text::muted()));
                    ui.label("B");
                    let p = ui.painter();
                    p.text(
                        egui::pos2(50.0, 50.0),
                        egui::Align2::LEFT_TOP,
                        "C",
                        egui::FontId::proportional(12.0),
                        theme::text::muted(),
                    );
                    p.rect_filled(
                        egui::Rect::from_min_size(egui::pos2(0.0, 80.0), egui::vec2(9.0, 9.0)),
                        egui::CornerRadius::ZERO,
                        color::accent(),
                    );
                });
            })
        };
        let ink = |out: &egui::FullOutput, want: &str| -> egui::Color32 {
            out.shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == want => {
                        let v =
                            t.galley.rows.iter().find_map(|r| {
                                r.row.visuals.mesh.vertices.first().map(|v| v.color)
                            })?;
                        Some(if v == egui::Color32::PLACEHOLDER {
                            t.fallback_color
                        } else {
                            v
                        })
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("no text shape for {want:?}"))
        };
        let ground = |out: &egui::FullOutput| -> egui::Color32 {
            out.shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Rect(r) if r.fill.a() > 0 => Some(r.fill),
                    _ => None,
                })
                .expect("no filled rect")
        };
        let (on, off) = (draw(false), draw(true));

        assert_ne!(ground(&on), ground(&off), "a ground must fade");
        for name in ["A", "B", "C"] {
            let (lit, dim) = (ink(&on, name), ink(&off, name));
            assert_ne!(lit, dim, "{name} did not fade");
            // Halved: `Visuals::disabled_alpha`.
            assert!(
                (i32::from(dim.a()) - i32::from(lit.a()) / 2).abs() <= 1,
                "{name} faded from {lit:?} to {dim:?}, which is not the 0.5 \
                 `disabled_alpha` says"
            );
        }
    }

    /// A gate inside a gate does not fade twice (`disable_unless`); the unguarded nesting does.
    #[test]
    fn nesting_a_disabled_gate_does_not_double_fade() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let alpha = |nest: bool, guarded: bool| -> u8 {
            let out = ctx.run_ui(Default::default(), |ui| {
                let body = |ui: &mut egui::Ui| {
                    ui.painter().rect_filled(
                        egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(8.0, 8.0)),
                        egui::CornerRadius::ZERO,
                        color::accent(),
                    );
                };
                match (nest, guarded) {
                    (false, _) => {
                        ui.add_enabled_ui(false, body);
                    }
                    (true, true) => {
                        ui.add_enabled_ui(false, |ui| {
                            disable_unless(ui, false, body);
                        });
                    }
                    (true, false) => {
                        ui.add_enabled_ui(false, |ui| {
                            ui.add_enabled_ui(false, body);
                        });
                    }
                }
            });
            out.shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Rect(r) if r.fill.a() > 0 => Some(r.fill.a()),
                    _ => None,
                })
                .expect("the gated rect")
        };
        let once = alpha(false, false);
        assert!(once < 255, "the gate did nothing, so this proves nothing");
        assert_eq!(
            alpha(true, true),
            once,
            "a guarded gate inside a disabled parent faded a second time"
        );
        assert!(
            alpha(true, false) < once,
            "the unguarded nesting no longer double-fades, so the guard is moot \
             and `disable_unless` can go"
        );
    }
}

#[cfg(test)]
mod operator_glyph_tests {
    use eframe::egui;

    /// The advance and atlas entry of the glyph at `index` of `text`.
    fn glyph(ctx: &egui::Context, text: &str, index: usize) -> (f32, [f32; 2]) {
        let galley = ctx.fonts_mut(|f| {
            f.layout_no_wrap(
                text.to_owned(),
                egui::FontId::proportional(12.5),
                egui::Color32::WHITE,
            )
        });
        let g = galley
            .rows
            .iter()
            .flat_map(|r| r.row.glyphs.iter())
            .nth(index)
            .expect("the fixture is shorter than the glyph asked for");
        (g.advance_width, [g.uv_rect.offset.x, g.uv_rect.offset.y])
    }

    /// An operator's glyph changes between digits because Inter's `calt` swaps in a figure-aligned alternate; fails if Inter stops.
    #[test]
    fn an_operator_between_digits_is_the_fonts_alternate_glyph_not_ours() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let alone = glyph(&ctx, "10 *", 3);
        let between = glyph(&ctx, "10 * 3", 3);
        assert_ne!(
            alone, between,
            "Inter's `calt` no longer swaps the asterisk between figures — the \
             typing-time glyph shift this explains is gone, and so is the reason \
             for this test"
        );
        assert!(
            between.0 > alone.0,
            "the figure asterisk is the wider of the two: {between:?} against {alone:?}"
        );
        // `-` keeps its glyph and is lifted to the digits' centre line.
        let (hyphen_alone, hyphen_between) = (glyph(&ctx, "10 -", 3), glyph(&ctx, "10 - 3", 3));
        assert_eq!(
            hyphen_alone.0, hyphen_between.0,
            "the hyphen is not substituted, only moved"
        );
        assert_ne!(
            hyphen_alone.1, hyphen_between.1,
            "and moved is what it is: {hyphen_alone:?} against {hyphen_between:?}"
        );
    }
}

#[cfg(test)]
mod zero_sense_hover_tests {
    //! What a widget that senses nothing is hovered by.

    use super::*;

    /// A zero-sense widget (`Sense::empty()`) is hovered only while nothing interactive is registered above it.
    ///
    /// flip: dropping the `ui.interact(…, Sense::click())` line → the second assertion fails (the row is hovered again).
    #[test]
    fn a_row_that_senses_nothing_is_hovered_only_while_it_is_on_top() {
        let hovered_with_a_widget_over_it = |covered: bool| {
            let ctx = crate::theme::test_context();
            crate::theme::install(&ctx);
            let at = egui::pos2(50.0, 10.0);
            let mut out = false;
            for _ in 0..2 {
                let _ = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(200.0, 60.0),
                        )),
                        events: vec![egui::Event::PointerMoved(at)],
                        ..Default::default()
                    },
                    |ui| {
                        let (rect, resp) =
                            ui.allocate_exact_size(egui::vec2(200.0, 20.0), egui::Sense::empty());
                        if covered {
                            ui.interact(rect, ui.scope_id().with("over"), egui::Sense::click());
                        }
                        out = resp.hovered();
                    },
                );
            }
            out
        };

        assert!(
            hovered_with_a_widget_over_it(false),
            "the control: a zero-sense row on its own does see the pointer, which \
             is what makes a dimmed menu row explainable at all"
        );
        assert!(
            !hovered_with_a_widget_over_it(true),
            "and it stops the moment something interactive is registered over the \
             same rect — so 'it wins the hit test' was never the reason"
        );
    }
}
