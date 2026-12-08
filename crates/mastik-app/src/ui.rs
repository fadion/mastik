//! Shared chrome widgets (§9.2).
//!
//! The small vocabulary every panel is built from — cards, eyebrows, icon
//! buttons, fields, segmented controls, colour ramps. Nothing here knows about
//! the document.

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

/// A rotated coordinate frame on the screen: an origin and an angle.
///
/// Chrome that lines up with a rotated layer (the size badge and its lock) is laid
/// out in the layer's own frame and mapped to the screen here, because egui only
/// rotates `TextShape`.
#[derive(Clone, Copy)]
pub struct Frame2 {
    pub origin: egui::Pos2,
    /// Clockwise from the screen's +x, in radians (screen y points down).
    pub angle: f32,
    x: egui::Vec2,
    y: egui::Vec2,
}

impl Frame2 {
    pub fn rotated(angle: f32, origin: egui::Pos2) -> Self {
        let (sin, cos) = angle.sin_cos();
        Self {
            origin,
            angle,
            x: egui::vec2(cos, sin),
            y: egui::vec2(-sin, cos),
        }
    }

    /// A point of this frame, in screen coordinates.
    pub fn to_screen(self, local: egui::Pos2) -> egui::Pos2 {
        self.origin + self.x * local.x + self.y * local.y
    }

    /// A screen point, in this frame's coordinates.
    ///
    /// Measurement only, from the badge tests, which check the frame is a whole
    /// number of quarter turns off the shape's.
    #[cfg(test)]
    pub fn to_local(self, screen: egui::Pos2) -> egui::Pos2 {
        let d = screen - self.origin;
        egui::pos2(d.dot(self.x), d.dot(self.y))
    }

    /// The oriented bounding box of `points`, in frame coordinates. Exact for a
    /// turned rectangle, loose for a sheared outline; test-only.
    #[cfg(test)]
    pub fn bounds_of(self, points: &[egui::Pos2]) -> egui::Rect {
        egui::Rect::from_points(&points.iter().map(|p| self.to_local(*p)).collect::<Vec<_>>())
    }

    /// A rounded rectangle of `size`, centred on the frame's origin, as screen
    /// points ready for `Shape::convex_polygon`.
    ///
    /// A polygon rather than a `RectShape`, which is axis-aligned.
    pub fn rounded_rect(self, size: egui::Vec2, radius: f32) -> Vec<egui::Pos2> {
        const STEPS: usize = 4;
        let (hw, hh) = (size.x * 0.5, size.y * 0.5);
        let r = radius.min(hw).min(hh).max(0.0);
        // Corner centres, clockwise from the top-left, with each arc's start angle.
        let corners = [
            (-hw + r, -hh + r, std::f32::consts::PI),
            (hw - r, -hh + r, -std::f32::consts::FRAC_PI_2),
            (hw - r, hh - r, 0.0),
            (-hw + r, hh - r, std::f32::consts::FRAC_PI_2),
        ];
        let mut out = Vec::with_capacity(corners.len() * (STEPS + 1));
        for (cx, cy, start) in corners {
            for i in 0..=STEPS {
                let t = start + std::f32::consts::FRAC_PI_2 * i as f32 / STEPS as f32;
                out.push(self.to_screen(egui::pos2(cx + r * t.cos(), cy + r * t.sin())));
            }
        }
        out
    }
}

/// A `Frame` for a chrome panel: a flat `fill` ground with symmetric padding.
pub fn panel_frame(fill: egui::Color32, mx: i8, my: i8) -> egui::Frame {
    egui::Frame::NONE
        .fill(fill)
        .inner_margin(egui::Margin::symmetric(mx, my))
}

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

/// The air inside a popover's card (the stroke, effect, type and grid popovers,
/// the colour picker): wider than a menu's, since it holds fields.
pub const POPOVER_PAD: f32 = 11.0;

/// How far a floating card keeps from the screen's edge when it is placed.
pub const SCREEN_MARGIN: f32 = 12.0;

/// The ground of a hover card beside a browsing panel — the insert picker's and
/// the assets browser's — raised, a faint hairline, a 6pt corner. No margin.
pub fn hover_card_frame() -> egui::Frame {
    egui::Frame::NONE
        .fill(color::raised())
        .corner_radius(6)
        .stroke(egui::Stroke::new(1.0, color::text_on(color::raised(), 20)))
}

/// How long the pointer rests on a rail panel's item before its hover card shows.
pub const RAIL_CARD_DELAY: f64 = 0.5;
/// A rail panel's hover card's width, and its gap from the panel's edge.
pub const RAIL_CARD_W: f32 = 260.0;
/// The gap between a rail panel's edge and its hover card.
pub const RAIL_CARD_GAP: f32 = 8.0;

/// What a rail panel's pointer rests on, and since when (`ctx` time): the timer
/// its hover card waits [`RAIL_CARD_DELAY`] on.
pub struct Resting<K>(Option<(K, f64)>);

impl<K> Default for Resting<K> {
    fn default() -> Self {
        Self(None)
    }
}

impl<K: PartialEq> Resting<K> {
    /// Note the pointer over `key` this frame, or over nothing; true once it has
    /// rested there [`RAIL_CARD_DELAY`], else a frame is asked for at that moment.
    pub fn rested(&mut self, ctx: &egui::Context, key: Option<K>) -> bool {
        let Some(key) = key else {
            self.0 = None;
            return false;
        };
        let now = ctx.input(|i| i.time);
        let since = match &self.0 {
            Some((k, t)) if *k == key => *t,
            _ => {
                self.0 = Some((key, now));
                now
            }
        };
        let left = RAIL_CARD_DELAY - (now - since);
        if left > 0.0 {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(left));
        }
        left <= 0.0
    }
}

/// A rail panel's hover card: beside `panel` at `row`'s top, on
/// [`hover_card_frame`] inset by [`RAIL_POPUP_PAD`], [`RAIL_CARD_W`] wide,
/// above everything and never taking the pointer, so nothing under it moves.
pub fn rail_hover_card(
    ctx: &egui::Context,
    id: egui::Id,
    panel: egui::Rect,
    row: egui::Rect,
    body: impl FnOnce(&mut egui::Ui),
) {
    egui::Area::new(id)
        .order(egui::Order::Tooltip)
        .interactable(false)
        .fixed_pos(egui::pos2(panel.right() + RAIL_CARD_GAP, row.top()))
        .show(ctx, |ui| {
            hover_card_frame()
                .inner_margin(RAIL_POPUP_PAD)
                .show(ui, |ui| {
                    ui.set_width(RAIL_CARD_W - 2.0 * RAIL_POPUP_PAD);
                    body(ui);
                });
        });
}

/// The ground of a card floating over everything (a popup over the canvas, a
/// modal, Find, the variables browser and the insert picker): the card's fill,
/// a `color::divider()` hairline, a 10pt corner and a shadow deeper than a
/// menu's. No margin; the caller sets its own.
pub fn card_frame() -> egui::Frame {
    egui::Frame::NONE
        .fill(color::card())
        // The token, not its value, so retuning `color::divider()` moves the
        // card's hairline too; no gate could catch a respelled copy. Made
        // opaque on the fill, or what is under the card shows through it.
        .stroke(egui::Stroke::new(
            1.0,
            color::card().blend(color::divider()),
        ))
        .corner_radius(egui::CornerRadius::same(10))
        .shadow(egui::epaint::Shadow {
            offset: [0, 24],
            blur: 60,
            spread: 0,
            color: egui::Color32::from_black_alpha(128),
        })
}

/// The inset of a [`rail_popup`]'s content.
pub const RAIL_POPUP_PAD: f32 = 12.0;

/// A panel the rail's foot opens (*Insert components*, *Assets*, *Styles and
/// variables*): a [`card_frame`] `height` tall whose bottom-left is `anchor`,
/// holding `Tab`. Placed by its top-left, not pivoted on its bottom: a pivot
/// places the area by *last* frame's size, and with the height fixed the top
/// edge is known before the frame starts. Not constrained to the window for
/// the same reason: a pass whose content overflowed would be shoved up by the
/// size it left, for a frame. Answers the card's response.
pub fn rail_popup(
    ctx: &egui::Context,
    id: &str,
    anchor: egui::Pos2,
    height: f32,
    body: impl FnOnce(&mut egui::Ui),
) -> egui::Response {
    egui::Area::new(egui::Id::unique(id))
        .order(egui::Order::Foreground)
        .constrain(false)
        .fixed_pos(anchor - egui::vec2(0.0, height))
        .show(ctx, |ui| {
            hold_tab(ui);
            card_frame().inner_margin(RAIL_POPUP_PAD).show(ui, body);
        })
        .response
}

/// A hairline across a floating card or a pane, between its sections: one
/// point of `color::divider()` the available width, on the device grid.
/// Answers its rect, for a divider that also drags.
pub fn card_rule(ui: &mut egui::Ui) -> egui::Rect {
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
    let ppp = ui.ctx().pixels_per_point();
    let y = hairline_in_column(rect.center().y, ppp, 1.0);
    ui.painter().line_segment(
        [egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)],
        egui::Stroke::new(1.0, color::divider()),
    );
    rect
}

/// [`card_rule`] upright: a hairline of `color::divider()` down `rect`'s
/// centre, between two panes of one card (the script editor's list and its
/// script), on the device grid. Paints only; the caller has laid `rect` out.
pub fn card_vrule(ui: &egui::Ui, rect: egui::Rect) {
    let ppp = ui.ctx().pixels_per_point();
    let x = hairline_in_column(rect.center().x, ppp, 1.0);
    ui.painter().line_segment(
        [egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())],
        egui::Stroke::new(1.0, color::divider()),
    );
}

/// How wide a [`drag_edge`]'s grab band is, across its line.
pub const DRAG_EDGE_GRAB: f32 = 6.0;

/// A pane edge that drags to resize: `band` takes the drag and wears the
/// resize cursor, and its centre line lights as the layers panel's edge does —
/// `accent_700` once the pointer has rested in the band for the dwell `dwell`
/// keeps, `accent` while dragged — so a pointer merely crossing it leaves it
/// dark. `upright` for an edge between side-by-side panes. Paints only the
/// light; the caller draws the resting rule, and reads the drag.
pub fn drag_edge(
    ui: &mut egui::Ui,
    id: egui::Id,
    band: egui::Rect,
    upright: bool,
    dwell: &mut EdgeDwell,
) -> egui::Response {
    let ctx = ui.ctx().clone();
    let (now, pos, pressed, down) = ctx.input(|i| {
        (
            i.time,
            i.pointer.hover_pos(),
            i.pointer.button_pressed(egui::PointerButton::Primary),
            i.pointer.button_down(egui::PointerButton::Primary),
        )
    });
    *dwell = dwell.advance(now, pos.is_some_and(|p| band.contains(p)), pressed, down);
    if let Some(due) = dwell.due() {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64((due - now).max(0.0)));
    }
    let resp = ui.interact(band, id, egui::Sense::drag());
    if dwell.lit() || resp.dragged() {
        let ink = edge_ink(resp.dragged());
        let ppp = ctx.pixels_per_point();
        let stroke = egui::Stroke::new(1.0, ink);
        match upright {
            true => {
                let x = hairline_in_column(band.center().x, ppp, 1.0);
                ui.painter().vline(x, band.y_range(), stroke);
            }
            false => {
                let y = hairline_in_column(band.center().y, ppp, 1.0);
                ui.painter().hline(band.x_range(), y, stroke);
            }
        }
    }
    resp.on_hover_cursor(match upright {
        true => egui::CursorIcon::ResizeHorizontal,
        false => egui::CursorIcon::ResizeVertical,
    })
}

/// A lit pane edge's ink: `accent_700` once the dwell has passed, `accent` while
/// dragged. [`drag_edge`] and [`panel_edge`] both read it.
fn edge_ink(dragged: bool) -> egui::Color32 {
    match dragged {
        true => color::accent(),
        false => color::accent_700(),
    }
}

/// How long the pointer rests on a pane's drag edge before it lights, so a
/// pointer merely crossing the edge does not light it.
pub const EDGE_DWELL: f64 = 0.2;

/// Whether a pane's drag edge is lit, and since when (seconds on
/// `InputState::time`). The delay is on the highlight only, not egui's resize cursor.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum EdgeDwell {
    /// The pointer is not on the edge.
    #[default]
    Off,
    /// It arrived at this moment and the highlight is not due yet.
    Waiting(f64),
    /// Lit — the dwell elapsed, or a press landed on the edge before it did.
    Lit,
}

impl EdgeDwell {
    /// One frame of the machine. `in_band`: the pointer is in the edge's grab band.
    /// `pressed`: the primary press this frame (the edge, not `down`, which an unrelated
    /// drag also has). `down` holds a lit edge after a drag leaves the band and blocks
    /// the dwell, so a gesture already in flight never lights it.
    pub fn advance(self, now: f64, in_band: bool, pressed: bool, down: bool) -> Self {
        match self {
            Self::Off if in_band && pressed => Self::Lit,
            Self::Off if in_band => Self::Waiting(now),
            Self::Off => Self::Off,
            Self::Waiting(_) if !in_band => Self::Off,
            Self::Waiting(t) if pressed || (!down && now - t >= EDGE_DWELL) => Self::Lit,
            Self::Waiting(t) => Self::Waiting(t),
            Self::Lit if in_band || down => Self::Lit,
            Self::Lit => Self::Off,
        }
    }

    /// Whether the edge draws its accent this frame.
    pub fn lit(self) -> bool {
        self == Self::Lit
    }

    /// When the highlight falls due, so the frame can be woken (a resting pointer
    /// produces no events).
    pub fn due(self) -> Option<f64> {
        match self {
            Self::Waiting(t) => Some(t + EDGE_DWELL),
            _ => None,
        }
    }
}

/// The id egui gives `egui::Panel::left(name)` (or any side) shown in `ui`: the
/// parent's scope salted with the name, under which its `PanelState` and its
/// edge's widget live.
pub fn panel_id(ui: &egui::Ui, name: &str) -> egui::Id {
    ui.scope_id().with(name)
}

/// A resizable `egui::Panel`'s edge (the layers panel, the timeline), lit as a
/// [`drag_edge`] is: one frame of `dwell`, then `ui` retuned so egui's own edge
/// draws the resting divider until lit, [`edge_ink`] after. Called just before
/// the panel is shown, and only while it is, so a hidden panel's dwell freezes.
/// Answers the style as it was, which the panel's content sets (or its text
/// would go accent-blue) and the parent gets back after the panel.
///
/// The band is wherever egui's own edge widget was hovered last frame: its hit
/// test reaches past the grab radius by the interact radius, so a band measured
/// from the grab radius alone left a strip that showed the resize cursor and
/// never lit.
pub fn panel_edge(
    ui: &mut egui::Ui,
    panel: &str,
    dwell: &mut EdgeDwell,
) -> std::sync::Arc<egui::Style> {
    let ctx = ui.ctx().clone();
    let (now, pressed, down) = ctx.input(|i| {
        (
            i.time,
            i.pointer.button_pressed(egui::PointerButton::Primary),
            // Primary, not `any_down` (a middle-button pan would hold the edge lit).
            i.pointer.button_down(egui::PointerButton::Primary),
        )
    });
    // egui names the edge's widget `<panel id>.with("__resize")`.
    let in_band = ctx
        .read_response(panel_id(ui, panel).with("__resize"))
        .is_some_and(|r| r.hovered() || r.dragged());
    *dwell = dwell.advance(now, in_band, pressed, down);
    if let Some(due) = dwell.due() {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64((due - now).max(0.0)));
    }
    let style = ui.style().clone();
    let w = &mut ui.style_mut().visuals.widgets;
    let hover = match dwell.lit() {
        true => edge_ink(false),
        false => color::divider(),
    };
    w.hovered.fg_stroke = egui::Stroke::new(1.0, hover);
    w.active.fg_stroke = egui::Stroke::new(1.0, edge_ink(true));
    style
}

/// The width of a [`close_button`]'s box.
pub const CLOSE_BUTTON_W: f32 = 18.0;

/// Between a popover's tab strip and the [`close_button`] beside it (the colour
/// picker's, image editing's).
pub const TABS_CLOSE_GAP: f32 = 6.0;
/// A [`close_button`]'s ×, and a removable [`layer_chip`]'s.
pub const CLOSE_GLYPH_PT: f32 = 13.0;

/// The × that closes a popover, a dialog or a card over the canvas: one box,
/// one glyph size and the one tooltip, *Close*. Escape closes them all, so the
/// tooltip does not name it.
pub fn close_button(ui: &mut egui::Ui) -> egui::Response {
    row_act(ui, icon::X, "Close")
}

/// The radius of [`unsaved_dot`].
pub const UNSAVED_DOT_R: f32 = 3.5;

/// The mark of a document whose work is not in its file: one dot in
/// [`theme::color::unsaved`] wherever the state shows (the top bar's save dot
/// while unsaved, a tab, the tab list, the *Unsaved changes* card's list).
pub fn unsaved_dot(p: &egui::Painter, at: egui::Pos2) {
    p.circle_filled(at, UNSAVED_DOT_R, color::unsaved());
}

/// A [`close_button`]'s look painted on `rect`, for a × that senses through a
/// widget of its caller's (a document tab's, which shares its place with the
/// unsaved dot).
pub fn paint_close_face(p: &egui::Painter, rect: egui::Rect, hovered: bool) {
    icon_button_ground(p, rect, false, hovered);
    let fg = match hovered {
        true => color::text(),
        false => theme::text::muted(),
    };
    p.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        icon::X,
        theme::icon_font(CLOSE_GLYPH_PT),
        fg,
    );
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

/// What a list says when it has nothing to show (a search that matched
/// nothing, an empty list): one line of [`SMALL_PT`] `text::dim()`, at the
/// rows' own inset, without a closing period.
pub fn empty_note(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.add(
        egui::Label::new(
            egui::RichText::new(text)
                .size(SMALL_PT)
                .color(theme::text::dim()),
        )
        .wrap(),
    )
}

/// A tile cell's ground over `rect` (a frame template, a chart Style): none at
/// rest, [`color::hover`] under the pointer, and the lit one in the accent with
/// a 1 px inside ring, at [`BUTTON_R`]. A list of tiles, not a wall of buttons.
pub fn tile_ground(p: &egui::Painter, rect: egui::Rect, on: bool, hovered: bool) {
    let r = egui::CornerRadius::same(BUTTON_R);
    let ground = match (on, hovered) {
        (true, false) => Some(color::accent_900()),
        (true, true) => Some(color::accent_800()),
        (false, true) => Some(color::hover()),
        (false, false) => None,
    };
    if let Some(bg) = ground {
        p.rect_filled(rect, r, bg);
    }
    if on {
        p.rect_stroke(
            rect,
            r,
            egui::Stroke::new(1.0, color::accent_700()),
            egui::StrokeKind::Inside,
        );
    }
}

/// A card's note: in place of rows the selection cannot show (the layers
/// disagree, or the card edits one at a time), or under a row, what it does or
/// what holds it back. One sentence of [`SMALL_PT`] `text::faint()`, wrapped,
/// without a closing period, as [`empty_note`]'s.
pub fn selection_note(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.add(
        egui::Label::new(
            egui::RichText::new(text)
                .size(SMALL_PT)
                .color(theme::text::faint()),
        )
        .wrap(),
    )
}

/// A glyph that leads a line of [`SMALL_PT`] words: smaller than
/// [`CONTROL_GLYPH_PT`], which leads a control rather than prose.
pub const NOTE_GLYPH_PT: f32 = 13.0;

/// A card's warning or notice under its controls (the design Export card's
/// merged colours, the prototype export's heavy pictures): `glyph` at
/// [`NOTE_GLYPH_PT`] in `ink`, then `text` wrapped at [`SMALL_PT`] in
/// `text::muted()`, and under it the [`word_link`] `act` when given. Answers
/// whether the act was clicked.
pub fn note_line(
    ui: &mut egui::Ui,
    glyph: &str,
    ink: egui::Color32,
    text: &str,
    act: Option<&str>,
) -> bool {
    note_line_acts(ui, glyph, ink, text, act.as_slice()).is_some()
}

/// A [`note_line`] whose [`word_link`] acts sit side by side under the words
/// (the brush layer's *Select them* and *Bake them*). Answers which was
/// clicked.
pub fn note_line_acts(
    ui: &mut egui::Ui,
    glyph: &str,
    ink: egui::Color32,
    text: &str,
    acts: &[&str],
) -> Option<usize> {
    note_line_full(ui, glyph, ink, None, theme::text::muted(), text, acts)
}

/// A [`note_line`] headed by `head` at [`CONTROL_PT`] in `text::strong()` over
/// its words, for a notice that takes a section's place and names a state (the
/// Layout card's *Absolutely positioned*, *Hidden*, *Mask*): the glyph in
/// `text::dim()` against the heading.
pub fn note_block(ui: &mut egui::Ui, glyph: &str, head: &str, text: &str) {
    note_line_full(
        ui,
        glyph,
        theme::text::dim(),
        Some(head),
        theme::text::muted(),
        text,
        &[],
    );
}

/// The ground a notice stands on when it must stand apart from the card or
/// pane around it, by [`Notice`] tone. Its body is a [`note_line`]'s parts.
pub fn notice_frame(tone: Notice) -> egui::Frame {
    let frame = egui::Frame::NONE
        .corner_radius(egui::CornerRadius::same(BUTTON_R))
        .inner_margin(egui::Margin::symmetric(10, 8));
    match tone {
        Notice::Plain => frame.stroke(egui::Stroke::new(1.0, color::field_border())),
        Notice::Accent => frame.fill(color::accent().gamma_multiply(0.14)),
        Notice::Danger => frame
            .fill(color::danger_900())
            .stroke(egui::Stroke::new(1.0, color::danger_800())),
    }
}

/// A [`notice_frame`]'s tone.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Notice {
    /// A hairline only: what holds a surface back, in its place (the assistant's
    /// composer when it cannot send).
    Plain,
    /// An accent wash: what the app just did on the person's behalf, which they
    /// may undo (the Layout card's resize receipt).
    Accent,
    /// The danger ground: something failed (the assistant's ended reply).
    Danger,
}

/// A [`note_line`] whose words wear `words` too, not the muted ink: a line that
/// is itself the warning (an import field's refusal in [`theme::color::warn`]),
/// or itself quiet (*Reading…* in the faint ink).
pub fn note_line_inked(
    ui: &mut egui::Ui,
    glyph: &str,
    ink: egui::Color32,
    words: egui::Color32,
    text: &str,
) {
    note_line_full(ui, glyph, ink, None, words, text, &[]);
}

/// The one painter behind [`note_line_acts`], [`note_line_inked`] and
/// [`note_block`].
fn note_line_full(
    ui: &mut egui::Ui,
    glyph: &str,
    ink: egui::Color32,
    head: Option<&str>,
    words: egui::Color32,
    text: &str,
    acts: &[&str],
) -> Option<usize> {
    /// Between the glyph and the words.
    const GAP: f32 = 6.0;
    /// Between the words and the acts under them.
    const ACT_GAP: f32 = 2.0;
    /// Between two acts.
    const ACTS_GAP: f32 = 12.0;
    let mut clicked = None;
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = GAP;
        ui.label(theme::icon_text(glyph, NOTE_GLYPH_PT, ink));
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = ACT_GAP;
            if let Some(head) = head {
                ui.label(
                    egui::RichText::new(head)
                        .size(CONTROL_PT)
                        .color(theme::text::strong()),
                );
            }
            ui.add(egui::Label::new(egui::RichText::new(text).size(SMALL_PT).color(words)).wrap());
            if !acts.is_empty() {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = ACTS_GAP;
                    for (i, act) in acts.iter().enumerate() {
                        if word_link(ui, act, false).clicked() {
                            clicked = Some(i);
                        }
                    }
                });
            }
        });
    });
    clicked
}

/// A [`note_line`] with no act whose whole line says `tip` under the pointer
/// (the List card's warnings naming the cells they count).
pub fn note_line_tip(ui: &mut egui::Ui, glyph: &str, ink: egui::Color32, text: &str, tip: &str) {
    let rect = ui
        .scope(|ui| note_line(ui, glyph, ink, text, None))
        .response
        .rect;
    // A scope's own response is never hovered, so the line is sensed on its rect.
    ui.interact(
        rect,
        ui.scope_id().with(("note-tip", text)),
        egui::Sense::hover(),
    )
    .on_hover_text(tip);
}

/// What a whole surface says when it is empty, where [`empty_note`] is too
/// little: an optional glyph, a [`CONTROL_PT`] heading in `text::strong()` and a
/// [`SMALL_PT`] `text::dim()` line saying how to fill it, centred. `below` adds
/// what follows inside the same centred column, such as a button. The caller sets
/// the air above, which depends on the surface; the gaps inside are its own, so
/// a panel laid out with no item spacing does not stack the lines onto the glyph.
pub fn empty_state<R>(
    ui: &mut egui::Ui,
    glyph: Option<&str>,
    head: &str,
    sub: &str,
    below: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    empty_state_ink(ui, glyph, theme::text::dim(), head, sub, below)
}

/// [`empty_state`] whose glyph wears `ink`: [`theme::color::warn`] for a surface
/// empty because something is wrong rather than because nothing is there yet
/// (the library's missing folder).
pub fn empty_state_ink<R>(
    ui: &mut egui::Ui,
    glyph: Option<&str>,
    ink: egui::Color32,
    head: &str,
    sub: &str,
    below: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    ui.vertical_centered(|ui| {
        ui.spacing_mut().item_spacing.y = EMPTY_GAP;
        if let Some(g) = glyph {
            ui.label(theme::icon_text(g, EMPTY_GLYPH_PT, ink));
        }
        ui.label(
            egui::RichText::new(head)
                .size(CONTROL_PT)
                .color(theme::text::strong()),
        );
        ui.add_space(-4.0);
        ui.add(
            egui::Label::new(
                egui::RichText::new(sub)
                    .size(SMALL_PT)
                    .color(theme::text::dim()),
            )
            .wrap(),
        );
        below(ui)
    })
    .inner
}

/// An [`empty_state`]'s glyph: larger than a row's, since it stands alone.
pub const EMPTY_GLYPH_PT: f32 = 18.0;

/// How opaque a picture dragged out of a panel is under the pointer (a kit
/// component's, an asset's), so the canvas shows through where it will land.
pub const DRAG_GHOST_ALPHA: f32 = 0.8;

/// The air a panel leaves above its [`empty_state`] (the rail panels', the
/// assistant's, the variables browser's).
pub const EMPTY_AIR: f32 = 40.0;

/// A line saying what a panel is still waiting for (*Reading Phosphor…*), at
/// the caption size in the dim ink, with a little air under it before what
/// arrives.
pub fn pending_line(ui: &mut egui::Ui, text: &str) {
    ui.label(
        egui::RichText::new(text)
            .size(CAPTION_PT)
            .color(theme::text::dim()),
    );
    ui.add_space(4.0);
}

/// The gap between an [`empty_state`]'s lines: the styles and variables
/// browser's item spacing, which the heading pulls 4pt closer to its line.
const EMPTY_GAP: f32 = 10.0;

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

/// The outline of `r` in dashes, 5 on and 3 off: something on the canvas that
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

/// The shadow under chrome that floats over the canvas and stays: an inspector
/// card, the path bar, a [`float_button`]. Lighter than [`MENU_SHADOW`], which
/// lifts what opens over them.
pub const CARD_SHADOW: egui::epaint::Shadow = egui::epaint::Shadow {
    offset: [0, 6],
    blur: 18,
    spread: 0,
    color: egui::Color32::from_black_alpha(70),
};

/// A button floating over the canvas by itself, as the assistant's ask button
/// does: a card's ground, border and [`CARD_SHADOW`], raised on hover, the
/// accent when `lit`. `paint` draws its face in the ink it is given.
pub fn float_button(
    ui: &mut egui::Ui,
    size: egui::Vec2,
    lit: bool,
    paint: impl FnOnce(&egui::Painter, egui::Rect, egui::Color32),
) -> egui::Response {
    const RADIUS: f32 = 6.0;
    let (r, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    let p = ui.painter();
    let (ground, ink) = match (lit, resp.hovered()) {
        (true, false) => (color::accent_600(), color::on_accent()),
        (true, true) => (color::accent(), color::on_accent()),
        (false, true) => (color::raised(), color::text()),
        (false, false) => (color::card(), theme::text::strong()),
    };
    p.add(CARD_SHADOW.as_shape(r, RADIUS));
    p.rect_filled(r, RADIUS, ground);
    if !lit {
        p.rect_stroke(
            r,
            RADIUS,
            egui::Stroke::new(1.0, color::card_border()),
            egui::StrokeKind::Inside,
        );
    }
    paint(p, r, ink);
    resp
}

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
    let glyph_at = egui::pos2(rect.left() + 8.0 + 7.5, rect.center().y);
    if !glyph.is_empty() {
        p.text(
            glyph_at,
            egui::Align2::CENTER_CENTER,
            glyph,
            theme::icon_font(15.0),
            glyph_col,
        );
    } else if let Some(mark) = row.mark {
        mark(
            p,
            egui::Rect::from_center_size(glyph_at, egui::vec2(15.0, 15.0)),
            glyph_col,
        );
    }
    let label_x = if bare { 8.0 } else { MENU_LABEL_X };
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
                (rect.width() - label_x - 8.0) / 2.0,
            );
            tail_cut = cut;
            let w = galley.size().x;
            p.galley(
                egui::pos2(
                    rect.right() - 8.0 - w,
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
        rect.width() - label_x - 8.0 - accel_w,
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

/// Where a [`menu_row`]'s label starts after its glyph: the inset, the 15pt glyph
/// column, 9pt of air. A list row with a box in the glyph's place uses it too.
pub const MENU_LABEL_X: f32 = MENU_ROW_INSET + 15.0 + 9.0;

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
fn text_width(ctx: &egui::Context, text: &str, pt: f32) -> f32 {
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
/// [`rule`] transposed, including the device-pixel snap. The gaps subtract
/// `item_spacing.y` back out so they stay absolute.
pub fn popup_rule(ui: &mut egui::Ui) {
    // `menu_sep`'s air and ink, measured from the neighbouring row, for a
    // column whose `item_spacing.y` is not zero.
    const ABOVE: f32 = SEP_ABOVE;
    const BELOW: f32 = SEP_BELOW;
    let spacing = ui.spacing().item_spacing.y;
    ui.add_space(ABOVE - spacing);
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::empty());
    let ppp = ui.ctx().pixels_per_point();
    let y = hairline_in_column(rect.center().y, ppp, 1.0);
    ui.painter().line_segment(
        [egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)],
        egui::Stroke::new(1.0, sep_ink()),
    );
    ui.add_space(BELOW - spacing);
}

/// A sentence inside a menu card, as a confirmation says what goes: wrapped, in
/// the muted ink, inset as far as a row's glyph on both sides and with air above
/// and below, so it neither touches the card's edge nor crowds the rows.
pub fn menu_note(ui: &mut egui::Ui, text: &str) {
    egui::Frame::NONE
        .inner_margin(egui::Margin::symmetric(8, 4))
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
        .inner_margin(egui::Margin::symmetric(8, 4))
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

/// The place every dialog card over the canvas opens — batch rename, tokens
/// import, Colour review and the other tool cards: centred across [`card_lane`]
/// (or else `canvas`), at [`dialog_top`], then `moved` by [`card_drag`]. The
/// command palette, which a person keeps working past, hangs from
/// [`canvas_popup_area`] instead.
pub fn canvas_dialog_area(
    ctx: &egui::Context,
    id: egui::Id,
    canvas: egui::Rect,
    moved: egui::Vec2,
) -> egui::Area {
    let screen = ctx.content_rect();
    let x = card_lane(ctx).unwrap_or(canvas).center().x;
    egui::Modal::default_area(id).anchor(
        egui::Align2::CENTER_TOP,
        egui::vec2(x - screen.center().x, dialog_top(ctx, id)) + moved,
    )
}

/// How far below the window's top the dialog `card` stands: centred on the
/// window's height by the height it opened at, then kept, so a card whose rows
/// fold or unfold stays under the pointer. Lifted only as far as a card grown
/// past the window's foot needs. A card not shown last pass starts over.
pub fn dialog_top(ctx: &egui::Context, card: egui::Id) -> f32 {
    let pass = ctx.cumulative_pass_nr();
    let screen = ctx.content_rect();
    let shown = ctx.memory(|m| m.area_rect(card)).map(|r| r.height());
    let opened_h = ctx.data_mut(|d| {
        let e = d.get_temp_mut_or_insert_with(card.with("dialog-top"), || DialogTop {
            h: None,
            opened: pass,
            pass,
        });
        if e.pass + 1 < pass {
            *e = DialogTop {
                h: None,
                opened: pass,
                pass,
            };
        }
        // The opening pass measures the last opening's card; the next, this one's.
        if e.h.is_none() && pass > e.opened {
            e.h = shown;
        }
        e.pass = pass;
        e.h
    });
    let now = shown.unwrap_or(0.0);
    let top = (screen.height() - opened_h.unwrap_or(now)) / 2.0;
    top.min(screen.height() - now - SCREEN_MARGIN)
        .max(SCREEN_MARGIN)
}

/// [`dialog_top`]'s memory of one card: the height it opened at, and the
/// passes it opened and was last shown in.
#[derive(Clone, Copy)]
struct DialogTop {
    h: Option<f32>,
    opened: u64,
    pass: u64,
}

/// Where this frame's cards centre across: the canvas up to the inspector's
/// cards in the editor, `None` elsewhere. Written by `MastikApp::ui` before
/// any card is shown.
pub fn set_card_lane(ctx: &egui::Context, lane: Option<egui::Rect>) {
    ctx.data_mut(|d| match lane {
        Some(l) => {
            d.insert_temp(card_lane_id(), l);
        }
        None => d.remove::<egui::Rect>(card_lane_id()),
    });
}

/// The rect [`set_card_lane`] wrote this frame, if any.
pub fn card_lane(ctx: &egui::Context) -> Option<egui::Rect> {
    ctx.data(|d| d.get_temp::<egui::Rect>(card_lane_id()))
}

fn card_lane_id() -> egui::Id {
    egui::Id::unique("card-lane")
}

/// How far a movable card has been dragged from where it opens, how far it was
/// when last placed, and the pass it was last shown in.
#[derive(Clone, Copy)]
struct CardDrag {
    moved: egui::Vec2,
    placed: egui::Vec2,
    pass: u64,
}

fn card_drag_id(card: egui::Id) -> egui::Id {
    card.with("card-drag")
}

/// Makes the card whose area is `card` movable by its title row this pass
/// ([`card_drag_handle`]) and answers how far it has been dragged, cut so the
/// card stays [`SCREEN_MARGIN`] inside the window. A card not shown last pass
/// starts over, so a closed card reopens where it opens.
pub fn card_drag(ctx: &egui::Context, card: egui::Id) -> egui::Vec2 {
    let pass = ctx.cumulative_pass_nr();
    let shown = ctx.memory(|m| m.area_rect(card));
    let bound = ctx.content_rect().shrink(SCREEN_MARGIN);
    ctx.data_mut(|d| {
        let e = d.get_temp_mut_or_insert_with(card_drag_id(card), || CardDrag {
            moved: egui::Vec2::ZERO,
            placed: egui::Vec2::ZERO,
            pass,
        });
        if e.pass + 1 < pass {
            e.moved = egui::Vec2::ZERO;
        } else if let Some(shown) = shown {
            // Measured on last pass's card, placed `e.placed` from where it opens.
            let opens = shown.translate(-e.placed);
            e.moved = keep_inside(opens, e.moved, bound);
        }
        e.placed = e.moved;
        e.pass = pass;
        e.moved
    })
}

/// The title row `rect` of a card: drags the card when [`card_drag`] made it
/// movable this pass; otherwise nothing. Call it before the row's own
/// controls, which keep their clicks over the drag.
pub fn card_drag_handle(ui: &egui::Ui, rect: egui::Rect) {
    let ctx = ui.ctx();
    let card = ui.layer_id().id;
    let key = card_drag_id(card);
    let pass = ctx.cumulative_pass_nr();
    let movable = ctx
        .data(|d| d.get_temp::<CardDrag>(key))
        .is_some_and(|e| e.pass == pass);
    if !movable {
        return;
    }
    // No cursor of its own: the row keeps the arrow, as a window's title bar does.
    let resp = ui.interact(rect, key, egui::Sense::drag());
    let delta = resp.drag_delta();
    if delta == egui::Vec2::ZERO {
        return;
    }
    ctx.data_mut(|d| {
        if let Some(mut e) = d.get_temp::<CardDrag>(key) {
            e.moved += delta;
            d.insert_temp(key, e);
        }
    });
}

/// `delta` cut so `rect` moved by it stays inside `bound`. On an axis where
/// `rect` already lies past an edge it may move only back inward.
fn keep_inside(rect: egui::Rect, delta: egui::Vec2, bound: egui::Rect) -> egui::Vec2 {
    let axis = |lo: f32, hi: f32, min: f32, max: f32, d: f32| {
        d.clamp((min - lo).min(0.0), (max - hi).max(0.0))
    };
    egui::vec2(
        axis(
            rect.left(),
            rect.right(),
            bound.left(),
            bound.right(),
            delta.x,
        ),
        axis(
            rect.top(),
            rect.bottom(),
            bound.top(),
            bound.bottom(),
            delta.y,
        ),
    )
}

/// The most height a [`canvas_dialog_area`]'s card may take: the canvas's
/// height short of [`CANVAS_POPUP_TOP`] at either end.
pub fn canvas_popup_room(canvas: egui::Rect) -> f32 {
    (canvas.height() - 2.0 * CANVAS_POPUP_TOP).max(160.0)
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
/// [`MENU_GAP`] under `drop`, right edges together as the Appearance header's
/// blend menu is, placed by [`dropdown_place`].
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
        let items = (rows + seps) as f32;
        let h = 2.0 * (MENU_BORDER + self.pad)
            + rows as f32 * MENU_ROW_H
            + seps as f32 * MENU_SEP_H
            + (items - 1.0).max(0.0);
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
    let word = p.layout_no_wrap(
        label.to_owned(),
        egui::FontId::proportional(SMALL_PT),
        title_ink,
    );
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
const HEAD_MORE_GAP: f32 = 5.0;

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
#[allow(clippy::too_many_arguments)]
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

/// An [`override_dot`] and `count` beside it, as a card header shows its
/// overrides and a [`fold_rule`] what its fold holds, from `left` and centred on
/// `mid_y`. Answers the right edge of the number.
pub fn override_count(p: &egui::Painter, left: f32, mid_y: f32, count: usize) -> f32 {
    override_dot(p, egui::pos2(left + 2.0, mid_y));
    p.text(
        egui::pos2(left + 8.0, mid_y),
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
fn mark_menu(resp: &egui::Response) -> bool {
    reset_push_menu(resp, "Reset to main", "Push to main").is_some()
}

/// The centre of every override dot a frame painted (2-pt muted circle, also the
/// layers panel's row dot).
#[cfg(test)]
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
#[cfg(test)]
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
/// grid at `ppp`, as [`drawn_text`] reads it. The centre of that line.
#[cfg(test)]
pub(crate) fn drawn_centre(y: f32, h: f32, ppp: f32) -> f32 {
    ((y - h / 2.0) * ppp).round() / ppp + h / 2.0
}

/// A [`section_head_badged`] badge: an 18-pt accent chip, accent 18% under 10-pt
/// accent-100 text, 6 pt either side, a 4-pt corner. The player bar's count of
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
#[allow(clippy::too_many_arguments)]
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

/// Horizontal inset between a [`field_frame`]'s hairline and its contents; [`grip`]
/// claims that band as part of its hit target.
pub const FIELD_PAD_X: f32 = 9.0;

/// Largest stroke weight, per-side width, and dash length or spacing the fields
/// accept, in world units: the model's own limit, so a field never offers a
/// number the model would clamp.
pub const MAX_STROKE_WIDTH: f64 = mastik_core::node::MAX_STROKE_WIDTH;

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
        select_all_on_focus(ui, &resp, text);
        resp
    })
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

/// The ink each run of a [`code_editor`]'s text takes, by byte range; the rest
/// is `color::text()`.
pub type CodeInks = Vec<(std::ops::Range<usize>, egui::Color32)>;

/// The type size of code in the script editor and its output.
pub const CODE_PT: f32 = 12.0;

/// Between two lines of code: the line height of [`CODE_PT`] monospace.
pub const CODE_LINE_H: f32 = 19.0;

/// A code row's height within its [`CODE_LINE_H`] line: the caret's and a
/// selection's, a point over the ink each side, so the caret reads as the
/// text's height rather than the line's.
pub const CODE_ROW_H: f32 = 16.0;

/// The line-number gutter's width, its numbers right-aligned in it.
pub const CODE_GUTTER_W: f32 = 44.0;

/// The gutter's line numbers: a point under the code, so they read as margin.
const CODE_GUTTER_PT: f32 = CODE_PT - 1.0;

/// `text` as one run of code at `pt` in a [`CODE_LINE_H`] line, unwrapped, as
/// [`code_editor`] lays out its text: the gutter's numbers, and their baseline.
fn code_line_job(text: &str, pt: f32, ink: egui::Color32) -> egui::text::LayoutJob {
    let mut f = egui::TextFormat::simple(egui::FontId::monospace(pt), ink);
    f.line_height = Some(CODE_LINE_H);
    let mut job = egui::text::LayoutJob::single_section(text.to_owned(), f);
    job.wrap.max_width = f32::INFINITY;
    job
}

/// A problem [`code_editor`] marks: its line's number in `ink`, and a squiggle
/// in `ink` under `span` (bytes of the text), or under the line's text.
#[derive(Clone, Debug, PartialEq)]
pub struct CodeMark {
    /// The line, from 0.
    pub line: usize,
    pub span: Option<std::ops::Range<usize>>,
    pub ink: egui::Color32,
}

/// How far [`code_editor`] moves the ink down inside a row (`drop`) and the
/// row down inside its line (`lift`), each to the pixel: the ink centred in a
/// [`CODE_ROW_H`] row, the row centred in a [`CODE_LINE_H`] line.
fn code_row_offsets(ui: &egui::Ui) -> (f32, f32) {
    let ppp = ui.ctx().pixels_per_point();
    let snap = |v: f32| (v.max(0.0) * ppp).round() / ppp;
    let ink_h = ui.fonts_mut(|f| f.row_height(&egui::FontId::monospace(CODE_PT)));
    (
        snap((CODE_ROW_H - ink_h) / 2.0),
        snap((CODE_LINE_H - CODE_ROW_H) / 2.0),
    )
}

/// What [`code_editor`] keeps of its galley: the one epaint laid out, the
/// shift applied as bits, and the shifted copy it draws.
pub(crate) type ShiftedGalley = (
    std::sync::Arc<egui::Galley>,
    [u32; 2],
    std::sync::Arc<egui::Galley>,
);

/// Drop what [`code_editor`] keeps under `id`: its inks, its galleys and the
/// text edit's state. egui never collects temp data, so a caller that moves
/// its editor to a new id calls this for the old one.
pub fn forget_code_editor(ctx: &egui::Context, id: egui::Id) {
    ctx.data_mut(|d| {
        d.remove::<(u64, std::sync::Arc<CodeInks>)>(id.with("code-inks"));
        d.remove::<ShiftedGalley>(id.with("code-galley"));
        d.remove::<egui::text_edit::TextEditState>(id);
    });
}

/// The script editor's text: monospace at [`CODE_PT`], unwrapped, its runs inked
/// by `inks`, with a gutter of line numbers. Each of `marks` inks its line's
/// number and squiggles its span; the first mark on a line wins its number.
/// `editable` false shows the text for reading. No ground of its own: it fills
/// the pane it is given, which scrolls it.
pub fn code_editor(
    ui: &mut egui::Ui,
    id: egui::Id,
    text: &mut String,
    inks: &dyn Fn(&str) -> CodeInks,
    marks: &[CodeMark],
    editable: bool,
) -> egui::text_edit::TextEditOutput {
    let font = egui::FontId::monospace(CODE_PT);
    // The layouter runs every frame, so the inks are worked out once per text
    // and theme and kept under the edit's id.
    let dark = ui.visuals().dark_mode;
    let inks_key = id.with("code-inks");
    let galley_key = id.with("code-galley");
    let mut layouter = |ui: &egui::Ui, buf: &dyn egui::TextBuffer, _wrap: f32| {
        let s = buf.as_str();
        let hash = egui::util::hash((s, dark));
        let held = ui.data(|d| d.get_temp::<(u64, std::sync::Arc<CodeInks>)>(inks_key));
        let runs = match held {
            Some((h, runs)) if h == hash => runs,
            _ => {
                let runs = std::sync::Arc::new(inks(s));
                ui.data_mut(|d| d.insert_temp(inks_key, (hash, runs.clone())));
                runs
            }
        };
        let mut job = egui::text::LayoutJob::default();
        let fmt = |ink| {
            let mut f = egui::TextFormat::simple(font.clone(), ink);
            f.line_height = Some(CODE_LINE_H);
            f
        };
        let mut at = 0;
        for (r, ink) in runs.iter().cloned() {
            if r.start < at
                || r.end > s.len()
                || !s.is_char_boundary(r.start)
                || !s.is_char_boundary(r.end)
            {
                continue;
            }
            job.append(&s[at..r.start], 0.0, fmt(color::text()));
            job.append(&s[r.clone()], 0.0, fmt(ink));
            at = r.end;
        }
        job.append(&s[at..], 0.0, fmt(color::text()));
        job.wrap.max_width = f32::INFINITY;
        let laid = ui.fonts_mut(|f| f.layout_job(job));
        // epaint makes a row the whole line tall, so the caret ran the line's
        // height, and a press just over a line's text could land on the line
        // above. Each row is cut to `CODE_ROW_H` and centred on the ink in its
        // line; a press between rows takes the nearer one. epaint also centres
        // the ink in the line it is given (`line_height`), so each row's glyphs
        // go back to an ascent below its top before `drop` moves them.
        let (drop, lift) = code_row_offsets(ui);
        // The shift copies the galley epaint's cache shares, so the shifted one
        // is kept while epaint hands back that same galley (the text, inks,
        // fonts and scale unchanged) and the shift is the same.
        let shift = [drop.to_bits(), lift.to_bits()];
        if let Some((from, at, shifted)) = ui.data(|d| d.get_temp::<ShiftedGalley>(galley_key))
            && std::sync::Arc::ptr_eq(&from, &laid)
            && at == shift
        {
            return shifted;
        }
        let mut galley = laid.clone();
        let g = std::sync::Arc::make_mut(&mut galley);
        for placed in &mut g.rows {
            placed.pos.y += lift;
            let row = std::sync::Arc::make_mut(&mut placed.row);
            row.size.y = CODE_ROW_H;
            let dy = row
                .glyphs
                .first()
                .map_or(drop, |g| g.font_ascent + drop - g.pos.y);
            for glyph in &mut row.glyphs {
                glyph.pos.y += dy;
            }
            row.visuals.mesh.translate(egui::vec2(0.0, dy));
            row.visuals.mesh_bounds = row.visuals.mesh_bounds.translate(egui::vec2(0.0, dy));
        }
        let kept: ShiftedGalley = (laid, shift, galley.clone());
        ui.data_mut(|d| d.insert_temp(galley_key, kept));
        galley
    };
    let (gutter, out) = ui
        .horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let (gutter, _) =
                ui.allocate_exact_size(egui::vec2(CODE_GUTTER_W, 0.0), egui::Sense::empty());
            let out = egui::TextEdit::multiline(text)
                .id(id)
                .frame(egui::Frame::NONE)
                .code_editor()
                .lock_focus(true)
                .interactive(editable)
                .desired_width(f32::INFINITY)
                .desired_rows(1)
                .margin(egui::Margin::symmetric(10, 0))
                .layouter(&mut layouter)
                .show(ui);
            (gutter, out)
        })
        .inner;
    let p = ui.painter();
    // A code row's baseline is an ascent and `drop` below the row's top (the
    // layouter above), and the numbers are a point smaller: each number is laid
    // out in a line of the same height and moved so its baseline is the code's.
    let first_glyph = |pt: f32| {
        let g = ui.fonts_mut(|f| f.layout_job(code_line_job("0", pt, color::text())));
        g.rows
            .first()
            .and_then(|r| r.row.glyphs.first())
            .map_or((0.0, 0.0), |gl| (gl.pos.y, gl.font_ascent))
    };
    let lift = first_glyph(CODE_PT).1 + code_row_offsets(ui).0 - first_glyph(CODE_GUTTER_PT).0;
    // Only the rows in view get a number; the rest are counted past.
    let shown = ui.clip_rect().expand(CODE_LINE_H).y_range();
    let mut line = 0usize;
    let mut starts = true;
    for row in &out.galley.rows {
        let top = out.galley_pos.y + row.rect().top();
        let y = out.galley_pos.y + row.rect().center().y;
        if starts && !shown.contains(y) {
            line += 1;
        } else if starts {
            let ink = marks
                .iter()
                .find(|m| m.line == line)
                .map_or_else(theme::text::faint, |m| m.ink);
            let number = ui.fonts_mut(|f| {
                f.layout_job(code_line_job(&(line + 1).to_string(), CODE_GUTTER_PT, ink))
            });
            p.galley(
                egui::pos2(gutter.right() - 10.0 - number.size().x, top + lift),
                number,
                ink,
            );
            let r = row.rect().translate(out.galley_pos.to_vec2());
            for m in marks.iter().filter(|m| m.line == line) {
                let (a, b) = match &m.span {
                    Some(s) if s.end <= text.len() => {
                        let x = |b: usize| {
                            let c = text.get(..b).map_or(0, |t| t.chars().count());
                            out.galley
                                .pos_from_cursor(egui::text::CCursor::new(c))
                                .left()
                                + out.galley_pos.x
                        };
                        // An empty span (the end of the text) still shows a mark.
                        (x(s.start), x(s.end).max(x(s.start) + CODE_PT / 2.0))
                    }
                    _ if row.row.glyphs.is_empty() => continue,
                    _ => (r.left(), r.right()),
                };
                // In the line's air under the row, clear of the descenders.
                paint_squiggle_in(
                    p,
                    egui::pos2(a, r.bottom()),
                    egui::pos2(b, r.bottom()),
                    m.ink,
                );
            }
            line += 1;
        }
        starts = row.ends_with_newline;
    }
    out
}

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
struct SuggestList {
    open: bool,
    /// The row the keys light: `0` is the hint's (the empty field), `1 + i` is
    /// `names[i]`.
    lit: Option<usize>,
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
const REFUSAL_SLOT_W: f32 = 22.0;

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
    ui.scope(|ui| {
        if refused.is_some() {
            ui.visuals_mut().widgets.inactive.bg_stroke = refused_stroke();
        }
        let frame = edit_frame(ui, &font, size.y - FIELD_BORDER_H, FIELD_PAD_X);
        field_row_inset(ui, size, 0.0, 0.0, |ui| {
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
    })
    .inner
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

/// A dropdown's closed face when its choice has no glyph: the word at
/// [`CONTROL_PT`] in the value ink, [`glyph_and_text`]'s glyphless twin.
pub fn combo_text(text: &str) -> egui::WidgetText {
    egui::RichText::new(text)
        .size(CONTROL_PT)
        .color(color::text())
        .into()
}

/// The side of a [`search_box`]'s clear button, and its inset from the field's
/// right edge.
const SEARCH_CLEAR: f32 = 20.0;
const SEARCH_CLEAR_INSET: f32 = 4.0;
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
        // takes only the magnifier's. The bare `CLICK` flag: `Sense::click()`
        // adds `FOCUSABLE`, a tab stop in front of the edit.
        let row = ui.interact(ui.max_rect(), id.with("row"), egui::Sense::CLICK);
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
}

/// Format a field's number at most `decimals` places, trailing zeros trimmed, so
/// `160` stays `160` while `411.672736…` reads `411.67`. For
/// `DragValue::custom_formatter`: it would otherwise derive its precision from the
/// drag speed, fifteen places on a cursor wrap's zero-speed pass.
pub fn number(decimals: usize) -> impl Fn(f64, std::ops::RangeInclusive<usize>) -> String {
    move |v, _| {
        let s = format!("{v:.decimals$}");
        let Some(trimmed) = s.contains('.').then(|| {
            let t = s.trim_end_matches('0');
            t.strip_suffix('.').unwrap_or(t)
        }) else {
            return s;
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
const WRAP_EDGE: f32 = 24.0;

/// How many passes a requested teleport is waited for before giving up.
///
/// A platform that refuses `set_cursor_position` reports nothing back, so without
/// a deadline one unanswered request would block every later wrap.
const WRAP_GIVE_UP: u64 = 20;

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
fn scrub_strip(ctx: &egui::Context, strip: &egui::Response, scrub: &Scrub, value: &mut f64) {
    let id = strip.id.with("precise");
    // Only while it still settles to the shown value, so a value changed from
    // elsewhere mid-gesture restarts the count from what is there.
    let carried = match strip.drag_started() {
        true => None,
        false => ctx
            .data(|d| d.get_temp::<f64>(id))
            .filter(|p| scrub.settle(*p) == *value),
    };
    let speed = scrub_speed_for_value(ctx, scrub.speed);
    // Clamped, so travel past a bound is not owed back before the value moves.
    let precise = (carried.unwrap_or(*value) + f64::from(strip.drag_delta().x) * speed)
        .clamp(*scrub.range.start(), *scrub.range.end());
    ctx.data_mut(|d| d.insert_temp(id, precise));
    *value = scrub.settle(precise);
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
const PREFIX_PT: f32 = 13.0;
/// Type size of a [`Prefix::Icon`].
const PREFIX_ICON_PT: f32 = 15.0;
/// Space between a prefix and the number it labels.
const PREFIX_GAP: f32 = GLYPH_TEXT_GAP;
/// How far past its own text a clickable [`Suffix`]'s hit box reaches on each side.
const SUFFIX_HIT_PAD: f32 = 4.0;
/// Type size of the unit itself, smaller than [`PREFIX_PT`] on purpose: it sits
/// alone at the far end of a field and must not compete with the number.
const SUFFIX_PT: f32 = SMALL_PT;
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

/// How near a [`split_handle`]'s line a press must land to take it.
pub const SPLIT_REACH: f32 = 12.0;

/// A before-and-after split's divider: an accent line down `rect` at `x`, with a
/// narrow grip at its middle wearing the drag grip's six dots, in the ink a glyph
/// takes on the accent. The compare's Swipe and the trace card's preview draw it;
/// only the line, within [`SPLIT_REACH`], drags.
pub fn split_handle(painter: &egui::Painter, rect: egui::Rect, x: f32) {
    let accent = color::accent();
    painter.line_segment(
        [egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())],
        egui::Stroke::new(2.0, accent),
    );
    let grip = egui::Rect::from_center_size(egui::pos2(x, rect.center().y), egui::vec2(14.0, 36.0));
    painter.rect_filled(grip, 7.0, accent);
    painter.text(
        grip.center(),
        egui::Align2::CENTER_CENTER,
        icon::DOTS_SIX_VERTICAL,
        theme::icon_font(12.0),
        color::accent_ink(),
    );
}

/// A list in a popover as tall as its content, up to `max_h`, scrolling with no
/// bar past it: the kit update and publish popovers. ⚠️ The height is asked as
/// a minimum, as last frame measured it: an `Area` hands a scroll area last
/// frame's size, so a maximum alone would never grow back after the content
/// shrank. A change of height paints one more frame.
pub fn fit_scroll<R>(
    ui: &mut egui::Ui,
    id: &str,
    max_h: f32,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let h_id = egui::Id::unique((id, "fit-scroll-h"));
    let last = ui.data(|d| d.get_temp::<f32>(h_id)).unwrap_or(0.0);
    let out = egui::ScrollArea::vertical()
        .id_salt(id)
        .max_height(max_h)
        .min_scrolled_height(last.min(max_h))
        .auto_shrink([false, true])
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .show(ui, add);
    let measured = out.content_size.y;
    if (measured - last).abs() > 0.5 {
        ui.data_mut(|d| d.insert_temp(h_id, measured));
        ui.ctx().request_repaint();
    }
    out.inner
}

/// Lay this pass out again before it is shown when `size`, a popup's measured
/// size under `id`, differs from last pass's. An `Area` kept on screen is placed
/// by last pass's size, so a popup whose rows come and go would show one frame
/// in the wrong place, then jump. The discarded pass already stored the new
/// size, so the redo is placed right. Lets a popup change height freely.
pub fn settle_size(ctx: &egui::Context, id: egui::Id, size: egui::Vec2) {
    let last = ctx.data(|d| d.get_temp::<egui::Vec2>(id));
    ctx.data_mut(|d| d.insert_temp(id, size));
    if last.is_some_and(|l| (l - size).abs().max_elem() > 0.5) {
        ctx.request_discard("popup size changed");
    }
}

/// The tallest a [`fit_scroll`] list may stand in a popover hung at `top`: `cap`,
/// or the window's room under `top` less the popover's own `chrome` (title,
/// footer, padding), never under [`POPOVER_LIST_MIN_H`].
pub fn popover_list_max(ctx: &egui::Context, top: f32, chrome: f32, cap: f32) -> f32 {
    let room = ctx.content_rect().bottom() - top - chrome - SCREEN_MARGIN;
    cap.min(room).max(POPOVER_LIST_MIN_H)
}

/// The least a popover's list is given however short the window, so a few rows
/// always show.
pub const POPOVER_LIST_MIN_H: f32 = 120.0;

/// How tall a scrolled list's top fade is ([`scroll_fade_top`]).
pub const SCROLL_FADE_H: f32 = 20.0;

/// Fade the top of a scrolled list's `viewport` into `ground`, the panel behind
/// it, so rows pass under a section header instead of being cut off. Comes in over
/// the first [`SCROLL_FADE_H`] of scroll, so an unscrolled first row is untouched.
pub fn scroll_fade_top(ui: &egui::Ui, viewport: egui::Rect, offset_y: f32, ground: egui::Color32) {
    let strength = (offset_y / SCROLL_FADE_H).clamp(0.0, 1.0);
    if strength <= 0.0 || viewport.height() <= 0.0 {
        return;
    }
    let band = egui::Rect::from_min_max(
        viewport.min,
        egui::pos2(
            viewport.max.x,
            viewport.top() + SCROLL_FADE_H.min(viewport.height()),
        ),
    );
    let solid = ground.gamma_multiply(strength);
    let clear = egui::Color32::TRANSPARENT;
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(band.left_top(), solid);
    mesh.colored_vertex(band.right_top(), solid);
    mesh.colored_vertex(band.right_bottom(), clear);
    mesh.colored_vertex(band.left_bottom(), clear);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    ui.painter().add(egui::Shape::mesh(mesh));
}

/// Speed of an edge-triggered auto-scroll along one axis, in points per second:
/// `0.0` while `p` is clear of both bands, rising quadratically to ±`top` at the
/// edge of `min..max`. Shared by `canvas::autopan` and the layers tree; a
/// container narrower than two bands scrolls in neither direction.
pub fn edge_scroll_speed(p: f32, min: f32, max: f32, band: f32, top: f32) -> f32 {
    if max - min < 2.0 * band {
        return 0.0;
    }
    let past = if p > max - band {
        p - (max - band)
    } else if p < min + band {
        p - (min + band)
    } else {
        return 0.0;
    };
    let t = (past / band).clamp(-1.0, 1.0);
    t * t * t.signum() * top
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

/// Height of every list row: a dropdown's (a floor over the natural height, set by
/// [`popup_rows`]) and a menu's that allocates its rows exactly (the context menus,
/// `docs/context-menus.md` §8, and the top bar's menus), glyph column or not.
pub const MENU_ROW_H: f32 = 24.0;

/// The air between a button and the menu it opens (the top bar's menus and the
/// inspector's popup menus), which `egui::Popup::menu` leaves at none.
pub const MENU_GAP: f32 = 6.0;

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

/// Width of a value field's key button: the timeline row's key's, so the two
/// diamonds match.
const KEY_SLOT_W: f32 = 18.0;

/// A field's key diamond, from its centre to each point: the timeline row's.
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
        scrub_strip(ui.ctx(), &lead_resp, &scrub, value);
        nudged = true;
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
            let dv = build(
                egui::DragValue::new(&mut *value)
                    .speed(scrub.speed)
                    .range(scrub.range.clone())
                    // As in `value_field_f64`: egui would otherwise rewrite a stored
                    // out-of-range value every frame.
                    .clamp_existing_to_range(false)
                    .custom_parser(crate::expr::eval),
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
    if resp.dragged() || resp.drag_stopped() {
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
            if let (Some((tick_slot, slot)), Some(meter)) = (meter_slots, meter) {
                // The ink box: the content width plus both paddings, inside the border.
                let ink = egui::Rect::from_min_size(
                    ui.cursor().min - egui::vec2(FIELD_PAD_X, 0.0),
                    egui::vec2(full + FIELD_PAD_X * 2.0, inner_h),
                );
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
                    ui.painter().set(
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
                ui.painter().set(
                    slot,
                    egui::epaint::RectShape::filled(bar, corner, meter_wash()),
                );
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
                scrub_strip(ui.ctx(), &lead_resp, &scrub, value);
                nudged = true;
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
            let dv = build(
                egui::DragValue::new(value)
                    .speed(scrub.speed)
                    .range(scrub.range.clone())
                    // The range bounds what a gesture can reach, not what the document
                    // holds: egui's default rewrites a stored out-of-range value every
                    // frame and `mark_changed` below would report a user edit.
                    .clamp_existing_to_range(false)
                    // Set before `build`, so a caller's own parser wins.
                    .custom_parser(typed_parser(ui.ctx(), number_id)),
            );
            let dv = scrub_speed_for(ui.ctx(), dv);
            let typing = boxed.memory(|m| m.has_focus(number_id))
                && egui::TextEdit::load_state(boxed.ctx(), number_id).is_some();
            if typing != was_typing {
                ui.data_mut(|d| d.insert_temp(typing_id, typing));
                ui.ctx().request_repaint();
            }
            if !typing {
                boxed.shrink_clip_rect(digits);
            }
            let mut resp = boxed.add(dv);
            keep_typed(ui.ctx(), number_id, before, held, value);
            scrub_cursor(&resp);
            ui.advance_cursor_after_rect(digits);
            if resp.dragged() {
                wrap_scrub(ui.ctx());
            }
            // `settle` also re-clamps, since a rounded value can step outside a bound.
            if resp.dragged() || resp.drag_stopped() {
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
            }
            // Painted after the value, so a selection block cannot land on the label.
            let at = egui::pos2(strip.left(), prefix_top(&lead, resp.rect.center().y));
            if animated {
                // The tint: the whole field, under its hairline.
                ui.painter()
                    .rect_filled(row_rect, 5, theme::color::accent_a(18));
            }
            match mark {
                None => {
                    ui.painter().galley(at, lead, theme::text::faint());
                }
                // The box, not the number's rect, which a long number runs past.
                Some(_) if reset_focused || ui.rect_contains_pointer(strip.union(digits)) => {
                    ui.painter().text(
                        strip.left_center() + egui::vec2(lead.size().x / 2.0, 0.0),
                        egui::Align2::CENTER_CENTER,
                        icon::ARROW_COUNTER_CLOCKWISE,
                        theme::icon_font(12.0),
                        theme::text::strong(),
                    );
                }
                Some(_) => {
                    let w = lead.size().x;
                    ui.painter().galley(at, lead, theme::text::strong());
                    override_dot(ui.painter(), at + egui::vec2(w + 1.5, 3.0));
                }
            }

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

            let mut unit = None;
            if let Some((s, galley)) = trail {
                // Text that lights up, not a chip (`%` and `px` do not fill a box
                // alike); it hangs `SUFFIX_BLEED` into the field's padding, or sits
                // left of the key.
                let text_right = band.right() - key_w;
                let hit_rect = egui::Rect::from_min_max(
                    egui::pos2(text_right - galley.size().x - SUFFIX_HIT_PAD, band.top()),
                    egui::pos2(text_right + SUFFIX_HIT_PAD, band.bottom()),
                );
                let mut ink = theme::text::faint();
                if s.clickable && slot_key.is_none() {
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
            }
            (resp, unit)
        })
    });

    // The row paints the typing edge (`framed_row`): the number's focus only, as a
    // focused ↺ is keyboard focus, which the ring shows.
    let (resp, unit) = scope.inner;
    (resp, unit, act)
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
    let at_key = matches!(k, KeyMark::Keyed { at_key: true, .. });
    let hit = ui
        .interact(rect, key_id, egui::Sense::click())
        .on_hover_cursor(egui::CursorIcon::Default)
        .on_hover_text(match at_key {
            true => "Remove the key at the playhead",
            false => "Add a key at the playhead",
        });
    // The timeline row's inks, so a field's key and its row's look alike.
    let ink = match (hit.hovered() || hit.has_focus(), k) {
        (true, _) => theme::text::strong(),
        (false, KeyMark::Keyed { .. }) => color::accent_200(),
        (false, _) => theme::text::faint(),
    };
    diamond(ui.painter(), rect.center(), KEY_R, at_key, ink);
    hit.clicked()
}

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
/// [`IconButton`] role fits (the Align row's 24×22 cells); every other caller
/// goes through [`icon_button_as`]. Paints its own ground so it can be
/// transparent at rest, tinted on hover, and accent-filled when `active`.
/// `enabled: false` dims the glyph and suppresses hover feedback.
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
fn icon_button_ground(p: &egui::Painter, rect: egui::Rect, active: bool, hovered: bool) {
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
    /// Nothing to do: a dimmed glyph and no hover feedback. Callers must still
    /// ignore the click; this only draws the state.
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

/// How far a [`focus_ring`] sits outside the widget it marks; the ring's corner is
/// [`BUTTON_R`] plus this gap, to stay concentric with the button.
const FOCUS_GAP: f32 = 2.0;

/// Where widget `id` was registered, this pass or the last, read without side
/// effects. Not `Context::read_response`: building a `Response` surrenders the
/// widget's focus on a frame whose click landed elsewhere, so reading the focused
/// widget that way drops a field focused by the click that opened it.
pub fn widget_rect(ctx: &egui::Context, id: egui::Id) -> Option<egui::WidgetRect> {
    ctx.viewport(|v| {
        v.this_pass
            .widgets
            .get(id)
            .or_else(|| v.prev_pass.widgets.get(id))
            .copied()
    })
}

/// Keyboard focus for one frame, like CSS `:focus-visible`. Made at the top of the
/// frame body, before any widget runs; dropped after the last, on every return
/// path. On drop it moves a `Tab` an open surface held ([`hold_tab`]) and paints
/// [`focus_ring`]. Every focusable control gets both without doing anything.
pub struct KeyboardFocus {
    ctx: egui::Context,
    /// This frame's `Tab`, `Some(true)` with `Shift`, unless the canvas keeps it.
    tab: Option<bool>,
    /// Whether `begin` moved it along an open surface.
    held: bool,
    /// Whether anything held the focus as the frame began.
    focused: bool,
}

impl KeyboardFocus {
    /// Updates the visibility latch (`Tab` turns it on, a pointer press or `Escape`
    /// off) and, when a surface held `Tab` last frame, moves this frame's `Tab`
    /// along it before any widget runs, taking it from egui. Moved here rather than
    /// after the widgets, so the control gaining the focus sees `gained_focus` and a
    /// field selects its text. `canvas_tab`: the canvas has a use for `Tab` (a text
    /// session, a path's points), which it keeps while no control holds the focus.
    pub fn begin(ctx: &egui::Context, canvas_tab: bool) -> Self {
        // Reads and writes one at a time: the context lock is not re-entrant.
        let pressed = ctx.input(|i| tab_pressed(&i.events));
        let keyed = ctx
            .data_mut(|d| d.remove_temp::<bool>(keyed_press_id()))
            .is_some();
        let pointed = !keyed && ctx.input(|i| i.pointer.any_pressed());
        let escaped = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let focused = ctx.memory(|m| m.focused());
        // Spent here, so a control keeps `Tab` only on frames it asked to.
        let kept = ctx.data_mut(|d| {
            let kept = d.get_temp::<egui::Id>(kept_tab_id());
            d.remove::<egui::Id>(kept_tab_id());
            kept
        });
        let tab = pressed
            .filter(|_| focused.is_some() || !canvas_tab)
            .filter(|_| focused.is_none() || focused != kept);
        let open = ctx.data(|d| d.get_temp::<Option<egui::LayerId>>(open_id()).flatten());
        let held = match (tab, open) {
            (Some(_), Some(top)) => holds(ctx, top, focused),
            _ => false,
        };
        ctx.data_mut(|d| {
            let was = d.get_temp::<bool>(visible_id()).unwrap_or(false);
            d.insert_temp(visible_id(), (was || tab.is_some()) && !pointed && !escaped);
            d.remove::<Vec<egui::LayerId>>(holders_id());
        });
        if let (true, Some(top), Some(back)) = (held, open, tab) {
            ctx.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
            cycle_focus(ctx, top, back, Pass::Last);
        }
        Self {
            ctx: ctx.clone(),
            tab,
            held,
            focused: focused.is_some(),
        }
    }
}

/// Whether the open surface on `top` takes a `Tab`: while nothing is focused, the
/// focus is on it, or it is a modal. A card the person tabs past (Find, Colour
/// review) leaves a focus in the panels to walk them.
fn holds(ctx: &egui::Context, top: egui::LayerId, focused: Option<egui::Id>) -> bool {
    let modal = ctx.memory(|m| m.top_modal_layer()).is_some();
    let on = focused
        .and_then(|id| widget_rect(ctx, id))
        .map(|w| w.layer_id);
    modal || focused.is_none() || on == Some(top)
}

impl Drop for KeyboardFocus {
    fn drop(&mut self) {
        if std::thread::panicking() {
            return;
        }
        let ctx = &self.ctx;
        let holders = ctx
            .data(|d| d.get_temp::<Vec<egui::LayerId>>(holders_id()))
            .unwrap_or_default();
        // The higher `Order` wins; within one, the area on top of it, else the later.
        let top = holders
            .into_iter()
            .reduce(|a, b| match a.order.cmp(&b.order) {
                std::cmp::Ordering::Greater => a,
                std::cmp::Ordering::Less => b,
                std::cmp::Ordering::Equal => {
                    match ctx.memory(|m| m.areas().top_layer_id(a.order)) == Some(a) {
                        true => a,
                        false => b,
                    }
                }
            });
        let was_open = ctx.data(|d| d.get_temp::<Option<egui::LayerId>>(open_id()).flatten());
        ctx.data_mut(|d| d.insert_temp(open_id(), top));
        // A surface that opened this frame was not there for `begin` to move the
        // key along: egui kept it, and a move it made into the surface stands. Only
        // from no focus, as `holds` asks.
        if let (Some(top), Some(back), false, None, false) =
            (top, self.tab, self.held, was_open, self.focused)
        {
            cycle_focus(ctx, top, back, Pass::ThisUnlessIn);
        }
        focus_ring(ctx);
    }
}

fn visible_id() -> egui::Id {
    egui::Id::unique("focus-visible")
}

/// The layers that called [`hold_tab`] this frame.
fn holders_id() -> egui::Id {
    egui::Id::unique("focus-holders")
}

/// The topmost surface that held `Tab` at the end of last frame, if any.
fn open_id() -> egui::Id {
    egui::Id::unique("focus-surface-open")
}

/// Keeps `Tab` inside the surface this `ui` draws: a popover, a dialog, a card
/// over the canvas. Call it anywhere in the surface's body, every frame it shows.
/// The first `Tab` after it opens focuses its first control and `Shift+Tab` its
/// last; from either end the focus wraps round, never leaving for the panels
/// behind it. When several are open, the topmost holds.
pub fn hold_tab(ui: &egui::Ui) {
    let layer = ui.layer_id();
    ui.ctx().data_mut(|d| {
        let holders = d.get_temp_mut_or_default::<Vec<egui::LayerId>>(holders_id());
        if !holders.contains(&layer) {
            holders.push(layer);
        }
    });
}

/// Leaves `Tab` with the focused control `id`, which reads it itself (the chart
/// data grid moves its cursor), rather than [`hold_tab`]'s surface moving the
/// focus on. It holds for the next frame only, so call it on every frame `id`
/// wants the key; egui's own focus lock filter does not reach the surface's ring.
pub fn keep_tab(ctx: &egui::Context, id: egui::Id) {
    ctx.data_mut(|d| d.insert_temp(kept_tab_id(), id));
}

/// The control that called [`keep_tab`] last frame.
fn kept_tab_id() -> egui::Id {
    egui::Id::unique("focus-kept-tab")
}

/// Spends this frame's `Escape` on the popup open last frame: one press closes the
/// open dropdown, menu or suggestion list and nothing else, so neither the surface
/// hosting it nor the canvas's selection hears it. Called once at the top of the
/// frame body, before any key reader. egui's own popups (a `ComboBox`,
/// `Popup::menu`, a context menu) are closed here; one the app holds open asks for
/// the press with [`keep_escape`] and closes on [`popup_escaped`]. A modal, or a
/// surface holding the keyboard as one, asks with [`keep_modal_escape`] and is
/// given the press next, while no popup is open ([`modal_escaped`]). A popover (a
/// card hosting popups of its own) asks with [`keep_popover_escape`] and is given
/// the press only while neither is up.
pub fn claim_popup_escape(ctx: &egui::Context) {
    // One accessor at a time: the context lock is not re-entrant.
    let kept = ctx
        .data_mut(|d| d.remove_temp::<bool>(kept_escape_id()))
        .is_some();
    let modal = ctx
        .data_mut(|d| d.remove_temp::<bool>(kept_modal_escape_id()))
        .is_some();
    let popover = ctx
        .data_mut(|d| d.remove_temp::<bool>(kept_popover_escape_id()))
        .is_some();
    let open = kept || egui::Popup::is_any_open(ctx);
    let pressed = ctx.input(|i| i.key_pressed(egui::Key::Escape));
    let claimed = open && pressed;
    let modal_claimed = !open && modal && pressed;
    let popover_claimed = !open && !modal && popover && pressed;
    if claimed {
        spend_escape(ctx);
        egui::Popup::close_all(ctx);
    }
    ctx.data_mut(|d| {
        d.insert_temp(escaped_id(), claimed);
        d.insert_temp(modal_escaped_id(), modal_claimed);
        d.insert_temp(popover_escaped_id(), popover_claimed);
    });
}

/// Removes this frame's `Escape` presses from the input, so no reader after this
/// one hears them: neither the app's readers nor egui's own popups, modals and
/// focus, which all count the key events.
pub fn spend_escape(ctx: &egui::Context) {
    ctx.input_mut(|i| {
        i.events.retain(|e| {
            !matches!(
                e,
                egui::Event::Key {
                    key: egui::Key::Escape,
                    ..
                }
            )
        });
    });
}

/// Marks a modal, or a surface holding the keyboard over the editor as one does
/// (the command bar, the player while it holds the keys), as up, so next frame's
/// `Escape` is its when no popup is open, and never a popover's under it. Call it
/// on every frame the surface ends still up, never on the one it closes on, or
/// the next press is lost to it. The press stays in the input for it to read.
/// `MastikApp::frame_body` calls it for every modal `dialog_is_up` names and
/// the palette; the publish popover takes `Escape` as a popover does.
pub fn keep_modal_escape(ctx: &egui::Context) {
    ctx.data_mut(|d| d.insert_temp(kept_modal_escape_id(), true));
}

/// Whether [`claim_popup_escape`] gave this frame's `Escape` to a modal: one was
/// up last frame and no popup was open.
pub fn modal_escaped(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(modal_escaped_id()))
        .unwrap_or(false)
}

/// Marks a popup whose open state the app holds (not egui's memory) as open, so
/// next frame's `Escape` is [`claim_popup_escape`]'s. Call it on every frame the
/// popup ends still open, never on one it closes on (a pick, a press away), or
/// the next press is spent on a popup no longer there. Close it when
/// [`popup_escaped`] says so.
pub fn keep_escape(ctx: &egui::Context) {
    ctx.data_mut(|d| d.insert_temp(kept_escape_id(), true));
}

/// Whether [`claim_popup_escape`] spent this frame's `Escape` on an open popup.
pub fn popup_escaped(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(escaped_id()))
        .unwrap_or(false)
}

/// Marks a popover the app holds open (an inspector popover, a top-bar dropdown,
/// the contrast fix card) as open, so next frame's `Escape` is its when no popup
/// inside or over it was open and no modal stood over it (so a popover is never
/// hosted inside a modal). Call it every frame the popover shows, and close it
/// on [`popover_escaped`] after drawing its body. The press stays in the input: a
/// typed field in the popover reads it to give its text up, where its loss of
/// focus alone would commit it. `MastikApp::frame_body`'s key routing reads
/// [`popover_escaped`] so no rung of the ladder pays out.
pub fn keep_popover_escape(ctx: &egui::Context) {
    ctx.data_mut(|d| d.insert_temp(kept_popover_escape_id(), true));
}

/// Whether [`claim_popup_escape`] gave this frame's `Escape` to an open popover.
pub fn popover_escaped(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(popover_escaped_id()))
        .unwrap_or(false)
}

/// Set by [`keep_escape`], spent by the next [`claim_popup_escape`].
fn kept_escape_id() -> egui::Id {
    egui::Id::unique("popup-kept-escape")
}

/// Set by [`keep_popover_escape`], spent by the next [`claim_popup_escape`].
fn kept_popover_escape_id() -> egui::Id {
    egui::Id::unique("popover-kept-escape")
}

/// Set by [`keep_modal_escape`], spent by the next [`claim_popup_escape`].
fn kept_modal_escape_id() -> egui::Id {
    egui::Id::unique("modal-kept-escape")
}

/// This frame's answer of [`claim_popup_escape`] for a modal.
fn modal_escaped_id() -> egui::Id {
    egui::Id::unique("modal-escaped")
}

/// This frame's answer of [`claim_popup_escape`] for a popup.
fn escaped_id() -> egui::Id {
    egui::Id::unique("popup-escaped")
}

/// This frame's answer of [`claim_popup_escape`] for a popover.
fn popover_escaped_id() -> egui::Id {
    egui::Id::unique("popover-escaped")
}

/// Moves the focus one stop along the surface `ui` draws, as `Tab` (or, `back`,
/// `Shift+Tab`) would: for a control that kept this frame's `Tab` ([`keep_tab`])
/// and finds it has no use for it after all.
pub fn pass_tab(ui: &egui::Ui, back: bool) {
    cycle_focus(ui.ctx(), ui.layer_id(), back, Pass::Last);
}

/// Which frame's controls [`cycle_focus`] walks.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pass {
    /// Last frame's, before this one's widgets run.
    Last,
    /// This frame's, after its widgets; a focus already on the layer stands.
    ThisUnlessIn,
}

/// Moves the focus one tab stop along `layer`'s controls, in the order they were
/// laid out, wrapping at either end. A focus outside the layer enters at the end
/// the key points to.
fn cycle_focus(ctx: &egui::Context, layer: egui::LayerId, back: bool, pass: Pass) {
    let mut stops: Vec<egui::Id> = Vec::new();
    ctx.viewport(|v| {
        let widgets = match pass {
            Pass::Last => &v.prev_pass.widgets,
            Pass::ThisUnlessIn => &v.this_pass.widgets,
        };
        for w in widgets.get_layer(layer) {
            if w.enabled && w.sense.is_focusable() && !stops.contains(&w.id) {
                stops.push(w.id);
            }
        }
    });
    if stops.is_empty() {
        return;
    }
    let focused = ctx.memory(|m| m.focused());
    let at = focused.and_then(|f| stops.iter().position(|&s| s == f));
    if pass == Pass::ThisUnlessIn && at.is_some() {
        return;
    }
    let n = stops.len();
    let next = match (at, back) {
        (Some(i), false) => (i + 1) % n,
        (Some(i), true) => (i + n - 1) % n,
        (None, false) => 0,
        (None, true) => n - 1,
    };
    ctx.memory_mut(|m| m.request_focus(stops[next]));
    // The ring comes a frame after the focus, and nothing else asks for that frame.
    ctx.request_repaint();
}

/// Whether the keyboard moved the focus last: on after `Tab`, off at any pointer
/// press. The pointer never shows [`focus_ring`].
pub fn focus_visible(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(visible_id()))
        .unwrap_or(false)
}

/// The accent hairline outside whatever the keyboard has focused, painted last on
/// the focused widget's own layer so it sits under any surface above it, and cut
/// where the widget is. Never on a text entry, whose [`typing_edge`] already says
/// where keys go, and not on the frame focus arrives: a number field becomes its
/// text entry only on its next frame.
fn focus_ring(ctx: &egui::Context) {
    if !focus_visible(ctx) {
        return;
    }
    let Some(id) = ctx.memory(|m| m.focused()) else {
        return;
    };
    if !ctx.memory(|m| m.had_focus_last_frame(id)) {
        ctx.request_repaint();
        return;
    }
    if egui::TextEdit::load_state(ctx, id).is_some() {
        return;
    }
    let Some(w) = ctx.viewport(|v| v.this_pass.widgets.get(id).copied()) else {
        return;
    };
    let ring = w.rect.expand(FOCUS_GAP);
    if !w.interact_rect.is_positive() {
        // Scrolled wholly out of view.
        return;
    }
    let clip = ring_clip(w.rect, w.interact_rect, ring.expand(1.0));
    ctx.layer_painter(w.layer_id)
        .with_clip_rect(clip)
        .rect_stroke(
            ring,
            egui::CornerRadius::same(BUTTON_R + FOCUS_GAP as u8),
            egui::Stroke::new(1.0, color::accent()),
            egui::StrokeKind::Outside,
        );
}

/// Where a focus ring may paint: all of `room` (the ring and its stroke), except on
/// a side where `shown`, the widget `rect` cut to its clip, was cut; there, at the
/// cut. Cutting to `shown` itself would hide a ring that lies outside it.
fn ring_clip(rect: egui::Rect, shown: egui::Rect, room: egui::Rect) -> egui::Rect {
    let side = |cut: bool, at: f32, open: f32| if cut { at } else { open };
    egui::Rect::from_min_max(
        egui::pos2(
            side(shown.min.x > rect.min.x, shown.min.x, room.min.x),
            side(shown.min.y > rect.min.y, shown.min.y, room.min.y),
        ),
        egui::pos2(
            side(shown.max.x < rect.max.x, shown.max.x, room.max.x),
            side(shown.max.y < rect.max.y, shown.max.y, room.max.y),
        ),
    )
}

/// Scrolls the scroll area whose content `ui` is so the control the keyboard just
/// focused is in view. Call it last inside the content of a scroll area that holds
/// tab stops; a focus outside the content, or one the pointer gave, is left alone.
pub fn keep_focus_in_view(ui: &egui::Ui) {
    let ctx = ui.ctx();
    if !focus_visible(ctx) {
        return;
    }
    let Some(id) = ctx.memory(|m| m.focused()) else {
        return;
    };
    let Some(w) = ctx.viewport(|v| v.this_pass.widgets.get(id).copied()) else {
        return;
    };
    // Once per focus: a person scrolling the focused control away is not undone.
    let key = ui.scope_id().with("focus-scrolled");
    if ctx.data(|d| d.get_temp::<egui::Id>(key)) == Some(id) {
        return;
    }
    ctx.data_mut(|d| d.insert_temp(key, id));
    let ring = w.rect.expand(FOCUS_GAP + 1.0);
    if w.layer_id == ui.layer_id()
        && ui.min_rect().intersects(w.rect)
        && !ui.clip_rect().contains_rect(ring)
    {
        ui.scroll_to_rect(ring, None);
    }
}

/// The arrow keys a focused control reads for itself this frame: `-1`, `0` or `1`
/// on each axis (`y` down the screen), and whether `Shift` asks the coarse step.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Arrows {
    pub x: i8,
    pub y: i8,
    pub coarse: bool,
}

impl Arrows {
    /// Whether any arrow this control reads was pressed.
    pub fn any(self) -> bool {
        self.x != 0 || self.y != 0
    }
}

/// The arrows on the axes `x` and `y` name, for a control that moves a value with
/// them (a slider, a plane, a tree row's fold) while `resp` holds the focus. They
/// are taken from egui, which otherwise moves the focus to the neighbour that way;
/// the other axis still does. Bare or with `Shift`; any other modifier is not
/// read. Nothing without the focus.
pub fn arrow_keys(ui: &egui::Ui, resp: &egui::Response, x: bool, y: bool) -> Arrows {
    if !resp.has_focus() {
        return Arrows::default();
    }
    ui.memory_mut(|m| {
        m.set_focus_lock_filter(
            resp.id,
            egui::EventFilter {
                horizontal_arrows: x,
                vertical_arrows: y,
                ..Default::default()
            },
        );
    });
    let keys = ui.input(|i| {
        let m = i.modifiers;
        if !(m.is_none() || m.shift_only()) {
            return Arrows::default();
        }
        let step = |less: egui::Key, more: egui::Key| {
            i8::from(i.key_pressed(more)) - i8::from(i.key_pressed(less))
        };
        Arrows {
            x: if x {
                step(egui::Key::ArrowLeft, egui::Key::ArrowRight)
            } else {
                0
            },
            y: if y {
                step(egui::Key::ArrowUp, egui::Key::ArrowDown)
            } else {
                0
            },
            coarse: m.shift,
        }
    });
    // An arrow read here is not also egui's: a focus that arrived this frame
    // carries no filter yet, and egui would move it on at the frame's end.
    if keys.any() {
        ui.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
    }
    keys
}

/// Where the primary button is pressing, clicking or dragging `resp`, for a control
/// whose press is a value (a slider, a colour plane). A right-click, including the
/// one `Shift+F10` makes at the control's middle, is its menu and moves nothing.
pub fn primary_press_pos(ui: &egui::Ui, resp: &egui::Response) -> Option<egui::Pos2> {
    let primary = resp.clicked()
        || resp.dragged_by(egui::PointerButton::Primary)
        || resp.drag_stopped_by(egui::PointerButton::Primary)
        || resp.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_down());
    primary.then(|| resp.interact_pointer_pos()).flatten()
}

/// Whether the focused control `resp` was asked to rename what it stands for, or
/// to type into the cell it is: `F2` or `Ctrl+R`, the keys rename has everywhere.
pub fn rename_key(ui: &egui::Ui, resp: &egui::Response) -> bool {
    resp.has_focus()
        && ui.input(|i| {
            i.modifiers.is_none() && i.key_pressed(egui::Key::F2)
                || i.modifiers.command_only() && i.key_pressed(egui::Key::R)
        })
}

/// Whether the focused control `resp` was asked for the list behind it (a split
/// button's choices, a tool group's members): `Alt+↓`, as a dropdown opens.
pub fn list_key(ui: &egui::Ui, resp: &egui::Response) -> bool {
    resp.has_focus()
        && ui.input(|i| {
            i.modifiers.alt && !i.modifiers.command && i.key_pressed(egui::Key::ArrowDown)
        })
}

/// `Shift+F10` on a focused control is a right-click on it, as on every desktop:
/// rewritten in the raw input (`App::raw_input_hook`) as a secondary press and
/// release at the middle of the control's visible part, so every right-click menu
/// opens from the keys. The pointer stays there until the mouse moves; the ring
/// stays up. A control scrolled out of view, or under another surface, is left.
pub fn menu_key_as_right_click(ctx: &egui::Context, raw: &mut egui::RawInput) {
    let Some(at) = raw.events.iter().position(|e| {
        matches!(e, egui::Event::Key {
            key: egui::Key::F10,
            pressed: true,
            modifiers,
            ..
        } if modifiers.shift_only())
    }) else {
        return;
    };
    let Some(id) = ctx.memory(|m| m.focused()) else {
        return;
    };
    // A text entry keeps its keys; it has no menu of its own here.
    if egui::TextEdit::load_state(ctx, id).is_some() {
        return;
    }
    let Some(w) = widget_rect(ctx, id) else {
        return;
    };
    let pos = w.interact_rect.center();
    // The press goes to whatever is on top there, which must be the control.
    let on_top = match ctx.layer_id_at(pos) {
        Some(top) => top == w.layer_id,
        // No area there: the panels' own ground.
        None => w.layer_id.order == egui::Order::Background,
    };
    if !w.interact_rect.is_positive() || !on_top {
        return;
    }
    let press = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Secondary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    raw.events.splice(
        at..=at,
        [egui::Event::PointerMoved(pos), press(true), press(false)],
    );
    ctx.data_mut(|d| d.insert_temp(keyed_press_id(), true));
}

/// Set for the frame [`menu_key_as_right_click`] made a press, which
/// [`KeyboardFocus::begin`] does not count as the pointer's.
fn keyed_press_id() -> egui::Id {
    egui::Id::unique("focus-keyed-press")
}

/// This frame's `Tab` going down: `Some(true)` with `Shift`, `Some(false)` alone,
/// `None` without one or with another modifier.
fn tab_pressed(events: &[egui::Event]) -> Option<bool> {
    events.iter().find_map(|e| match e {
        egui::Event::Key {
            key: egui::Key::Tab,
            pressed: true,
            modifiers,
            ..
        } if !modifiers.any() => Some(false),
        egui::Event::Key {
            key: egui::Key::Tab,
            pressed: true,
            modifiers,
            ..
        } if modifiers.shift_only() => Some(true),
        _ => None,
    })
}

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

/// Between one labelled section and the next inside a popover: [`CARD_ROW_GAP`],
/// the pitch the inspector stacks every row at. `popup_rule`'s 5 above plus 4
/// below plus its hairline comes to the same.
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
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = CARD_COL_GAP;
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().interact_size.y = CONTROL_H;
            let out = controls(ui);
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                let words = egui::RichText::new(name)
                    .size(SWITCH_ROW_LABEL_PT)
                    .color(ink);
                ui.add(egui::Label::new(words).truncate());
            });
            out
        })
        .inner
    })
    .inner
}

/// Between an [`action_button`]'s glyph and its word.
const ACTION_GAP: f32 = GLYPH_TEXT_GAP;
/// An [`action_button`]'s leading glyph.
const ACTION_GLYPH_PT: f32 = CONTROL_GLYPH_PT;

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

/// Whether `resp`'s primary click this pass is the second of a double-click:
/// within egui's `max_double_click_delay` and `max_click_dist` of the click
/// before it, and not itself after a double.
///
/// Not `Response::double_clicked`: egui measures distance from the last click
/// only, so a click on one layer then a fast double-click on another counts 3.
/// Here the chain restarts wherever the pointer moved too far, and a third click on
/// one spot is single. The record is one per context; a click no reader asks of
/// does not enter the chain.
pub fn double_clicked(ui: &egui::Ui, resp: &egui::Response) -> bool {
    #[derive(Clone, Copy)]
    struct Last {
        time: f64,
        pos: egui::Pos2,
        double: bool,
        pass: u64,
    }
    if !resp.clicked_by(egui::PointerButton::Primary) {
        return false;
    }
    let Some(pos) = resp.interact_pointer_pos() else {
        return false;
    };
    let ctx = ui.ctx();
    // One accessor at a time — two nested take the context's lock twice.
    let pass = ctx.cumulative_pass_nr();
    let now = ctx.input(|i| i.time);
    let (delay, dist) = ctx.options(|o| {
        (
            o.input_options.max_double_click_delay,
            o.input_options.max_click_dist,
        )
    });
    let id = egui::Id::unique("mastik-double-click");
    let last: Option<Last> = ctx.data(|d| d.get_temp(id));
    if let Some(l) = last
        && l.pass == pass
        && l.pos == pos
    {
        return l.double;
    }
    let double =
        last.is_some_and(|l| !l.double && now - l.time < delay && l.pos.distance(pos) < dist);
    ctx.data_mut(|d| {
        d.insert_temp(
            id,
            Last {
                time: now,
                pos,
                double,
                pass,
            },
        )
    });
    double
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

/// The hairline round a [`segmented`] track, and the width the cells give up to it
/// on every side; subtracted in one place and painted in another.
const SEGMENT_BORDER: f32 = 1.0;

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
#[allow(clippy::too_many_arguments)]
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
#[allow(clippy::too_many_arguments)]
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
#[allow(clippy::too_many_arguments)]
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
#[allow(clippy::too_many_arguments)]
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
    for i in 0..n {
        let rect = cell(i);
        let live = enabled(i);
        // A disabled cell senses hover only: `Sense::click()` is `FOCUSABLE`, a tab
        // stop that would swallow Return and Space.
        let resp = ui.interact(
            rect,
            ui.scope_id()
                .with(("seg", i, n, track.min.x as i32, track.min.y as i32)),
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
                let resp = resp.on_hover_text(m.tip);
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
fn segment_ground(painter: &egui::Painter, rect: egui::Rect, on: bool, hovered: bool) {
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
        theme::icon_font(15.0),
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

// --- the readout and the preview tile -----------------------------------------

/// A readout's height: two lines at [`SMALL_PT`] and their leading. Fixed, so a
/// card or popover does not move as the sentence changes.
pub const READOUT_H: f32 = 34.0;

/// A picture's readout: `sentence` at [`SMALL_PT`] in `full` × `h`, as many
/// 17-point lines as `h` holds, cut with an ellipsis and whole in the tooltip.
/// Every drawn picture says what it shows in this line under it.
pub fn readout_line(ui: &mut egui::Ui, full: f32, h: f32, sentence: &str) {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(full, h), egui::Sense::hover());
    let mut job = egui::text::LayoutJob::simple(
        sentence.to_owned(),
        egui::FontId::proportional(SMALL_PT),
        theme::text::dim(),
        full,
    );
    job.wrap.max_rows = (h / 17.0).floor().max(1.0) as usize;
    let galley = ui.painter().layout_job(job);
    let cut = galley.elided;
    ui.painter()
        .galley(rect.left_top(), galley, theme::text::dim());
    if cut {
        resp.on_hover_text(sentence);
    }
}

/// A rendered picture uploaded for a [`preview_tile`], with the key it was drawn
/// for and its size in points.
#[derive(Clone)]
pub struct TileImage {
    pub key: u64,
    pub texture: egui::TextureHandle,
    pub size: egui::Vec2,
}

/// The texture cached under `id` when it was drawn for `key`, else `draw`'s
/// straight-alpha RGBA8 `(rgba, w, h)` uploaded and cached at `w`×`h` device
/// pixels. `draw` runs only when `key` changes, so a popover redraws its picture
/// once per changed value, never per frame.
pub fn tile_image(
    ctx: &egui::Context,
    id: egui::Id,
    key: u64,
    draw: impl FnOnce() -> (Vec<u8>, u32, u32),
) -> TileImage {
    let held = ctx.data(|d| d.get_temp::<TileImage>(id));
    if let Some(t) = held.filter(|t| t.key == key) {
        return t;
    }
    let (rgba, w, h) = draw();
    let ppp = ctx.pixels_per_point();
    let image = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
    let texture = ctx.load_texture("preview-tile", image, egui::TextureOptions::LINEAR);
    let t = TileImage {
        key,
        texture,
        size: egui::vec2(w as f32, h as f32) / ppp,
    };
    ctx.data_mut(|d| d.insert_temp(id, t.clone()));
    t
}

/// A popover's live picture: the [`flow_well`]'s ground and hairline at a fixed
/// `size`, `image` centred in it at its own size (clipped to the tile), sensing
/// `sense`. What the tile shows is drawn by the renderer into a [`TileImage`];
/// handles and corner overlays are painted over it by the caller, which senses
/// them after the tile: egui gives the pointer to the widget added last.
pub fn preview_tile(
    ui: &mut egui::Ui,
    size: egui::Vec2,
    image: Option<&TileImage>,
    sense: egui::Sense,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    let painter = ui.painter_at(rect);
    let r5 = egui::CornerRadius::same(BUTTON_R);
    painter.rect_filled(rect, r5, color::field());
    if let Some(t) = image {
        let at = egui::Rect::from_center_size(rect.center(), t.size);
        // The part inside the tile; one filling it is rounded as the tile is,
        // since the clip alone is square and would run past the rounded hairline.
        let shown = at.intersect(rect);
        let round = match (shown.min - rect.min).length() + (rect.max - shown.max).length() < 0.5 {
            true => r5,
            false => egui::CornerRadius::ZERO,
        };
        if shown.is_positive() {
            let uv = egui::Rect::from_min_max(
                ((shown.min - at.min) / at.size()).to_pos2(),
                ((shown.max - at.min) / at.size()).to_pos2(),
            );
            painter.add(
                egui::epaint::RectShape::filled(shown, round, egui::Color32::WHITE)
                    .with_texture(t.texture.id(), uv),
            );
        }
    }
    painter.rect_stroke(
        rect,
        r5,
        egui::Stroke::new(1.0, color::field_border()),
        egui::StrokeKind::Inside,
    );
    resp
}

/// A small faint label in a [`preview_tile`]'s corner (a scale, *Drawn: Card,
/// 1 of 3*), `TILE_INSET` in from the corner `align` names, cut with an
/// ellipsis where it would run past the tile.
pub fn tile_corner_label(
    painter: &egui::Painter,
    tile: egui::Rect,
    align: egui::Align2,
    text: &str,
) {
    let max_w = tile.shrink(TILE_INSET).width();
    tile_corner_label_ink(painter, tile, align, text, theme::text::faint(), max_w);
}

/// [`tile_corner_label`] in `ink`, cut with an ellipsis past `max_w`, so two
/// corners sharing an edge can each keep to their half; returns where it was
/// drawn. A prototype action's tile lights the name of where it goes in the
/// accent, as the screen shown is lit.
pub fn tile_corner_label_ink(
    painter: &egui::Painter,
    tile: egui::Rect,
    align: egui::Align2,
    text: &str,
    ink: egui::Color32,
    max_w: f32,
) -> egui::Rect {
    let inner = tile.shrink(TILE_INSET);
    let font = egui::FontId::proportional(SMALL_PT);
    let (galley, _) = cut_line(painter, text, font, ink, max_w);
    let rect = align.anchor_size(align.pos_in_rect(&inner), galley.size());
    painter.galley(rect.min, galley, ink);
    rect
}

/// How far a [`preview_tile`]'s corner overlays sit in from its edge.
pub const TILE_INSET: f32 = 6.0;

// --- the flow well -----------------------------------------------------------

/// How one of a [`flow_well`]'s nine dots is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WellDot {
    /// Not where the children sit: a small dot in the faint ink.
    #[default]
    Off,
    /// Where they sit along one axis, while the selection disagrees on the other.
    Half,
    /// Where the children sit.
    Lit,
    /// No dot: a place the picture does not offer (an overlay has no middle
    /// row's sides). Drawn as nothing and takes no pointer.
    Hidden,
}

/// A strip of a [`flow_well`] that scrubs a number — a padding side, a gap.
pub struct WellBand {
    /// What is painted, in the well's own space from its top-left.
    pub shown: egui::Rect,
    /// What the pointer takes, at least [`WELL_BAND_GRAB`] across.
    pub hit: egui::Rect,
    /// Tinted at rest (the padding's edge); a gap is drawn only under the pointer.
    pub tinted: bool,
    /// Scrubbed up and down rather than across.
    pub vertical: bool,
    pub tip: String,
    /// False while the number is bound: tipped, not dragged.
    pub live: bool,
    /// The band's identity across frames: what it is (a padding side, an item
    /// gap, a line gap) and its place among those. Not its index in the list,
    /// which shifts while a drag changes how many lines the stand-ins wrap to.
    pub key: (u8, usize),
}

/// The least a [`WellBand`]'s hit strip is across, so a zero padding can still be
/// taken: [`DRAG_EDGE_GRAB`], the app's grab for any edge.
pub const WELL_BAND_GRAB: f32 = DRAG_EDGE_GRAB;

/// A [`flow_well`]'s dot cell, which places the outer dots in from the grid's
/// edge; the dot is centred in it.
const WELL_DOT_CELL: f32 = 18.0;

/// What a [`flow_well`]'s dot takes of the pointer, centred on it: wider than its
/// cell, so a dot is easy to hit over a thin band or a child.
const WELL_DOT_HIT: f32 = 26.0;

/// A container drawn as a picture that is its own control (the Container card's
/// flex alignment): the inset diagram's ground and hairline, the padding as a
/// tinted edge, the children as boxes, and nine dots over them.
pub struct FlowWell<'a> {
    pub size: egui::Vec2,
    /// The children's boxes, in the well's space — a picture of the model, not
    /// the container's own children.
    pub kids: &'a [egui::Rect],
    /// Outlines drawn dashed under the boxes, in the well's space: a grid cell the
    /// box sits in.
    pub ghosts: &'a [egui::Rect],
    /// The selection disagrees: what is drawn is its first container, faded.
    pub faded: bool,
    /// Screen order, left to right and top to bottom.
    pub dots: [WellDot; 9],
    pub dot_tips: &'a [String; 9],
    /// How far in from the well's edge the dots' 3 × 3 grid starts; from the
    /// `screen`'s edge when there is one.
    pub dot_inset: f32,
    /// A stand-in screen, in the well's space, painted on the ground under the
    /// boxes, with the dots on it rather than on the whole well: where an
    /// overlay shows over a screen.
    pub screen: Option<egui::Rect>,
    pub bands: &'a [WellBand],
    /// The override mark of what the dots set: its dot at the well's top right, its
    /// reset on the well's right-click menu.
    pub mark: Option<FieldMark<'a>>,
    /// The well's own tooltip, where no dot or band is under the pointer.
    pub tip: &'a str,
}

/// What a [`flow_well`] was asked this frame.
pub struct FlowWellOut {
    /// The well itself: one focus stop, read for the arrows.
    pub resp: egui::Response,
    pub picked: Option<usize>,
    /// Each [`WellBand`]'s response, in order.
    pub bands: Vec<egui::Response>,
    /// The mark's reset was asked for.
    pub reset: bool,
}

/// What a picture well's marks fade to while the selection disagrees and the
/// well draws its first subject.
pub const WELL_FADE: f32 = 0.35;

/// A picture well's ground: [`color::field()`] under its hairline, at
/// [`BUTTON_R`], painted as the two shapes on one rect that `control_audit`'s
/// exemption for pictures keys on.
pub fn well_ground(painter: &egui::Painter, rect: egui::Rect) {
    let r5 = egui::CornerRadius::same(BUTTON_R);
    painter.rect_filled(rect, r5, color::field());
    painter.rect_stroke(
        rect,
        r5,
        egui::Stroke::new(1.0, color::field_border()),
        egui::StrokeKind::Inside,
    );
}

/// A stand-in of a screen in a picture: the faint text wash under a hairline at
/// [`BUTTON_R`], with a status bar's stroke across its top; lit, the accent's
/// wash and edge. `fade` multiplies it, for a part a picture does not light.
/// Never the document's own frame: a picture draws the idea.
pub fn paint_stand_in(painter: &egui::Painter, r: egui::Rect, lit: bool, fade: f32) {
    let r5 = egui::CornerRadius::same(BUTTON_R);
    let (fill, edge) = match lit {
        true => (color::accent().gamma_multiply(0.14), color::accent_300()),
        false => (theme::color::text_a(14), theme::color::text_a(64)),
    };
    painter.rect_filled(r, r5, fill.gamma_multiply(fade));
    painter.rect_stroke(
        r,
        r5,
        egui::Stroke::new(1.0, edge.gamma_multiply(fade)),
        egui::StrokeKind::Inside,
    );
    let y = r.top() + 5.0;
    let bar = egui::Rect::from_min_max(
        egui::pos2(r.left() + r.width() * 0.32, y - 1.0),
        egui::pos2(r.right() - r.width() * 0.32, y + 1.0),
    );
    painter.rect_filled(bar, 1.0, theme::color::text_a(46).gamma_multiply(fade));
}

/// A picture well's override mark: its dot at the well's top right, its tip
/// under the well's own, and its reset on the well's right-click menu. Answers
/// the well's response, tipped, and whether the reset was asked for.
fn well_mark(
    painter: &egui::Painter,
    rect: egui::Rect,
    resp: egui::Response,
    tip: &str,
    mark: Option<&FieldMark<'_>>,
) -> (egui::Response, bool) {
    match mark {
        Some(m) => {
            override_dot(painter, rect.right_top() + egui::vec2(-5.0, 5.0));
            let resp = resp.on_hover_text(format!("{tip}\n{}", m.tip));
            let reset = mark_menu(&resp);
            (resp, reset)
        }
        None => (resp.on_hover_text(tip), false),
    }
}

/// Paint and sense a [`FlowWell`].
///
/// One focus stop: the dots and bands sense clicks and drags without being tab
/// stops, so the well is Tabbed past as one control. A dot over a band wins.
pub fn flow_well(ui: &mut egui::Ui, w: FlowWell<'_>) -> FlowWellOut {
    let (rect, resp) = ui.allocate_exact_size(w.size, egui::Sense::click());
    let painter = ui.painter_at(rect);
    well_ground(&painter, rect);
    let at = |r: egui::Rect| r.translate(rect.min.to_vec2());
    let fade = if w.faded { WELL_FADE } else { 1.0 };
    if let Some(s) = w.screen {
        paint_stand_in(&painter, at(s), false, fade);
    }

    // The dots' centres and the rects they take, known before anything under them
    // senses: egui hovers a drag target and a click target apart, so a band under a
    // dot would otherwise show its cursor over the dot.
    let grid = w.screen.map_or(rect, at).shrink(w.dot_inset);
    let dot_mids: [egui::Pos2; 9] = std::array::from_fn(|i| {
        let slot = |lo: f32, len: f32, k: usize| {
            lo + WELL_DOT_CELL / 2.0 + (len - WELL_DOT_CELL) * k as f32 / 2.0
        };
        egui::pos2(
            slot(grid.left(), grid.width(), i % 3),
            slot(grid.top(), grid.height(), i / 3),
        )
    });
    let dot_hit =
        |i: usize| egui::Rect::from_center_size(dot_mids[i], egui::Vec2::splat(WELL_DOT_HIT));
    let pointer = ui.input(|i| i.pointer.hover_pos());
    let on_dot = pointer
        .is_some_and(|p| (0..9).any(|i| w.dots[i] != WellDot::Hidden && dot_hit(i).contains(p)));

    let mut bands = Vec::with_capacity(w.bands.len());
    for band in w.bands {
        let id = resp.id.with(("band", band.key));
        // Over a dot the band stands aside, unless it is the one being dragged.
        let held = ui.ctx().is_being_dragged(id);
        let sense = if band.live && (held || !on_dot) {
            egui::Sense::DRAG
        } else {
            egui::Sense::hover()
        };
        let b = ui.interact(at(band.hit), id, sense);
        let hot = band.live && (held || b.hovered() && !on_dot);
        let wash = match (band.tinted, hot) {
            (_, true) => Some(color::accent_a(56)),
            (true, false) => Some(color::accent_a(23)),
            (false, false) => None,
        };
        if let Some(wash) = wash {
            painter.rect_filled(at(band.shown), 0.0, wash);
        }
        if hot {
            ui.ctx().set_cursor_icon(if band.vertical {
                egui::CursorIcon::ResizeVertical
            } else {
                egui::CursorIcon::ResizeHorizontal
            });
        }
        bands.push(match on_dot {
            true => b,
            false => b.on_hover_text(&band.tip),
        });
    }

    for ghost in w.ghosts {
        dashed_rect(
            &painter,
            at(*ghost),
            egui::Stroke::new(1.0, map_ghost_ink().gamma_multiply(fade)),
        );
    }
    // The boxes are a picture: they sense nothing.
    for kid in w.kids {
        let r = at(*kid);
        painter.rect_filled(r, 3.0, color::accent().gamma_multiply(0.14 * fade));
        painter.rect_stroke(
            r,
            3.0,
            egui::Stroke::new(1.0, color::accent().gamma_multiply(0.7 * fade)),
            egui::StrokeKind::Inside,
        );
    }

    // Radii: an unlit dot small, so the picture reads first; lit, larger, the
    // accent saying the rest. The hit square is the same for both.
    const DOT_R: f32 = 3.0;
    const LIT_R: f32 = 5.0;
    let mut picked = None;
    for (i, state) in w.dots.iter().enumerate() {
        if *state == WellDot::Hidden {
            continue;
        }
        let mid = dot_mids[i];
        let d = ui.interact(dot_hit(i), resp.id.with(("dot", i)), egui::Sense::CLICK);
        if d.hovered() {
            let ground = egui::Rect::from_center_size(mid, egui::Vec2::splat(WELL_DOT_CELL + 2.0));
            segment_ground(&painter, ground, false, true);
        }
        match state {
            WellDot::Lit => {
                painter.circle_filled(mid, LIT_R + 2.0, color::field());
                painter.circle_filled(mid, LIT_R, color::accent_300());
            }
            WellDot::Half => {
                painter.circle_filled(mid, DOT_R, color::accent_300().gamma_multiply(0.6));
            }
            WellDot::Off => {
                let ink = if d.hovered() {
                    theme::text::muted()
                } else {
                    theme::color::text_a(87)
                };
                painter.circle_filled(mid, DOT_R, ink);
            }
            WellDot::Hidden => {}
        }
        if d.on_hover_text(&w.dot_tips[i]).clicked() {
            picked = Some(i);
        }
    }
    // A click anywhere on it, a dot's included, leaves the arrows with the well.
    if resp.clicked() || picked.is_some() {
        resp.request_focus();
    }

    let (resp, reset) = well_mark(&painter, rect, resp, w.tip, w.mark.as_ref());
    FlowWellOut {
        resp,
        picked,
        bands,
        reset,
    }
}

/// One child in a [`parent_well`], in the well's space.
#[derive(Clone, Debug, PartialEq)]
pub struct WellKid {
    pub rect: egui::Rect,
    /// In the accent; else a sibling, in grey.
    pub lit: bool,
    /// The part of `rect` the child grew into past its base size, hatched.
    pub grown: Option<egui::Rect>,
    /// Shrunk below its base size: drawn in the warning ink.
    pub squeezed: bool,
}

/// The fill, hairline and label ink of a child drawn in a picture of its parent
/// ([`track_map`], [`parent_well`]): the selection in the accent, a sibling grey.
fn kid_inks(lit: bool, fade: f32) -> (egui::Color32, egui::Color32, egui::Color32) {
    match lit {
        true => (
            color::accent().gamma_multiply(0.22 * fade),
            color::accent().gamma_multiply(0.75 * fade),
            color::text().gamma_multiply(fade),
        ),
        false => (
            theme::color::text_a(23).gamma_multiply(fade),
            theme::color::text_a(64).gamma_multiply(fade),
            theme::text::faint().gamma_multiply(fade),
        ),
    }
}

/// Diagonal hatching across `r`, 4 points apart, clipped to it within
/// `painter`'s own clip, so a child overflowing its well hatches only inside it.
fn hatch(painter: &egui::Painter, r: egui::Rect, ink: egui::Color32) {
    let p = painter.with_clip_rect(r);
    let stroke = egui::Stroke::new(1.0, ink);
    let mut x = r.left() - r.height();
    while x < r.right() {
        p.line_segment(
            [
                egui::pos2(x, r.bottom()),
                egui::pos2(x + r.height(), r.top()),
            ],
            stroke,
        );
        x += 4.0;
    }
}

/// The Item card's read-only picture of a flex item's parent: [`flow_well`]'s
/// ground and hairline, the caller's boxes standing for the parent's in-flow
/// children, the selection lit. A child's growth past its base size is hatched, and a
/// child shrunk below it is drawn in the warning ink.
///
/// Senses hover only, for `tip`; the children sense nothing.
pub fn parent_well(
    ui: &mut egui::Ui,
    size: egui::Vec2,
    kids: &[WellKid],
    faded: bool,
    tip: &str,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::hover());
    let painter = ui.painter_at(rect);
    well_ground(&painter, rect);
    let fade = if faded { WELL_FADE } else { 1.0 };
    for kid in kids {
        let r = kid.rect.translate(rect.min.to_vec2());
        // A squeezed child keeps the warning fill, and a lit one keeps the
        // accent hairline over it, so a squeezed selection still reads as selected.
        let (fill, edge, _) = kid_inks(kid.lit, fade);
        let (fill, edge) = match (kid.squeezed, kid.lit) {
            (false, _) => (fill, edge),
            (true, true) => (color::warn().gamma_multiply(0.22 * fade), edge),
            (true, false) => (
                color::warn().gamma_multiply(0.22 * fade),
                color::warn().gamma_multiply(0.85 * fade),
            ),
        };
        painter.rect_filled(r, 3.0, fill);
        if let Some(g) = kid.grown {
            let g = g.translate(rect.min.to_vec2()).intersect(r);
            if g.is_positive() {
                hatch(&painter, g, edge.gamma_multiply(0.55));
                // The line between base and growth: the grown part's one edge
                // inside the child, whichever end of the flow it grew at.
                let line = if g.left() > r.left() + 0.5 {
                    [g.left_top(), g.left_bottom()]
                } else if g.right() < r.right() - 0.5 {
                    [g.right_top(), g.right_bottom()]
                } else if g.top() > r.top() + 0.5 {
                    [g.left_top(), g.right_top()]
                } else {
                    [g.left_bottom(), g.right_bottom()]
                };
                painter.line_segment(line, egui::Stroke::new(1.0, edge));
            }
        }
        painter.rect_stroke(
            r,
            3.0,
            egui::Stroke::new(1.0, edge),
            egui::StrokeKind::Inside,
        );
    }
    resp.on_hover_text(tip)
}

// --- the track map -----------------------------------------------------------

/// The ink of a grid cell's dashed outline, in a [`flow_well`] or a [`track_map`].
fn map_ghost_ink() -> egui::Color32 {
    theme::color::text_a(41)
}

/// One track of a [`track_map`], along its axis in the grid's space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MapTrack {
    pub start: f32,
    pub end: f32,
    /// Made for children past the template, or one a drag may make: fainter.
    pub implicit: bool,
}

/// A size on a [`track_map`]'s edge, over the tracks it makes.
#[derive(Clone, Debug, PartialEq)]
pub struct MapChip {
    /// The tracks it sits over, on its axis.
    pub tracks: std::ops::Range<usize>,
    pub word: String,
    pub tip: String,
    /// An `fr` share, tinted: it takes part of what is left.
    pub share: bool,
    /// Not in the template (an implicit track, or none at all): faint.
    pub faint: bool,
    /// The track whose fields are open under the map.
    pub lit: bool,
    /// Clicked and dragged; else only tipped.
    pub live: bool,
    /// The tip of the edge between it and the next chip, which is then a handle:
    /// dragged, it moves the line between their tracks ([`TrackMapOut::column_edges`]).
    pub edge: Option<String>,
}

/// A named area on a [`track_map`], in the grid's space.
pub struct MapArea {
    pub rect: egui::Rect,
    pub name: String,
}

/// A child on a [`track_map`], in the grid's space.
pub struct MapKid {
    pub rect: egui::Rect,
    pub label: String,
    /// In the accent; else a sibling, in grey.
    pub lit: bool,
    /// Placed by the grid rather than by its lines: a dashed outline.
    pub auto_placed: bool,
}

/// A grid drawn from its tracks, every track's size a chip on its edge (the
/// Container card's map, and the Item card's picture of the parent): the
/// [`flow_well`]'s ground and hairline around the chips and the grid alike, so
/// everything in it reads as one picture.
pub struct TrackMap<'a> {
    pub size: egui::Vec2,
    /// The row chips' strip across and the column chips' strip down.
    pub edge: egui::Vec2,
    pub columns: &'a [MapTrack],
    pub rows: &'a [MapTrack],
    pub column_chips: &'a [MapChip],
    pub row_chips: &'a [MapChip],
    pub areas: &'a [MapArea],
    /// The areas washed in the accent, being painted; else outlined.
    pub painting: bool,
    pub kids: &'a [MapKid],
    /// The selection disagrees: what is drawn is its first grid, faded.
    pub faded: bool,
    /// The grid senses drags: painting an area, placing an item.
    pub drags: bool,
    pub tip: &'a str,
    /// The override mark of what the map shows: its dot at the map's top right,
    /// its reset on the grid's right-click menu.
    pub mark: Option<FieldMark<'a>>,
}

/// What a [`track_map`] was asked this frame.
pub struct TrackMapOut {
    /// The grid's own response.
    pub resp: egui::Response,
    /// The grid on screen; the tracks are laid from its top-left.
    pub grid: egui::Rect,
    pub column_chips: Vec<egui::Response>,
    pub row_chips: Vec<egui::Response>,
    /// The handle after each column chip with an [`MapChip::edge`], one slot per
    /// chip; `row_edges` the same for the rows.
    pub column_edges: Vec<Option<egui::Response>>,
    pub row_edges: Vec<Option<egui::Response>>,
    /// The mark's reset was asked for.
    pub reset: bool,
}

/// The inset of a [`track_map`]'s chips and grid from its edge and from each
/// other.
pub const MAP_INSET: f32 = 3.0;

/// The width of the handle on the edge between two [`track_map`] chips: the gap
/// between them and a little of each, so it can be found without covering the
/// chips' click.
const MAP_EDGE_HIT: f32 = 7.0;

/// Paint and sense a [`TrackMap`]. The chips are click and drag targets, the gap
/// after a chip with an [`MapChip::edge`] a drag handle, and the grid a drag
/// target while [`TrackMap::drags`]; the cells, areas and children are a picture.
pub fn track_map(ui: &mut egui::Ui, m: TrackMap<'_>) -> TrackMapOut {
    // Keyed by its place among the widgets, not on screen, so a scroll mid-drag
    // keeps every chip's and edge's id and egui's drag with it.
    let (rect, at) = ui.allocate_exact_size(m.size, egui::Sense::hover());
    let painter = ui.painter_at(rect);
    well_ground(&painter, rect);
    let fade = if m.faded { WELL_FADE } else { 1.0 };
    let grid = egui::Rect::from_min_max(rect.min + m.edge, rect.max - egui::Vec2::splat(MAP_INSET));
    let along = |t: &[MapTrack], r: &std::ops::Range<usize>| -> Option<(f32, f32)> {
        let first = t.get(r.start)?;
        let last = t.get(r.end.checked_sub(1)?)?;
        Some((first.start, last.end))
    };
    let resp = ui.interact(
        grid,
        at.id.with("track-map"),
        if m.drags {
            egui::Sense::click_and_drag()
        } else {
            egui::Sense::hover()
        },
    );

    // --- the cells, then the areas and the children over them ------------------
    for r in m.rows {
        for c in m.columns {
            let cell = egui::Rect::from_min_max(
                grid.min + egui::vec2(c.start, r.start),
                grid.min + egui::vec2(c.end, r.end),
            );
            let ink = match c.implicit || r.implicit {
                true => map_ghost_ink().gamma_multiply(0.5 * fade),
                false => map_ghost_ink().gamma_multiply(fade),
            };
            dashed_rect(&painter, cell, egui::Stroke::new(1.0, ink));
        }
    }
    let small = egui::FontId::proportional(CAPTION_PT);
    for a in m.areas {
        let r = a.rect.translate(grid.min.to_vec2());
        match m.painting {
            true => {
                painter.rect_filled(r, 3.0, color::accent_a(56).gamma_multiply(fade));
                painter.text(
                    r.left_center() + egui::vec2(6.0, 0.0),
                    egui::Align2::LEFT_CENTER,
                    &a.name,
                    small.clone(),
                    color::text().gamma_multiply(fade),
                );
            }
            false => {
                painter.rect_stroke(
                    r,
                    3.0,
                    egui::Stroke::new(1.0, theme::color::text_a(87).gamma_multiply(fade)),
                    egui::StrokeKind::Inside,
                );
            }
        }
    }
    if !m.painting {
        for kid in m.kids {
            let r = kid.rect.translate(grid.min.to_vec2());
            let (fill, edge, ink) = kid_inks(kid.lit, fade);
            painter.rect_filled(r, 3.0, fill);
            match kid.auto_placed {
                true => dashed_rect(&painter, r, egui::Stroke::new(1.0, edge)),
                false => {
                    painter.rect_stroke(
                        r,
                        3.0,
                        egui::Stroke::new(1.0, edge),
                        egui::StrokeKind::Inside,
                    );
                }
            }
            if r.width() >= 12.0 && r.height() >= 11.0 {
                ui.painter_at(r).text(
                    r.center(),
                    egui::Align2::CENTER_CENTER,
                    &kid.label,
                    small.clone(),
                    ink,
                );
            }
        }
    }

    // --- the chips -------------------------------------------------------------
    let chips = |list: &[MapChip], columns: bool, salt: &str| -> Vec<egui::Response> {
        let tracks = if columns { m.columns } else { m.rows };
        list.iter()
            .enumerate()
            .map(|(i, chip)| {
                let (a, b) = along(tracks, &chip.tracks).unwrap_or((0.0, 0.0));
                let r = match columns {
                    true => egui::Rect::from_min_max(
                        egui::pos2(grid.left() + a, rect.top() + MAP_INSET),
                        egui::pos2(grid.left() + b, grid.top() - MAP_INSET),
                    ),
                    false => egui::Rect::from_min_max(
                        egui::pos2(rect.left() + MAP_INSET, grid.top() + a),
                        egui::pos2(grid.left() - MAP_INSET, grid.top() + b),
                    ),
                };
                let id = resp.id.with((salt, i));
                let sense = match chip.live && !m.faded {
                    true => egui::Sense::click_and_drag(),
                    false => egui::Sense::hover(),
                };
                let c = ui.interact(r, id, sense);
                let hot = chip.live && !m.faded && (c.hovered() || c.dragged());
                let fill = match (hot, chip.share) {
                    (true, _) => color::accent_a(64),
                    (false, true) => color::accent_a(40),
                    (false, false) => theme::color::text_a(23),
                };
                painter.rect_filled(r, 3.0, fill.gamma_multiply(fade));
                if chip.lit {
                    painter.rect_stroke(
                        r,
                        3.0,
                        egui::Stroke::new(1.0, color::accent_300()),
                        egui::StrokeKind::Inside,
                    );
                }
                let ink = if hot {
                    color::text()
                } else if chip.faint {
                    theme::text::faint()
                } else if chip.share {
                    color::accent_300()
                } else {
                    theme::text::dim()
                };
                ui.painter_at(r.shrink(1.0)).text(
                    r.center(),
                    egui::Align2::CENTER_CENTER,
                    &chip.word,
                    small.clone(),
                    ink.gamma_multiply(fade),
                );
                c.on_hover_text(&chip.tip)
            })
            .collect()
    };
    let column_chips = chips(m.column_chips, true, "column-chip");
    let row_chips = chips(m.row_chips, false, "row-chip");

    // --- the edges between two chips that resize --------------------------------
    // Sensed after the chips, so the handle wins the chips' own edges.
    let edges = |list: &[MapChip], resps: &[egui::Response], columns: bool, salt: &str| {
        let tracks = if columns { m.columns } else { m.rows };
        list.iter()
            .enumerate()
            .map(|(i, chip)| {
                let tip = chip.edge.as_ref().filter(|_| chip.live && !m.faded)?;
                let next = list.get(i + 1)?;
                let (_, end) = along(tracks, &chip.tracks)?;
                let (start, _) = along(tracks, &next.tracks)?;
                let mid = (end + start) / 2.0;
                let strip = resps.get(i)?.rect;
                let r = match columns {
                    true => egui::Rect::from_center_size(
                        egui::pos2(grid.left() + mid, strip.center().y),
                        egui::vec2(MAP_EDGE_HIT, strip.height()),
                    ),
                    false => egui::Rect::from_center_size(
                        egui::pos2(strip.center().x, grid.top() + mid),
                        egui::vec2(strip.width(), MAP_EDGE_HIT),
                    ),
                };
                let e = ui.interact(r, resp.id.with((salt, i)), egui::Sense::drag());
                if e.hovered() || e.dragged() {
                    ui.ctx().set_cursor_icon(match columns {
                        true => egui::CursorIcon::ResizeHorizontal,
                        false => egui::CursorIcon::ResizeVertical,
                    });
                    let ink = egui::Stroke::new(1.0, color::accent_300());
                    let line = match columns {
                        true => [
                            egui::pos2(r.center().x, strip.top()),
                            egui::pos2(r.center().x, grid.bottom()),
                        ],
                        false => [
                            egui::pos2(strip.left(), r.center().y),
                            egui::pos2(grid.right(), r.center().y),
                        ],
                    };
                    painter.line_segment(line, ink);
                }
                Some(e.on_hover_text(tip))
            })
            .collect::<Vec<_>>()
    };
    let column_edges = edges(m.column_chips, &column_chips, true, "column-edge");
    let row_edges = edges(m.row_chips, &row_chips, false, "row-edge");
    let (resp, reset) = well_mark(&painter, rect, resp, m.tip, m.mark.as_ref());
    TrackMapOut {
        resp,
        grid,
        column_chips,
        row_chips,
        column_edges,
        row_edges,
        reset,
    }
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
    let r = (x * 100.0).round() / 100.0;
    if r.fract() == 0.0 {
        format!("{r:.0}")
    } else {
        format!("{r}")
    }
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
            theme::color::text_a(12),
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

/// A picture of one stroke setting, drawn by [`stroke_glyph`] in place of its
/// word: the stroke popover's cells and ends dropdowns, and the card's position
/// cells.
#[derive(Clone, Copy, Debug)]
pub enum StrokeGlyph<'a> {
    /// A run across the box in `dashes` (on, off… in any unit: rescaled to the
    /// box, a zero on drawn as a dot; empty is solid), wearing `start` and `end`.
    Line {
        dashes: &'a [f64],
        start: mastik_core::Marker,
        end: mastik_core::Marker,
    },
    /// A thick stub ending in `cap` at a dotted line where the path ends,
    /// pointing right when `at_end`, else left.
    Cap {
        cap: mastik_core::kurbo::Cap,
        at_end: bool,
    },
    /// A corner turned as the join turns it.
    Join(mastik_core::kurbo::Join),
    /// A straight run's silhouette under a width profile; `None` is even.
    Profile(Option<&'a mastik_core::profile::WidthProfile>),
    /// A square outline dotted with a heavy ring inside or around it, or a ring
    /// split where the outline runs through it.
    Align(mastik_core::StrokeAlign),
}

impl StrokeGlyph<'_> {
    /// The box each kind is drawn in inside a [`segmented`] cell or a menu row.
    pub fn size(&self) -> egui::Vec2 {
        match self {
            StrokeGlyph::Line { .. } => egui::vec2(30.0, 8.0),
            StrokeGlyph::Cap { .. } => egui::vec2(18.0, 14.0),
            StrokeGlyph::Join(_) => egui::vec2(24.0, 16.0),
            StrokeGlyph::Profile(_) => egui::vec2(34.0, 16.0),
            StrokeGlyph::Align(_) => egui::vec2(16.0, 16.0),
        }
    }
}

/// Paint `glyph` into `rect` in `ink`, scaled to the box. No part overlaps
/// another, so a translucent ink (the dim and disabled tiers) keeps its tones:
/// one, or two where a cap adds its part in half ink.
pub fn stroke_glyph(
    p: &egui::Painter,
    rect: egui::Rect,
    glyph: StrokeGlyph<'_>,
    ink: egui::Color32,
) {
    match glyph {
        StrokeGlyph::Line { dashes, start, end } => glyph_line(p, rect, dashes, start, end, ink),
        StrokeGlyph::Cap { cap, at_end } => glyph_cap(p, rect, cap, at_end, ink),
        StrokeGlyph::Join(join) => {
            let (sx, sy) = (rect.width() / 24.0, rect.height() / 16.0);
            let at = |x: f32, y: f32| rect.min + egui::vec2(x * sx, y * sy);
            // Heavy and narrow, so a round, a bevelled and a mitred corner differ
            // by more than a pixel at cell size.
            let outline =
                corner_outline(at(6.5, 13.5), at(12.0, 5.5), at(17.5, 13.5), 3.0 * sy, join);
            fan_fill(p, outline, ink);
        }
        StrokeGlyph::Profile(profile) => {
            const STEPS: usize = 24;
            let half = rect.height() * 0.3;
            let sides = |t: f64| profile.map_or((1.0, 1.0), |pr| pr.at(t));
            let x = |t: f64| rect.left() + rect.width() * t as f32;
            // Never a hairline point, so a taper's tip still reads.
            let w = |f: f64| half * (f as f32).max(0.06);
            let mut pts: Vec<egui::Pos2> = (0..=STEPS)
                .map(|i| i as f64 / STEPS as f64)
                .map(|t| egui::pos2(x(t), rect.center().y - w(sides(t).0)))
                .collect();
            pts.extend(
                (0..=STEPS)
                    .rev()
                    .map(|i| i as f64 / STEPS as f64)
                    .map(|t| egui::pos2(x(t), rect.center().y + w(sides(t).1))),
            );
            // Fanned from the widest top point, which sees the whole silhouette.
            let widest = (0..=STEPS)
                .min_by(|a, b| pts[*a].y.total_cmp(&pts[*b].y))
                .unwrap_or(0);
            pts.rotate_left(widest);
            fan_fill(p, pts, ink);
        }
        StrokeGlyph::Align(align) => {
            use mastik_core::StrokeAlign;
            let u = rect.width() / 16.0;
            // The square outline from `EDGE` to `16 - EDGE`, and a band `BAND`
            // thick inside, across or around it.
            const EDGE: f32 = 3.5;
            const BAND: f32 = 3.0;
            let square = |inset: f32| {
                egui::Rect::from_min_max(
                    rect.min + egui::vec2(inset, inset) * u,
                    rect.min + egui::vec2(16.0 - inset, 16.0 - inset) * u,
                )
            };
            match align {
                StrokeAlign::Inside => {
                    ring(p, square(EDGE), BAND * u, ink);
                    dotted_square(p, square(EDGE - 0.5), u, ink);
                }
                StrokeAlign::Outside => {
                    ring(p, square(EDGE - BAND), BAND * u, ink);
                    dotted_square(p, square(EDGE + 0.5), u, ink);
                }
                // Split where the outline runs, so the gap draws it: a line laid
                // over the band would darken a translucent ink.
                StrokeAlign::Center => {
                    let half = (BAND - 1.0) / 2.0;
                    ring(p, square(EDGE - BAND / 2.0), half * u, ink);
                    ring(p, square(EDGE + 0.5), half * u, ink);
                }
            }
        }
    }
}

/// A [`StrokeGlyph::Line`]: the run's weight a quarter of the box's height, the
/// markers seven-eighths of it, as the canvas draws a marker three widths long.
fn glyph_line(
    p: &egui::Painter,
    rect: egui::Rect,
    dashes: &[f64],
    start: mastik_core::Marker,
    end: mastik_core::Marker,
    ink: egui::Color32,
) {
    let w = rect.height() / 4.0;
    let h = w / 2.0;
    let m = rect.height() * 0.875;
    let cy = rect.center().y;
    let a = rect.left() + glyph_marker(p, rect.left(), -1.0, cy, h, m, start, ink);
    let b = rect.right() - glyph_marker(p, rect.right(), 1.0, cy, h, m, end, ink);
    if b <= a {
        return;
    }
    // A run's end that meets an open arrow takes its point, so the two fill flush.
    let point = |x: f32, dir: f32, marker| match marker {
        mastik_core::Marker::OpenArrow => Some(egui::pos2(x + dir * h / OPEN_ARROW_TAN, cy)),
        _ => None,
    };
    let run = |p: &egui::Painter, s: f32, e: f32| {
        let mut pts = vec![egui::pos2(s, cy + h)];
        if (s - a).abs() < 1e-3
            && let Some(q) = point(s, -1.0, start)
        {
            pts.push(q);
        }
        pts.push(egui::pos2(s, cy - h));
        pts.push(egui::pos2(e, cy - h));
        if (e - b).abs() < 1e-3
            && let Some(q) = point(e, 1.0, end)
        {
            pts.push(q);
        }
        pts.push(egui::pos2(e, cy + h));
        fan_fill(p, pts, ink);
    };
    let period: f64 = dashes.iter().sum();
    if dashes.is_empty() || period <= 0.0 {
        return run(p, a, b);
    }
    let dotted = dashes.len() == 2 && dashes[0] <= 0.0;
    // A recognisable repeat at any size: a pair repeats every 4.5 weights, dots
    // every 3, a longer list every 6.5.
    let target = match (dotted, dashes.len()) {
        (true, _) => 3.0,
        (false, 2) => 4.5,
        _ => 6.5,
    } * w;
    let scale = target / period as f32;
    let r = h * 1.25;
    let mut x = a;
    let mut on = true;
    for d in dashes.iter().cycle().take(400) {
        if x >= b {
            break;
        }
        let len = *d as f32 * scale;
        if on && len <= 0.0 {
            if x + r <= b + 0.5 {
                p.circle_filled(egui::pos2(x + r, cy), r, ink);
            }
            x += 2.0 * r;
        } else if on {
            run(p, x, (x + len).min(b));
        }
        x += len;
        on = !on;
    }
}

/// The tangent of half an open arrow's opening: its arms run back `0.85 m` and
/// out `0.5 m`, the canvas's chevron.
const OPEN_ARROW_TAN: f32 = 0.5 / 0.85;

/// Paint `marker` at `tip`, pointing `dir` (±1) along a glyph line at `cy`, and
/// answer how far back from the tip the run stops so the two do not overlap.
#[allow(clippy::too_many_arguments)]
fn glyph_marker(
    p: &egui::Painter,
    tip: f32,
    dir: f32,
    cy: f32,
    h: f32,
    m: f32,
    marker: mastik_core::Marker,
    ink: egui::Color32,
) -> f32 {
    use mastik_core::Marker;
    let at = |back: f32, across: f32| egui::pos2(tip - dir * back, cy + across);
    match marker {
        Marker::None => 0.0,
        Marker::Arrow => {
            p.add(egui::Shape::convex_polygon(
                vec![at(0.0, 0.0), at(m, m * 0.5), at(m, -m * 0.5)],
                ink,
                egui::Stroke::NONE,
            ));
            m
        }
        Marker::OpenArrow => {
            // The miter's point lands on the tip.
            let reach = h * (1.0 + OPEN_ARROW_TAN.powi(2)).sqrt() / OPEN_ARROW_TAN;
            let v = at(reach, 0.0);
            let arm = |s: f32| v + (at(reach + m * 0.85, s * m * 0.5) - at(reach, 0.0));
            let outline =
                corner_outline(arm(1.0), v, arm(-1.0), h, mastik_core::kurbo::Join::Miter);
            let inner = outline[0];
            fan_fill(p, outline, ink);
            // The run reaches the inner corner's x less its taper, where its edge
            // meets the arms.
            (tip - inner.x).abs() + h / OPEN_ARROW_TAN
        }
        Marker::Circle => {
            let r = m * 0.5;
            p.circle_filled(at(r, 0.0), r, ink);
            r + (r * r - h * h).max(0.0).sqrt()
        }
        Marker::Square => {
            let s = m * 0.4;
            p.rect_filled(
                egui::Rect::from_two_pos(at(0.0, -s), at(2.0 * s, s)),
                0.0,
                ink,
            );
            2.0 * s
        }
        Marker::Bar => {
            p.rect_filled(
                egui::Rect::from_two_pos(at(0.0, -m * 0.5), at(2.0 * h, m * 0.5)),
                0.0,
                ink,
            );
            2.0 * h
        }
    }
}

/// A [`StrokeGlyph::Cap`]: a stub half the box tall meeting the path's end a
/// third of the way in from the side it points to, and what the cap adds past
/// that end in half ink. Square is drawn half again longer than it is, so it
/// clearly outruns Round.
fn glyph_cap(
    p: &egui::Painter,
    rect: egui::Rect,
    cap: mastik_core::kurbo::Cap,
    at_end: bool,
    ink: egui::Color32,
) {
    use mastik_core::kurbo::Cap;
    let h = rect.height() / 4.0;
    let cy = rect.center().y;
    let (edge, far, dir) = match at_end {
        true => (rect.left() + rect.width() * 2.0 / 3.0, rect.left(), 1.0),
        false => (rect.left() + rect.width() / 3.0, rect.right(), -1.0),
    };
    p.rect_filled(
        egui::Rect::from_two_pos(egui::pos2(far, cy - h), egui::pos2(edge, cy + h)),
        0.0,
        ink,
    );
    // A second fill beside the stub, never over it, so a translucent ink stays
    // two tones.
    let added = ink.gamma_multiply(0.5);
    match cap {
        Cap::Butt => {}
        Cap::Square => {
            p.rect_filled(
                egui::Rect::from_two_pos(
                    egui::pos2(edge, cy - h),
                    egui::pos2(edge + dir * h * 1.5, cy + h),
                ),
                0.0,
                added,
            );
        }
        Cap::Round => {
            const STEPS: usize = 12;
            let arc = (0..=STEPS).map(|i| {
                let a = std::f32::consts::PI * (i as f32 / STEPS as f32 - 0.5);
                egui::pos2(edge + dir * h * a.cos(), cy + h * a.sin())
            });
            fan_fill(p, arc.collect(), added);
        }
    }
    let u = rect.height() / 14.0;
    dotted_v(p, edge, rect.top() + u, cy - h - u, u, ink);
    dotted_v(p, edge, cy + h + u, rect.bottom() - u, u, ink);
}

/// A square ring `t` thick just inside `outer`, as four fills that never overlap.
fn ring(p: &egui::Painter, outer: egui::Rect, t: f32, ink: egui::Color32) {
    let (l, r, top, b) = (outer.left(), outer.right(), outer.top(), outer.bottom());
    let fill = |x0: f32, y0: f32, x1: f32, y1: f32| {
        p.rect_filled(
            egui::Rect::from_min_max(egui::pos2(x0, y0), egui::pos2(x1, y1)),
            0.0,
            ink,
        );
    };
    fill(l, top, r, top + t);
    fill(l, b - t, r, b);
    fill(l, top + t, l + t, b - t);
    fill(r - t, top + t, r, b - t);
}

/// `rect`'s outline dotted, dashes `1.5 u` on and off. Each side stops short of
/// the corner it runs into, which the next side's first dash owns, so no two
/// dashes overlap.
fn dotted_square(p: &egui::Painter, rect: egui::Rect, u: f32, ink: egui::Color32) {
    let stroke = egui::Stroke::new(u.max(0.75), ink);
    for (a, b) in [
        (rect.left_top(), rect.right_top()),
        (rect.right_top(), rect.right_bottom()),
        (rect.right_bottom(), rect.left_bottom()),
        (rect.left_bottom(), rect.left_top()),
    ] {
        let dir = (b - a).normalized();
        // Short of the corner by the next side's half-width.
        let end = (b - a).length() - stroke.width / 2.0;
        let mut t = 0.0;
        while t < end {
            p.line_segment([a + dir * t, a + dir * (t + 1.5 * u).min(end)], stroke);
            t += 3.0 * u;
        }
    }
}

/// A dotted hairline down `x` from `y0` to `y1`, dashes `1.5 u` on and off.
fn dotted_v(p: &egui::Painter, x: f32, y0: f32, y1: f32, u: f32, ink: egui::Color32) {
    let stroke = egui::Stroke::new(u.max(0.75), ink);
    let mut y = y0;
    while y < y1 {
        p.line_segment(
            [egui::pos2(x, y), egui::pos2(x, (y + 1.5 * u).min(y1))],
            stroke,
        );
        y += 3.0 * u;
    }
}

/// The outline of a thick polyline `a → v → c`, `h` either side, turned at `v`
/// as `join` turns it, starting at the inner corner: every other point is seen
/// from there, which is what [`fan_fill`] needs.
fn corner_outline(
    a: egui::Pos2,
    v: egui::Pos2,
    c: egui::Pos2,
    h: f32,
    join: mastik_core::kurbo::Join,
) -> Vec<egui::Pos2> {
    use mastik_core::kurbo::Join;
    let d1 = (v - a).normalized();
    let d2 = (c - v).normalized();
    let (n1, n2) = (egui::vec2(-d1.y, d1.x), egui::vec2(-d2.y, d2.x));
    let turn = d1.x * d2.y - d1.y * d2.x;
    let out = if turn > 0.0 { -1.0 } else { 1.0 };
    let bisect = (n1 + n2).normalized();
    let miter = bisect * h / bisect.dot(n1).max(0.05);
    let (o1, o2) = (v + n1 * h * out, v + n2 * h * out);
    let mut pts = vec![v - miter * out, a - n1 * h * out, a + n1 * h * out];
    match join {
        Join::Miter => pts.push(v + miter * out),
        Join::Bevel => pts.extend([o1, o2]),
        Join::Round => {
            const STEPS: usize = 10;
            let (a1, a2) = ((o1 - v).angle(), (o2 - v).angle());
            let mut sweep = a2 - a1;
            if sweep > std::f32::consts::PI {
                sweep -= std::f32::consts::TAU;
            } else if sweep < -std::f32::consts::PI {
                sweep += std::f32::consts::TAU;
            }
            pts.extend(
                (0..=STEPS)
                    .map(|i| v + egui::Vec2::angled(a1 + sweep * i as f32 / STEPS as f32) * h),
            );
        }
    }
    pts.extend([c + n2 * h * out, c - n2 * h * out]);
    pts
}

/// Fill a polygon every point of which is seen from its first, in one shape:
/// egui fans a fill from its first point once the winding is clockwise, so an
/// anticlockwise one is turned round that point rather than reversed.
fn fan_fill(p: &egui::Painter, mut pts: Vec<egui::Pos2>, ink: egui::Color32) {
    if pts.len() < 3 {
        return;
    }
    let mut area = 0.0_f32;
    let mut prev = pts[pts.len() - 1];
    for q in &pts {
        area += prev.x * q.y - q.x * prev.y;
        prev = *q;
    }
    if area < 0.0 {
        pts[1..].reverse();
    }
    p.add(egui::Shape::Path(egui::epaint::PathShape {
        points: pts,
        closed: true,
        fill: ink,
        stroke: egui::epaint::PathStroke::NONE,
    }));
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

// --- colour painting -------------------------------------------------------

/// Paint the alpha checkerboard behind a partly transparent colour.
pub fn paint_checkerboard(painter: &egui::Painter, rect: egui::Rect, cell: f32) {
    painter.rect_filled(rect, egui::CornerRadius::ZERO, egui::Color32::WHITE);
    let dark = egui::Color32::from_gray(0xd8);
    let mut y = rect.min.y;
    let mut row = 0;
    while y < rect.max.y {
        let mut x = rect.min.x + if row % 2 == 0 { 0.0 } else { cell };
        while x < rect.max.x {
            let c = egui::Rect::from_min_max(
                egui::pos2(x, y),
                egui::pos2((x + cell).min(rect.max.x), (y + cell).min(rect.max.y)),
            );
            painter.rect_filled(c, egui::CornerRadius::ZERO, dark);
            x += cell * 2.0;
        }
        y += cell;
        row += 1;
    }
}

/// [`paint_checkerboard`] with rounded corners: the same squares as one rect
/// textured with a repeating 2×2 board, which egui rounds and antialiases
/// itself. A square board under [`mask_corners`] leaves stray pixels along the
/// curve, since the mask's mesh is not antialiased.
pub fn paint_checkerboard_rounded(
    painter: &egui::Painter,
    rect: egui::Rect,
    cell: f32,
    radius: egui::CornerRadius,
) {
    let tex = checker_texture(painter.ctx());
    let uv = egui::Rect::from_min_max(
        egui::Pos2::ZERO,
        egui::pos2(rect.width() / (2.0 * cell), rect.height() / (2.0 * cell)),
    );
    painter.add(
        egui::epaint::RectShape::filled(rect, radius, egui::Color32::WHITE).with_texture(tex, uv),
    );
}

/// The 2×2 board [`paint_checkerboard_rounded`] repeats, dark first as
/// [`paint_checkerboard`] lays it, uploaded once per context.
fn checker_texture(ctx: &egui::Context) -> egui::TextureId {
    let key = egui::Id::unique("checkerboard-texture");
    // Two separate accessors: nesting them deadlocks.
    if let Some(tex) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(key)) {
        return tex.id();
    }
    let (dark, light) = (egui::Color32::from_gray(0xd8), egui::Color32::WHITE);
    let image = egui::ColorImage::new([2, 2], vec![dark, light, light, dark]);
    let tex = ctx.load_texture("checkerboard", image, egui::TextureOptions::NEAREST_REPEAT);
    let id = tex.id();
    ctx.data_mut(|d| d.insert_temp(key, tex));
    id
}

/// A colour chip painted straight onto `p`, in the Fill row's look ([`swatch`]):
/// a rounded square with [`swatch_hairline`] round it, the checkerboard under a
/// translucent colour only. For rows that draw their chip as paint; with no
/// ground to mask against (they sit on a hover wash) the checkerboard's own cells
/// are rounded at the corners instead.
pub fn paint_colour_chip(p: &egui::Painter, rect: egui::Rect, c: egui::Color32) {
    let r = colour_chip_radius(rect);
    if c.a() < 255 {
        let cell = rect.width() * 0.5;
        let r8 = r as u8;
        p.rect_filled(rect, r8, egui::Color32::WHITE);
        let dark = egui::Color32::from_gray(0xd8);
        // Two by two, the dark ones on the diagonal, rounded at their corner.
        let tl = egui::Rect::from_min_size(rect.min, egui::vec2(cell, cell));
        let br = egui::Rect::from_min_max(rect.min + egui::vec2(cell, cell), rect.max);
        p.rect_filled(
            tl,
            egui::CornerRadius {
                nw: r8,
                ..Default::default()
            },
            dark,
        );
        p.rect_filled(
            br,
            egui::CornerRadius {
                se: r8,
                ..Default::default()
            },
            dark,
        );
    }
    p.rect_filled(rect, r, c);
    p.rect_stroke(
        rect,
        r,
        egui::Stroke::new(1.0, swatch_hairline()),
        egui::StrokeKind::Inside,
    );
}

/// The corner radius [`paint_colour_chip`] rounds a chip in `rect` by.
pub fn colour_chip_radius(rect: egui::Rect) -> f32 {
    (rect.width().min(rect.height()) * 0.25).round()
}

/// The ring round the one picked among several (a swatch row's current
/// colour, a scale's source step): 1.5pt of `accent_200` outside `rect`,
/// following its corner `radius`.
pub fn paint_chip_ring(p: &egui::Painter, rect: egui::Rect, radius: impl Into<egui::CornerRadius>) {
    p.rect_stroke(
        rect,
        radius,
        egui::Stroke::new(1.5, theme::color::accent_200()),
        egui::StrokeKind::Outside,
    );
}

/// [`paint_chip_ring`] in `color::card_border`, for a group of rows marked rather
/// than chosen (the Interactions card's block picked on the canvas): the accent,
/// or any ink as bright as text, would outshout the controls inside it.
pub fn paint_quiet_ring(
    p: &egui::Painter,
    rect: egui::Rect,
    radius: impl Into<egui::CornerRadius>,
) {
    p.rect_stroke(
        rect,
        radius,
        egui::Stroke::new(1.5, theme::color::card_border()),
        egui::StrokeKind::Outside,
    );
}

/// [`paint_colour_chip`] split down the middle, `left` and `right` opaque: a
/// choice that stands for two colours at once, as the size preview's *Both*
/// grounds does.
pub fn paint_colour_chip_halved(
    p: &egui::Painter,
    rect: egui::Rect,
    left: egui::Color32,
    right: egui::Color32,
) {
    let r = (rect.width().min(rect.height()) * 0.25).round() as u8;
    let (l, rr) = rect.split_left_right_at_fraction(0.5);
    let side = |nw: u8, ne: u8, sw: u8, se: u8| egui::CornerRadius { nw, ne, sw, se };
    p.rect_filled(l, side(r, 0, r, 0), left);
    p.rect_filled(rr, side(0, r, 0, r), right);
    p.rect_stroke(
        rect,
        r,
        egui::Stroke::new(1.0, swatch_hairline()),
        egui::StrokeKind::Inside,
    );
}

/// Paint a left-to-right ramp of `stops` across `rect` as a vertex-coloured
/// mesh. Square corners — see [`mask_corners`]. Offsets are made monotonic here: an
/// imported `<linearGradient>` with descending offsets arrives verbatim, and the
/// swatch must clamp as the canvas does (`mastik_core::image::monotonic_offset`).
pub fn paint_ramp(painter: &egui::Painter, rect: egui::Rect, stops: &[(f32, egui::Color32)]) {
    if stops.is_empty() {
        return;
    }
    if stops.len() == 1 {
        painter.rect_filled(rect, egui::CornerRadius::ZERO, stops[0].1);
        return;
    }
    painter.add(egui::Shape::mesh(ramp_mesh(rect, stops)));
}

/// [`paint_ramp`] turned a quarter: `stops` run bottom to top across `rect`, as
/// the Curves tab's output strip reads.
pub fn paint_ramp_up(painter: &egui::Painter, rect: egui::Rect, stops: &[(f32, egui::Color32)]) {
    if stops.len() < 2 {
        return paint_ramp(painter, rect, stops);
    }
    // Laid out across a box of the turned size, then each vertex turned onto `rect`.
    let across =
        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(rect.height(), rect.width()));
    let mut mesh = ramp_mesh(across, stops);
    for v in &mut mesh.vertices {
        v.pos = egui::pos2(rect.min.x + v.pos.y, rect.max.y - v.pos.x);
    }
    painter.add(egui::Shape::mesh(mesh));
}

/// The mesh [`paint_ramp`] paints, for two stops or more.
fn ramp_mesh(rect: egui::Rect, stops: &[(f32, egui::Color32)]) -> egui::Mesh {
    // A column pair per stop, with the ends extended flat to the box edges so
    // stops that start past 0 (or end before 1) hold their colour to the edge.
    fn column(mesh: &mut egui::Mesh, rect: egui::Rect, x: f32, c: egui::Color32) -> u32 {
        let i = mesh.vertices.len() as u32;
        mesh.colored_vertex(egui::pos2(x, rect.min.y), c);
        mesh.colored_vertex(egui::pos2(x, rect.max.y), c);
        i
    }
    let mut mesh = egui::Mesh::default();
    let mut prev = column(&mut mesh, rect, rect.min.x, stops[0].1);
    let mut hi = 0.0f32;
    for (off, c) in stops {
        let off = mastik_core::image::monotonic_offset(&mut hi, *off);
        let x = rect.min.x + rect.width() * off.clamp(0.0, 1.0);
        let cur = column(&mut mesh, rect, x, *c);
        mesh.add_triangle(prev, prev + 1, cur);
        mesh.add_triangle(prev + 1, cur, cur + 1);
        prev = cur;
    }
    let last = column(&mut mesh, rect, rect.max.x, stops[stops.len() - 1].1);
    mesh.add_triangle(prev, prev + 1, last);
    mesh.add_triangle(prev + 1, last, last + 1);
    mesh
}

/// Paint the saturation/value plane for `hue` (0..1): white → hue across, and
/// down to black. Square corners — see [`mask_corners`].
pub fn paint_sv_plane(painter: &egui::Painter, rect: egui::Rect, hue: f32) {
    let pure = Hsv::new(hue, 1.0, 1.0, 1.0).to_egui();
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.left_top(), egui::Color32::WHITE);
    mesh.colored_vertex(rect.right_top(), pure);
    mesh.colored_vertex(rect.left_bottom(), egui::Color32::BLACK);
    mesh.colored_vertex(rect.right_bottom(), egui::Color32::BLACK);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 2, 3);
    painter.add(egui::Shape::mesh(mesh));
}

/// The colour picker's OKLCH plane at `hue` (degrees): chroma from 0 at the
/// left to [`mastik_core::oklch::MAX_CHROMA`] at the right, lightness from 1 at
/// the top to 0 at the bottom. The sRGB gamut's edge is a line in the text
/// colour, and past it the plane is darkened and hatched: those numbers exist,
/// and this screen cannot show them. Under the hatching each point shows the
/// colour a pick there is stored as, its chroma lowered into sRGB.
pub fn paint_lch_plane(painter: &egui::Painter, rect: egui::Rect, hue: f64) {
    use mastik_core::oklch::{self, Oklch};
    // Cells, each way: fine enough that the mapped colours read smooth.
    const N: u32 = 24;
    let at = |i: u32, j: u32| {
        let (tx, ty) = (i as f32 / N as f32, j as f32 / N as f32);
        egui::pos2(
            rect.left() + rect.width() * tx,
            rect.top() + rect.height() * ty,
        )
    };
    let mut mesh = egui::Mesh::default();
    for j in 0..=N {
        for i in 0..=N {
            let lch = Oklch {
                l: 1.0 - f64::from(j) / f64::from(N),
                c: oklch::MAX_CHROMA * f64::from(i) / f64::from(N),
                h: hue,
            };
            mesh.colored_vertex(at(i, j), color_to_egui(lch.to_color(1.0)));
        }
    }
    for j in 0..N {
        for i in 0..N {
            let k = j * (N + 1) + i;
            mesh.add_triangle(k, k + 1, k + N + 1);
            mesh.add_triangle(k + 1, k + N + 1, k + N + 2);
        }
    }
    painter.add(egui::Shape::mesh(mesh));
    // The edge, sampled finer than the cells so its bend stays smooth.
    const EDGE: u32 = 64;
    let edge: Vec<egui::Pos2> = (0..=EDGE)
        .map(|j| {
            let ty = j as f32 / EDGE as f32;
            let c = oklch::max_chroma(1.0 - f64::from(ty), hue);
            egui::pos2(
                rect.left() + rect.width() * (c / oklch::MAX_CHROMA) as f32,
                rect.top() + rect.height() * ty,
            )
        })
        .collect();
    // Past the edge: a wash, one quad a sample, then the hatching over it.
    let mut wash = egui::Mesh::default();
    let shade = egui::Color32::from_black_alpha(158);
    for w in edge.windows(2) {
        let k = wash.vertices.len() as u32;
        for p in [
            w[0],
            egui::pos2(rect.right(), w[0].y),
            w[1],
            egui::pos2(rect.right(), w[1].y),
        ] {
            wash.colored_vertex(p, shade);
        }
        wash.add_triangle(k, k + 1, k + 2);
        wash.add_triangle(k + 1, k + 2, k + 3);
    }
    painter.add(egui::Shape::mesh(wash));
    // Where the edge is at height `y`, between its samples.
    let edge_x = |y: f32| {
        let t = ((y - rect.top()) / rect.height()).clamp(0.0, 1.0) * EDGE as f32;
        let (j, f) = ((t.floor() as usize).min(EDGE as usize - 1), t.fract());
        edge[j].x + (edge[j + 1].x - edge[j].x) * f
    };
    // Lines at 45° every 6pt, each drawn in the runs that lie past the edge.
    const PITCH: f32 = 6.0;
    const STEP: f32 = 1.0;
    let hatch = egui::Stroke::new(2.0, egui::Color32::from_white_alpha(26));
    let clipped = painter.with_clip_rect(rect.intersect(painter.clip_rect()));
    let mut x0 = rect.left() - rect.height();
    while x0 < rect.right() {
        let mut run: Vec<egui::Pos2> = Vec::new();
        let mut y = rect.top();
        while y <= rect.bottom() + STEP {
            let p = egui::pos2(x0 + (y - rect.top()), y.min(rect.bottom()));
            if p.x >= edge_x(p.y) && p.x <= rect.right() + STEP {
                run.push(p);
            } else if run.len() > 1 {
                clipped.add(egui::Shape::line(std::mem::take(&mut run), hatch));
            } else {
                run.clear();
            }
            y += STEP;
        }
        if run.len() > 1 {
            clipped.add(egui::Shape::line(run, hatch));
        }
        x0 += PITCH;
    }
    painter.add(egui::Shape::line(
        edge,
        egui::Stroke::new(1.0, theme::color::text_a(191)),
    ));
}

/// Trim the corners of `rect` back to `radius` by painting the leftover area in
/// `bg`: egui cannot round a vertex-coloured mesh, so the ramp and SV plane are
/// drawn square and masked. Emitted as one `Mesh`, not filled polygons: a corner
/// sliver is tangent to both its edges, and egui's anti-aliased fill mitres that
/// zero-degree vertex into spikes clear of the rect.
pub fn mask_corners(painter: &egui::Painter, rect: egui::Rect, radius: f32, bg: egui::Color32) {
    painter.add(egui::Shape::mesh(corner_mask(rect, radius, bg)));
}

/// The mask geometry [`mask_corners`] paints, split out so tests can check it.
fn corner_mask(rect: egui::Rect, radius: f32, bg: egui::Color32) -> egui::Mesh {
    let mut mesh = egui::Mesh::default();
    let r = radius.min(rect.width() * 0.5).min(rect.height() * 0.5);
    if r <= 0.0 {
        return mesh;
    }
    // Corner point, and unit vectors along its two edges.
    let corners = [
        (rect.left_top(), egui::vec2(1.0, 0.0), egui::vec2(0.0, 1.0)),
        (
            rect.right_top(),
            egui::vec2(-1.0, 0.0),
            egui::vec2(0.0, 1.0),
        ),
        (
            rect.right_bottom(),
            egui::vec2(-1.0, 0.0),
            egui::vec2(0.0, -1.0),
        ),
        (
            rect.left_bottom(),
            egui::vec2(1.0, 0.0),
            egui::vec2(0.0, -1.0),
        ),
    ];
    const STEPS: usize = 8;
    for (corner, a, b) in corners {
        let centre = corner + a * r + b * r;
        // A fan from the square corner out to the arc.
        let apex = mesh.vertices.len() as u32;
        mesh.colored_vertex(corner, bg);
        for i in 0..=STEPS {
            let t = i as f32 / STEPS as f32 * std::f32::consts::FRAC_PI_2;
            // t = 0 lands on edge `a`, t = π/2 on edge `b`.
            mesh.colored_vertex(centre - b * (r * t.cos()) - a * (r * t.sin()), bg);
            if i > 0 {
                mesh.add_triangle(apex, apex + i as u32, apex + i as u32 + 1);
            }
        }
    }
    mesh
}

/// How a [`swatch`] should render.
pub enum Swatch<'a> {
    Solid(egui::Color32),
    /// A gradient's stops, previewed as a left-to-right ramp.
    Ramp(&'a [(f32, egui::Color32)]),
    /// A mesh gradient, previewed as its four corner colours (top left, top
    /// right, bottom right, bottom left) blended across the chip.
    Mesh([egui::Color32; 4]),
    /// The paints this chip stands for do not agree on a colour: the bare
    /// checkerboard with a dash on it, [`segment_mixed`]'s mark, since a 16px chip
    /// has no room for the word "Mixed". A plausible colour would read as a claim
    /// the next click makes true.
    Mixed,
    /// An image fill's thumbnail, cut to the chip's square by [`crate::thumbs`],
    /// over the checkerboard like the rest; a pattern's shows its source.
    ///
    /// `alpha` is the brush's own `ImageSampler::alpha` ([`panels::paint::image_alpha`]
    /// reads it). It rides on the variant because the texture is shared: two layers
    /// can carry one photograph at two opacities.
    ///
    /// [`panels::paint::image_alpha`]: crate::panels::paint::image_alpha
    Picture {
        id: egui::TextureId,
        alpha: f32,
    },
}

/// The hairline every colour chip wears, drawn over its rounded boundary after
/// the corners are masked. Always on, since a chip near the row's own ground is
/// otherwise invisible and a threshold would pop as a colour is scrubbed.
/// The far end from the theme's field: white at 76/255 in the dark theme, set by
/// the black chip (grey 76 against `color::field()`'s 47), and black at the same
/// alpha in the light one, set by the white chip.
pub fn swatch_hairline() -> egui::Color32 {
    theme::color::by_theme(
        egui::Color32::from_white_alpha(76),
        egui::Color32::from_black_alpha(76),
    )
}

/// A small colour chip: checkerboard, the paint, and [`swatch_hairline`] over the
/// rounded boundary, sensed for clicks. `bg` is the ground the chip sits on,
/// painted over the leftover corners ([`mask_corners`]); the wrong one shows
/// four notches.
pub fn swatch(
    ui: &mut egui::Ui,
    box_size: f32,
    bg: egui::Color32,
    paint: Swatch<'_>,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(box_size, box_size), egui::Sense::click());
    paint_swatch(ui.painter(), rect, bg, paint);
    resp
}

/// A [`swatch`]'s ink in `rect`, unsensed: for a chip inside a larger target
/// ([`field_row_pressable`]) that must not take the row's hover.
pub fn paint_swatch(p: &egui::Painter, rect: egui::Rect, bg: egui::Color32, paint: Swatch<'_>) {
    let box_size = rect.width();
    paint_checkerboard(p, rect, box_size * 0.5);
    match paint {
        Swatch::Solid(c) => {
            p.rect_filled(rect, egui::CornerRadius::ZERO, c);
        }
        Swatch::Ramp(stops) => paint_ramp(p, rect, stops),
        Swatch::Mesh(corners) => {
            let mut mesh = egui::Mesh::default();
            for (at, c) in [
                rect.left_top(),
                rect.right_top(),
                rect.right_bottom(),
                rect.left_bottom(),
            ]
            .into_iter()
            .zip(corners)
            {
                mesh.colored_vertex(at, c);
            }
            mesh.add_triangle(0, 1, 2);
            mesh.add_triangle(0, 2, 3);
            p.add(mesh);
        }
        Swatch::Picture { id, alpha } => {
            let tint = egui::Color32::WHITE.gamma_multiply(alpha);
            p.image(id, rect, crate::thumbs::FULL_UV, tint);
        }
        // Dark ink, to read against the checkerboard's light squares.
        Swatch::Mixed => {
            p.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "–",
                egui::FontId::proportional(box_size * 0.8),
                egui::Color32::from_gray(0x50),
            );
        }
    }
    mask_corners(p, rect, 4.0, bg);
    // After the mask, or it bites pieces out of the stroke; `Inside` so the chip does not grow.
    p.rect_stroke(
        rect,
        egui::CornerRadius::same(4),
        egui::Stroke::new(1.0, swatch_hairline()),
        egui::StrokeKind::Inside,
    );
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

/// `expr::eval`, also leaving the text it reads under the `DragValue` `id`, where
/// a field's doors find what is being typed (`--` opens the binding list): egui
/// keeps that text to itself, and parses it on every keystroke. [`keep_typed`]
/// forgets it once the field lets go.
fn typed_parser(ctx: &egui::Context, id: egui::Id) -> impl Fn(&str) -> Option<f64> + use<> {
    let ctx = ctx.clone();
    move |text| {
        ctx.data_mut(|d| d.insert_temp(id, text.to_owned()));
        crate::expr::eval(text)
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

/// A `DragValue` with every ground and border of its own stripped off, so it
/// floats on whatever row it sits in.
///
/// The paint rows and the picker's hex row already are fields, and a second
/// bordered box for the opacity inside one reads as bolted on. `build` sets the
/// range, speed and text; typed text is held as in [`value_field`], so a value
/// that reads back a hair off (an `f32` alpha) keeps a typed decimal point.
pub fn bare_drag_value(
    ui: &mut egui::Ui,
    value: &mut f64,
    build: impl FnOnce(egui::DragValue<'_>) -> egui::DragValue<'_>,
) -> egui::Response {
    bare_drag_value_parsed(ui, value, build, crate::expr::eval)
}

/// [`bare_drag_value`] reading typed text with `parser` rather than plain
/// arithmetic — the picker's channel fields, which also take a whole colour.
pub fn bare_drag_value_parsed(
    ui: &mut egui::Ui,
    value: &mut f64,
    build: impl FnOnce(egui::DragValue<'_>) -> egui::DragValue<'_>,
    parser: impl Fn(&str) -> Option<f64>,
) -> egui::Response {
    ui.scope(|ui| {
        strip_drag_value_chrome(ui);
        let id = ui.next_auto_id();
        let before = *value;
        let held = hold_typed(ui.ctx(), id, value);
        #[expect(
            clippy::disallowed_methods,
            reason = "the primitive the composed field rows' numbers are built on"
        )]
        let dv = build(egui::DragValue::new(&mut *value));
        // No clamping of a stored value outside a caller's `.range(0.0..=100.0)`:
        // egui's default would rewrite it each frame and report a user edit. Both
        // go on last, the `DragValue` being finished.
        let dv = scrub_speed_for(ui.ctx(), dv)
            .custom_parser(parser)
            .clamp_existing_to_range(false);
        let resp = ui.add(dv);
        keep_typed(ui.ctx(), id, before, held, value);
        scrub_cursor(&resp);
        if resp.dragged() {
            wrap_scrub(ui.ctx());
        }
        resp
    })
    .inner
}

// --- colour conversion -----------------------------------------------------

/// sRGB straight `peniko::Color` → egui `Color32`, for *painting only*.
///
/// One way on purpose. `Color32` is premultiplied 8-bit, so a colour that comes
/// back out of it has lost its RGB triple wherever alpha is low and the picker
/// would drift the hue. Colour *values* travel as [`Hsv`] instead.
pub fn color_to_egui(c: mastik_core::peniko::Color) -> egui::Color32 {
    let k = c.components;
    egui::Color32::from_rgba_unmultiplied(
        (k[0] * 255.0).round() as u8,
        (k[1] * 255.0).round() as u8,
        (k[2] * 255.0).round() as u8,
        (k[3] * 255.0).round() as u8,
    )
}

/// Straight-alpha HSV over sRGB values, the space the hex field agrees with.
///
/// Not egui's `Hsva`, which converts through linearised light and premultiplied
/// bytes: the round trip moves the hex and destroys the colour at low alpha.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hsv {
    /// Hue, 0..1.
    pub h: f32,
    /// Saturation, 0..1.
    pub s: f32,
    /// Value, 0..1.
    pub v: f32,
    /// Alpha, 0..1.
    pub a: f32,
}

impl Hsv {
    pub fn new(h: f32, s: f32, v: f32, a: f32) -> Self {
        Self { h, s, v, a }
    }

    pub fn from_color(c: mastik_core::peniko::Color) -> Self {
        let [r, g, b, a] = c.components;
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let d = max - min;
        let h = if d <= f32::EPSILON {
            0.0
        } else if max == r {
            ((g - b) / d).rem_euclid(6.0) / 6.0
        } else if max == g {
            ((b - r) / d + 2.0) / 6.0
        } else {
            ((r - g) / d + 4.0) / 6.0
        };
        let s = if max <= f32::EPSILON { 0.0 } else { d / max };
        Self { h, s, v: max, a }
    }

    pub fn to_color(self) -> mastik_core::peniko::Color {
        let (h, s, v) = (
            self.h.rem_euclid(1.0) * 6.0,
            self.s.clamp(0.0, 1.0),
            self.v.clamp(0.0, 1.0),
        );
        let sector = h.floor();
        let f = h - sector;
        let (p, q, t) = (v * (1.0 - s), v * (1.0 - s * f), v * (1.0 - s * (1.0 - f)));
        let [r, g, b] = match sector as u32 % 6 {
            0 => [v, t, p],
            1 => [q, v, p],
            2 => [p, v, t],
            3 => [p, q, v],
            4 => [t, p, v],
            _ => [v, p, q],
        };
        mastik_core::peniko::Color::new([r, g, b, self.a.clamp(0.0, 1.0)])
    }

    /// The colour as egui sees it, for painting a knob or a plane corner.
    pub fn to_egui(self) -> egui::Color32 {
        color_to_egui(self.to_color())
    }
}

/// `RRGGBB` for a colour swatch label.
pub fn hex_of(c: mastik_core::peniko::Color) -> String {
    use mastik_core::words::{HexAlpha, hex};
    hex(c, HexAlpha::Never)[1..].to_uppercase()
}

pub use mastik_core::words::{count, count_as, upper_first};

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
/// (`inspector::paint_hex_field_tests::escape_abandons_a_typed_hex_instead_of_committing_it`).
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

/// The app's mark, `icons/icon-64.png`, compiled in for the top bars: 64 pixels
/// for a mark drawn at 26 points, so a 2× display still has artwork to sample.
static LOGO_PNG: &[u8] = include_bytes!("../../../icons/icon-64.png");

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

// --- graph handles and the ease graph ----------------------------------------

/// How near the pointer must be to a graph's handle to take it: the image
/// Curves graph's points and an [`ease_graph`]'s Bézier handles.
pub const HANDLE_HIT_R: f32 = 7.0;
/// A graph's round handle, its radius.
pub const HANDLE_R: f32 = 3.5;

/// A graph handle's fill: the accent while it is held, the card's ground otherwise.
pub fn handle_fill(held: bool) -> egui::Color32 {
    match held {
        true => color::accent_400(),
        false => color::card(),
    }
}

/// A graph handle's edge.
pub fn handle_edge() -> egui::Stroke {
    egui::Stroke::new(1.5, theme::text::strong())
}

/// A graph's cursor over its handles: a closed hand while one is dragged, an
/// open one over a handle that can be taken.
pub fn handle_cursor(ctx: &egui::Context, dragging: bool, over: bool) {
    if dragging {
        ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
    } else if over {
        ctx.set_cursor_icon(egui::CursorIcon::Grab);
    }
}

/// An [`ease_graph`]'s height, its graph's inset from its ground, and the lane
/// under the graph where a dot moves as the motion would.
pub const EASE_GRAPH_H: f32 = 96.0;
const EASE_GRAPH_PAD: f32 = 8.0;
const EASE_LANE_H: f32 = 12.0;
/// How long the playing dot rests at its end before it plays again.
const EASE_REST_MS: f64 = 600.0;
/// How many pieces an [`ease_graph`]'s curve is drawn in.
const EASE_STEPS: usize = 96;
/// How long a curve or steps plays when it has no duration of its own: a key's
/// segment lasts until the next key, which the graph does not know.
const EASE_PLAY_MS: f64 = 600.0;
/// How far a cubic handle's y may go, typed or dragged: room for a curve that
/// overshoots its target or dips under its start, without losing the graph's
/// scale. Its x stays within 0..=1, as CSS requires.
pub const CUBIC_Y: std::ops::RangeInclusive<f64> = -2.0..=3.0;

/// A handle drag on an [`ease_graph`]: the handle (0 is P1, 1 is P2), the points
/// it began from and holds now, and the graph's value range when it began, kept
/// so the graph does not rescale under the pointer.
#[derive(Clone, Copy)]
struct EaseDrag {
    handle: usize,
    base: [f64; 4],
    live: [f64; 4],
    lo: f64,
    hi: f64,
}

/// The cubic an [`ease_graph`] keyed `id` was dragged to last frame, while the
/// drag lasts: what fields drawn above the graph show meanwhile.
pub fn ease_graph_held(ctx: &egui::Context, id: egui::Id) -> Option<[f64; 4]> {
    let drag = ctx.data(|d| d.get_temp::<Option<EaseDrag>>(id.with("drag")));
    drag.flatten()
        .filter(|_| ctx.is_being_dragged(id))
        .map(|d| d.live)
}

/// Where the [`ease_graph`] keyed `id` had its motion last frame, 0 at the
/// start and 1 at the end (a spring's overshoot past it), or `None` at rest: the
/// one clock a picture over the graph plays on, held values included.
pub fn ease_graph_progress(ctx: &egui::Context, id: egui::Id) -> Option<f64> {
    ctx.data(|d| d.get_temp::<Option<f64>>(id.with("progress")))
        .flatten()
}

/// Play the [`ease_graph`] keyed `id` this frame as if under the pointer: a
/// picture drawn before it is hovered. Asked each frame it should play.
pub fn ease_graph_play(ctx: &egui::Context, id: egui::Id) {
    ctx.data_mut(|d| d.insert_temp(id.with("asked"), true));
}

/// An ease drawn as its value over time in the accent, the target dashed so an
/// overshoot shows, over a lane where a dot moves as the motion would; under the
/// pointer both dots play, rest at the end and play again. A curve shows its
/// two Bézier handles; a drag of one reshapes the graph live and answers the
/// cubic on release, for the caller to commit as one step. A spring's and
/// steps' graphs are read only. `ms` is a curve's duration, `None` for a key's.
pub fn ease_graph(
    ui: &mut egui::Ui,
    id: egui::Id,
    ease: mastik_core::motion::Ease,
    ms: Option<f64>,
    w: f32,
) -> Option<mastik_core::prototype::Easing> {
    use mastik_core::motion::Ease;
    use mastik_core::motion::eval::{segment_progress, settle_ms};
    use mastik_core::prototype::Easing;
    let ctx = ui.ctx().clone();
    let curve = match ease {
        Ease::Curve(c) => Some(c),
        _ => None,
    };
    let editable = curve.is_some() && ui.is_enabled();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, EASE_GRAPH_H), egui::Sense::hover());
    // The bare flag: `Sense::drag()` adds `FOCUSABLE`, a tab stop no key can use.
    let sense = match editable {
        true => egui::Sense::DRAG,
        false => egui::Sense::hover(),
    };
    let resp = ui.interact(rect, id, sense);
    let graph = egui::Rect::from_min_max(
        rect.min + egui::Vec2::splat(EASE_GRAPH_PAD),
        egui::pos2(
            rect.right() - EASE_GRAPH_PAD,
            rect.bottom() - 2.0 * EASE_GRAPH_PAD - EASE_LANE_H,
        ),
    );
    let lane = egui::Rect::from_min_max(
        egui::pos2(graph.left(), graph.bottom() + EASE_GRAPH_PAD),
        egui::pos2(graph.right(), rect.bottom() - EASE_GRAPH_PAD),
    );
    let total = match ease {
        Ease::Spring { .. } => settle_ms(&ease).unwrap_or(0.0),
        _ => ms.unwrap_or(EASE_PLAY_MS),
    }
    .max(1.0);
    let samples = |e: &Ease| -> Vec<f64> {
        (0..=EASE_STEPS)
            .map(|i| segment_progress(e, total * i as f64 / EASE_STEPS as f64, total))
            .collect()
    };
    // Room for an overshoot past the target or under the start, and for handles.
    let fit = |vals: &[f64], pts: Option<[f64; 4]>| {
        let ys = pts.map_or([0.0; 2], |p| [p[1], p[3]]);
        vals.iter()
            .chain(&ys)
            .fold((0.0_f64, 1.0_f64), |(lo, hi), v| (lo.min(*v), hi.max(*v)))
    };
    let y_in = |(lo, hi): (f64, f64), v: f64| {
        graph.bottom() - ((v - lo) / (hi - lo).max(1e-6)) as f32 * graph.height()
    };
    let x_in = |f: f64| graph.left() + f as f32 * graph.width();
    let at_rest = curve.map(Easing::control_points);
    let rest_range = fit(&samples(&ease), at_rest);
    let hit = |pts: [f64; 4], range: (f64, f64), pos: egui::Pos2| {
        (0..2)
            .map(|h| {
                let c = egui::pos2(x_in(pts[2 * h]), y_in(range, pts[2 * h + 1]));
                (h, c.distance(pos))
            })
            .filter(|(_, d)| *d <= HANDLE_HIT_R)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(h, _)| h)
    };

    let drag_id = id.with("drag");
    // A drag outlives its gesture only in the data (a popover closed under it).
    let mut drag = ctx
        .data(|d| d.get_temp::<Option<EaseDrag>>(drag_id))
        .flatten()
        .filter(|_| editable && (resp.dragged() || resp.drag_stopped()));
    let mut dropped = None;
    if let Some(base) = at_rest.filter(|_| editable && resp.drag_started()) {
        let origin = ctx
            .input(|i| i.pointer.press_origin())
            .or(resp.interact_pointer_pos());
        drag = origin
            .and_then(|o| hit(base, rest_range, o))
            .map(|handle| EaseDrag {
                handle,
                base,
                live: base,
                lo: rest_range.0,
                hi: rest_range.1,
            });
    }
    // The range the graph is drawn in: the drag's, held while it lasts.
    let mut range = None;
    if let Some(d) = drag.as_mut()
        && (resp.dragged() || resp.drag_stopped())
    {
        range = Some((d.lo, d.hi));
        if let Some(pos) = ctx.input(|i| i.pointer.latest_pos()) {
            let span = (d.hi - d.lo).max(1e-6);
            let x = f64::from((pos.x - graph.left()) / graph.width().max(1.0));
            let y = d.lo + f64::from((graph.bottom() - pos.y) / graph.height().max(1.0)) * span;
            let two = |v: f64| (v * 100.0).round() / 100.0;
            d.live[2 * d.handle] = two(x.clamp(0.0, 1.0));
            d.live[2 * d.handle + 1] = two(y.clamp(*CUBIC_Y.start(), *CUBIC_Y.end()));
        }
    }
    // Escape gives the drag up; a release answers it, if it moved the curve.
    if drag.is_some() && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        drag = None;
        range = None;
    } else if resp.drag_stopped()
        && let Some(d) = drag.take()
        && d.live != d.base
    {
        dropped = Some(d.live);
    }
    // The drag's curve, or on release the one answered, which the caller writes
    // this frame; else the ease as it stands.
    let moved = drag.map(|d| d.live).or(dropped);
    let shown = moved.map_or(ease, |p| Ease::Curve(Easing::Cubic(p)));
    let shown_pts = moved.or(at_rest);
    let vals = samples(&shown);
    let range = range.unwrap_or_else(|| fit(&vals, shown_pts));
    let y_of = |v: f64| y_in(range, v);
    let lane_x = |v: f64| {
        lane.left() + ((v - range.0) / (range.1 - range.0).max(1e-6)) as f32 * lane.width()
    };

    let over = editable
        && drag.is_none()
        && resp
            .hover_pos()
            .zip(shown_pts)
            .is_some_and(|(p, pts)| hit(pts, range, p).is_some());
    handle_cursor(&ctx, drag.is_some(), over);

    let p = ui.painter_at(rect);
    p.rect_filled(rect, egui::CornerRadius::same(BUTTON_R), color::field());
    let rule = egui::Stroke::new(1.0, color::divider());
    let spring = matches!(shown, Ease::Spring { .. });
    p.extend(egui::Shape::dashed_line(
        &[
            egui::pos2(graph.left(), y_of(1.0)),
            egui::pos2(graph.right(), y_of(1.0)),
        ],
        rule,
        3.0,
        3.0,
    ));
    // A curve's handles: an arm from each end to its control point.
    let arms = shown_pts.map(|pts| {
        let p1 = egui::pos2(x_in(pts[0]), y_of(pts[1]));
        let p2 = egui::pos2(x_in(pts[2]), y_of(pts[3]));
        let arm = egui::Stroke::new(1.0, theme::text::muted());
        p.line_segment([egui::pos2(x_in(0.0), y_of(0.0)), p1], arm);
        p.line_segment([egui::pos2(x_in(1.0), y_of(1.0)), p2], arm);
        [p1, p2]
    });
    let line: Vec<egui::Pos2> = vals
        .iter()
        .enumerate()
        .map(|(i, v)| egui::pos2(x_in(i as f64 / EASE_STEPS as f64), y_of(*v)))
        .collect();
    let ink = color::accent_400();
    p.add(egui::Shape::line(line, egui::Stroke::new(2.0, ink)));
    if let Some(arms) = arms {
        for (i, c) in arms.into_iter().enumerate() {
            let held = drag.is_some_and(|d| d.handle == i);
            p.circle(c, HANDLE_R, handle_fill(held), handle_edge());
        }
    }
    // The lane: a track from where it starts to where it lands; a spring's
    // landing ticked, dotted, as the point it overshoots.
    let mid = lane.center().y;
    p.line_segment(
        [egui::pos2(lane.left(), mid), egui::pos2(lane.right(), mid)],
        rule,
    );
    if spring {
        let x = lane_x(1.0);
        p.extend(egui::Shape::dotted_line(
            &[egui::pos2(x, lane.top()), egui::pos2(x, lane.bottom())],
            theme::text::faint(),
            3.0,
            0.75,
        ));
    }
    // Played under the pointer, from when the pointer came or the ease changed;
    // a drag reshapes the curve without starting it over.
    let key = id.with("play");
    let now = ui.input(|i| i.time);
    // A picture drawn above the graph asks this frame ([`ease_graph_play`]).
    let asked = ctx.data_mut(|d| d.remove_temp::<bool>(id.with("asked")).unwrap_or(false));
    let played = match resp.hovered() || drag.is_some() || asked {
        true => {
            let kept = ctx.data(|d| d.get_temp::<(f64, Ease, f64)>(key));
            let start = match kept {
                Some((s, e, t)) if (e == shown && t == total) || drag.is_some() => s,
                _ => now,
            };
            ctx.data_mut(|d| d.insert_temp(key, (start, shown, total)));
            ctx.request_repaint();
            Some(((now - start) * 1000.0 % (total + EASE_REST_MS)).min(total))
        }
        false => {
            ctx.data_mut(|d| d.remove::<(f64, Ease, f64)>(key));
            None
        }
    };
    let edge = egui::Stroke::new(1.5, color::field());
    // A spring runs until it settles: said in the graph's lower right, which
    // its curve has left by then, over the curve where an undershoot reaches.
    if spring {
        p.text(
            egui::pos2(graph.right(), graph.bottom()),
            egui::Align2::RIGHT_BOTTOM,
            format!("Settles in {} ms", total.round()),
            egui::FontId::proportional(SMALL_PT),
            theme::text::muted(),
        );
    }
    let at = |ms: f64| segment_progress(&shown, ms, total);
    let progress = played.map(at);
    ctx.data_mut(|d| d.insert_temp(id.with("progress"), progress));
    match played {
        Some(ms) => {
            let v = at(ms);
            p.circle(
                egui::pos2(x_in(ms / total), y_of(v)),
                4.0,
                theme::text::strong(),
                edge,
            );
            p.circle(egui::pos2(lane_x(v), mid), 5.0, ink, edge);
        }
        None => {
            p.circle(egui::pos2(lane_x(0.0), mid), 5.0, ink, edge);
        }
    }
    ctx.data_mut(|d| d.insert_temp(drag_id, drag));
    if over {
        resp.on_hover_text("Drag a handle to shape the curve");
    }
    dropped.map(Easing::Cubic)
}

/// A curve's thumbnail in `rect` (a menu row's glyph column): its shape from the
/// lower left to the upper right in `ink`, squeezed to fit an overshoot.
pub fn paint_ease_thumb(
    p: &egui::Painter,
    rect: egui::Rect,
    curve: mastik_core::prototype::Easing,
    ink: egui::Color32,
) {
    const STEPS: usize = 16;
    let vals: Vec<f64> = (0..=STEPS)
        .map(|i| mastik_core::motion::eval::ease(curve, i as f64 / STEPS as f64))
        .collect();
    paint_value_thumb(p, rect, &vals, ink);
}

/// A spring's thumbnail in `rect`, as [`paint_ease_thumb`] draws a curve's: its
/// value until it settles, squeezed to fit the overshoot, so a bouncy feel
/// shows its bounce in the feel menu.
pub fn paint_spring_thumb(
    p: &egui::Painter,
    rect: egui::Rect,
    spring: mastik_core::motion::Ease,
    ink: egui::Color32,
) {
    use mastik_core::motion::eval::{segment_progress, settle_ms};
    const STEPS: usize = 24;
    let total = settle_ms(&spring).unwrap_or(1000.0).max(1.0);
    let vals: Vec<f64> = (0..=STEPS)
        .map(|i| segment_progress(&spring, total * i as f64 / STEPS as f64, total))
        .collect();
    paint_value_thumb(p, rect, &vals, ink);
}

/// The line both motion thumbnails draw: `vals`, evenly spaced from the left
/// of `rect` to its right, 0 at the bottom and 1 at the top, the whole squeezed
/// to fit whatever passes either.
fn paint_value_thumb(p: &egui::Painter, rect: egui::Rect, vals: &[f64], ink: egui::Color32) {
    let (lo, hi) = vals
        .iter()
        .fold((0.0_f64, 1.0_f64), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
    let box_ = rect.shrink(1.5);
    let last = vals.len().saturating_sub(1).max(1) as f32;
    let line = vals
        .iter()
        .enumerate()
        .map(|(i, v)| {
            egui::pos2(
                box_.left() + i as f32 / last * box_.width(),
                box_.bottom() - ((v - lo) / (hi - lo)) as f32 * box_.height(),
            )
        })
        .collect();
    p.add(egui::Shape::line(line, egui::Stroke::new(1.5, ink)));
}

#[cfg(test)]
mod ease_clock_tests {
    use super::{ease_graph, ease_graph_play, ease_graph_progress};
    use mastik_core::motion::Ease;
    use mastik_core::prototype::Easing;

    /// A picture asking the graph to play starts its clock with the pointer
    /// away, and the graph rests again once nothing asks.
    /// flip: `ease_graph` ignoring `asked` → fails at "a picture plays it".
    #[test]
    fn a_picture_plays_the_graphs_clock() {
        let ctx = crate::theme::test_context();
        let id = egui::Id::unique("clock");
        let frame = |ask: bool, t: f64| {
            let input = egui::RawInput {
                time: Some(t),
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| {
                if ask {
                    ease_graph_play(ui.ctx(), id);
                }
                ease_graph(ui, id, Ease::Curve(Easing::Linear), Some(300.0), 200.0);
            });
        };
        frame(false, 0.0);
        assert_eq!(ease_graph_progress(&ctx, id), None, "at rest unasked");
        frame(true, 0.1);
        frame(true, 0.25);
        let at = ease_graph_progress(&ctx, id).expect("a picture plays it");
        assert!(at > 0.0 && at <= 1.0, "partway: {at}");
        frame(false, 0.3);
        assert_eq!(ease_graph_progress(&ctx, id), None, "rests once let go");
    }
}

#[cfg(test)]
mod well_tests {
    use super::{FlowWell, WellDot, flow_well};

    /// Clicks at a well's dot `i` and answers what the well picked.
    fn click_dot(i: usize, dots: [WellDot; 9]) -> Option<usize> {
        let ctx = crate::theme::test_context();
        let tips: [String; 9] = Default::default();
        let size = egui::vec2(200.0, 100.0);
        let mut picked = None;
        let mut rect = egui::Rect::NOTHING;
        // As `flow_well` places a dot: centred in its cell, the cells spread.
        let mid = |r: egui::Rect| {
            let slot = |lo: f32, len: f32, k: usize| lo + 9.0 + (len - 18.0) * k as f32 / 2.0;
            egui::pos2(
                slot(r.left(), r.width(), i % 3),
                slot(r.top(), r.height(), i / 3),
            )
        };
        for step in 0..4 {
            let at = mid(rect);
            let events = match step {
                1 => vec![egui::Event::PointerMoved(at)],
                2 | 3 => vec![egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed: step == 2,
                    modifiers: Default::default(),
                }],
                _ => Vec::new(),
            };
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| {
                let out = flow_well(
                    ui,
                    FlowWell {
                        size,
                        kids: &[],
                        ghosts: &[],
                        faded: false,
                        dots,
                        dot_tips: &tips,
                        dot_inset: 0.0,
                        screen: None,
                        bands: &[],
                        mark: None,
                        tip: "",
                    },
                );
                rect = out.resp.rect;
                picked = picked.or(out.picked);
            });
        }
        picked
    }

    /// A hidden dot takes no click; a shown one in its place does.
    /// flip: `flow_well` sensing a `Hidden` dot → fails at "hidden".
    #[test]
    fn a_hidden_dot_takes_no_click() {
        let mut dots = [WellDot::Off; 9];
        assert_eq!(
            click_dot(3, dots),
            Some(3),
            "fixture: a shown dot is picked"
        );
        dots[3] = WellDot::Hidden;
        assert_eq!(click_dot(3, dots), None, "hidden");
    }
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
mod keyboard_focus_tests {
    use super::*;

    /// A panel of two buttons and, when `open`, a popover of three that holds
    /// `Tab`, drawn after the panel as the app draws its popovers.
    struct Fixture {
        ctx: egui::Context,
        panel: Vec<egui::Id>,
        popover: Vec<egui::Id>,
        /// The popover button that saw `gained_focus` on the last frame.
        gained: Option<egui::Id>,
        shapes: Vec<egui::epaint::ClippedShape>,
    }

    impl Fixture {
        fn new() -> Self {
            let ctx = crate::theme::test_context();
            theme::install(&ctx);
            Self {
                ctx,
                panel: Vec::new(),
                popover: Vec::new(),
                gained: None,
                shapes: Vec::new(),
            }
        }

        fn frame(&mut self, events: Vec<egui::Event>, open: bool, canvas_tab: bool) {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, 600.0),
                )),
                events,
                ..Default::default()
            };
            let (mut panel, mut popover) = (Vec::new(), Vec::new());
            let mut gained = None;
            let out = self.ctx.run_ui(input, |ui| {
                let _focus = KeyboardFocus::begin(ui.ctx(), canvas_tab);
                for _ in 0..2 {
                    panel.push(field_button(ui, icon::X, 28.0, FieldButton::Off).id);
                }
                if open {
                    egui::Area::new(egui::Id::unique("popover"))
                        .order(egui::Order::Foreground)
                        .fixed_pos(egui::pos2(400.0, 100.0))
                        .show(ui.ctx(), |ui| {
                            hold_tab(ui);
                            for _ in 0..3 {
                                let resp = field_button(ui, icon::X, 28.0, FieldButton::Off);
                                if resp.gained_focus() {
                                    gained = Some(resp.id);
                                }
                                popover.push(resp.id);
                            }
                        });
                }
            });
            self.panel = panel;
            self.popover = popover;
            self.gained = gained;
            self.shapes = out.shapes;
        }

        fn idle(&mut self, open: bool) {
            for _ in 0..3 {
                self.frame(Vec::new(), open, false);
            }
        }

        fn focused(&self) -> Option<egui::Id> {
            self.ctx.memory(|m| m.focused())
        }

        fn rings(&self) -> usize {
            self.shapes
                .iter()
                .filter(|cs| {
                    matches!(&cs.shape, egui::Shape::Rect(r)
                        if r.stroke.color == color::accent()
                            && r.stroke_kind == egui::StrokeKind::Outside)
                })
                .count()
        }
    }

    fn tab(shift: bool) -> Vec<egui::Event> {
        vec![egui::Event::Key {
            key: egui::Key::Tab,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: match shift {
                true => egui::Modifiers::SHIFT,
                false => egui::Modifiers::NONE,
            },
        }]
    }

    /// An open popover takes the first `Tab` to its first control, wraps from its
    /// last to its first and back, and never lets the focus reach the panel.
    /// flip: `KeyboardFocus::begin` no longer takes the `Tab` from egui → fails at
    /// "Tab walks it in order", egui and the hold each moving the focus.
    #[test]
    fn an_open_popover_holds_tab_among_its_own_controls() {
        let mut f = Fixture::new();
        f.idle(true);
        assert_eq!(f.focused(), None, "the fixture opens with nothing focused");

        f.frame(tab(false), true, false);
        f.idle(true);
        assert_eq!(
            f.focused(),
            Some(f.popover[0]),
            "the first Tab enters the popover"
        );

        for _ in 0..2 {
            f.frame(tab(false), true, false);
            f.idle(true);
        }
        assert_eq!(f.focused(), Some(f.popover[2]), "Tab walks it in order");
        f.frame(tab(false), true, false);
        f.idle(true);
        assert_eq!(
            f.focused(),
            Some(f.popover[0]),
            "the wrap: past the last, its first"
        );
        f.frame(tab(true), true, false);
        f.idle(true);
        assert_eq!(f.focused(), Some(f.popover[2]), "and Shift+Tab wraps back");
        assert_eq!(f.rings(), 1, "the keyboard's focus wears the ring");
    }

    /// A stop a held `Tab` lands on sees `gained_focus`, which a field selects its text on.
    /// flip: `begin` leaves the held move to the frame's end → fails, nothing gained it.
    #[test]
    fn a_held_tab_lands_with_gained_focus() {
        let mut f = Fixture::new();
        f.idle(true);
        f.frame(tab(false), true, false);
        f.idle(true);
        f.frame(tab(false), true, false);
        assert_eq!(
            f.focused(),
            Some(f.popover[1]),
            "the fixture: the second Tab moved it"
        );
        assert_eq!(f.gained, Some(f.popover[1]), "on the frame it arrived");
    }

    /// A focus in the panel keeps walking the panel past an open card (Find, Colour review).
    /// flip: `holds` answers yes for a focus off the surface → fails, the popover took it.
    #[test]
    fn a_focus_in_the_panel_walks_the_panel_past_an_open_card() {
        let mut f = Fixture::new();
        f.idle(true);
        f.ctx.memory_mut(|m| m.request_focus(f.panel[0]));
        f.idle(true);
        f.frame(tab(false), true, false);
        f.idle(true);
        assert_eq!(f.focused(), Some(f.panel[1]));
    }

    /// With no surface open, `Tab` is egui's own walk through the panel.
    #[test]
    fn without_a_surface_tab_walks_the_panel() {
        let mut f = Fixture::new();
        f.idle(false);
        f.frame(tab(false), false, false);
        f.idle(false);
        assert_eq!(f.focused(), Some(f.panel[0]));
        f.frame(tab(false), false, false);
        f.idle(false);
        assert_eq!(f.focused(), Some(f.panel[1]));
    }

    /// A text session's `Tab` under an open popover stays the canvas's while nothing is focused.
    /// flip: drop `canvas_tab` from `begin`'s filter → fails, the popover's first control focused.
    #[test]
    fn the_canvas_keeps_its_tab_while_nothing_is_focused() {
        let mut f = Fixture::new();
        f.idle(true);
        f.frame(tab(false), true, true);
        f.idle(true);
        let focused = f.focused();
        assert!(
            focused.is_none_or(|id| !f.popover.contains(&id)),
            "{focused:?}"
        );
    }

    /// A pointer press hides the ring, and a click never focuses a button.
    #[test]
    fn the_pointer_never_shows_the_ring() {
        let mut f = Fixture::new();
        f.idle(true);
        f.frame(tab(false), true, false);
        f.idle(true);
        assert_eq!(f.rings(), 1, "the fixture shows a ring after Tab");
        let at = widget_rect(&f.ctx, f.popover[1])
            .expect("drawn")
            .rect
            .center();
        let press = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        f.frame(vec![egui::Event::PointerMoved(at)], true, false);
        f.frame(vec![press(true)], true, false);
        f.frame(vec![press(false)], true, false);
        f.idle(true);
        assert_eq!(f.rings(), 0, "the press put the ring away");
        assert_ne!(
            f.focused(),
            Some(f.popover[1]),
            "and the click did not focus"
        );
    }

    /// A marked field's ↺ is the stop before its number, and `Enter` on it resets
    /// as a click does; an unmarked field's strip is no stop at all.
    #[test]
    fn the_keyboard_reaches_a_marked_fields_reset() {
        let key = |key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        // Whether the ↺ fired, and whether the digits hold the focus.
        let run = |marked: bool| {
            let ctx = crate::theme::test_context();
            theme::install(&ctx);
            let frame = |events: Vec<egui::Event>| {
                let mut out = (false, false);
                let _ = ctx.run_ui(
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        let mark = marked.then_some(FieldMark { tip: "Reset" });
                        let mut v = 4.0;
                        let size = egui::vec2(120.0, CONTROL_H);
                        let (resp, reset) = value_field_marked(
                            ui,
                            size,
                            Prefix::Text("X"),
                            mark,
                            &mut v,
                            Scrub::whole(0.5),
                            |d| d,
                        );
                        let id = ui.ctx().memory(|m| m.focused());
                        let digits =
                            id.is_some_and(|id| egui::TextEdit::load_state(ui.ctx(), id).is_some());
                        out = (reset, digits && resp.has_focus());
                    },
                );
                out
            };
            frame(Vec::new());
            frame(vec![key(egui::Key::Tab)]);
            let landed = frame(Vec::new());
            let pressed = frame(vec![key(egui::Key::Enter)]);
            (landed, pressed, ctx.memory(|m| m.focused()).is_some())
        };

        let ((_, digits), (reset, _), focused) = run(true);
        assert!(
            focused && !digits,
            "marked: Tab lands on the ↺, not in the digits"
        );
        assert!(reset, "Enter on the ↺ resets");

        let ((_, digits), _, _) = run(false);
        assert!(digits, "unmarked: Tab goes straight to the digits");
    }

    /// A layer chip with a name longer than its row stays within the row, its
    /// name cut with an ellipsis; a short name is drawn whole.
    /// flip: `layer_chip` laying the name out unwrapped → fails at "within".
    #[test]
    fn a_long_layer_chip_stays_within_its_row() {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let width = |name: &str| {
            let mut w = 0.0;
            let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.set_max_width(300.0);
                let chip = LayerChip {
                    name,
                    removable: true,
                    ..Default::default()
                };
                w = layer_chip(ui, chip).resp.rect.width();
            });
            w
        };
        let long = "Pricing card / Enterprise / ".repeat(20);
        assert!(width(&long) <= 300.0, "within: {}", width(&long));
        assert!(width("Card") < 120.0);
    }

    /// A value field being typed in wears one typing edge, the row's.
    /// flip: `value_field_f64_marked` paints its own `typing_edge` again → fails at "one".
    #[test]
    fn a_typed_value_field_wears_one_typing_edge() {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let frame = |events: Vec<egui::Event>| {
            let raw = egui::RawInput {
                events,
                ..Default::default()
            };
            ctx.run_ui(raw, |ui| {
                let mut v = 4.0;
                let size = egui::vec2(120.0, CONTROL_H);
                let _ = value_field(
                    ui,
                    size,
                    Prefix::Text("X"),
                    &mut v,
                    Scrub::whole(0.5),
                    |d| d,
                );
            })
        };
        frame(Vec::new());
        frame(vec![egui::Event::Key {
            key: egui::Key::Tab,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        let out = frame(Vec::new());
        let mut edges = 0;
        let mut count = |s: &egui::Shape| {
            if let egui::Shape::Rect(r) = s
                && r.stroke.color == color::accent_700()
            {
                edges += 1;
            }
        };
        for c in &out.shapes {
            match &c.shape {
                egui::Shape::Vec(v) => v.iter().for_each(&mut count),
                s => count(s),
            }
        }
        assert_eq!(edges, 1, "one");
    }

    /// `12.5` typed into a bare or badge field over an `f32` alpha lands as 12.5:
    /// the field is handed back what it held, not the hair-off value the alpha
    /// reads back as, so egui keeps the typed decimal point.
    /// flip: `bare_drag_value_parsed` / `badge_field` skipping `hold_typed` →
    /// fails at "the decimal point survives".
    #[test]
    fn a_typed_decimal_survives_an_f32_round_trip() {
        for what in ["bare_drag_value", "badge_field"] {
            let ctx = crate::theme::test_context();
            theme::install(&ctx);
            let mut alpha = 0.0_f32;
            let mut frame = |events: Vec<egui::Event>| {
                let raw = egui::RawInput {
                    events,
                    ..Default::default()
                };
                let _ = ctx.run_ui(raw, |ui| {
                    let mut pct = f64::from(alpha) * 100.0;
                    match what {
                        "bare_drag_value" => {
                            field_row(ui, egui::vec2(120.0, CONTROL_H), |ui| {
                                bare_drag_value(ui, &mut pct, |d| {
                                    d.range(0.0..=100.0).max_decimals(0).suffix("%")
                                })
                            });
                        }
                        _ => {
                            let scrub = Scrub::whole(0.5).range(0.0..=100.0);
                            badge_field(ui, "A", 120.0, &mut pct, scrub, |d| {
                                d.max_decimals(0).suffix("%")
                            });
                        }
                    }
                    alpha = (pct / 100.0) as f32;
                });
            };
            frame(Vec::new());
            frame(vec![egui::Event::Key {
                key: egui::Key::Tab,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }]);
            for c in ["1", "2", ".", "5"] {
                frame(vec![egui::Event::Text(c.into())]);
                frame(Vec::new());
            }
            frame(vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }]);
            frame(Vec::new());
            assert!(
                (alpha - 0.125).abs() < 1e-4,
                "{what}: the decimal point survives: {alpha}"
            );
        }
    }

    /// A refused `text_field_glyph` typed in keeps the error ring and no typing
    /// edge; an accepted one wears the edge.
    /// flip: `text_field_glyph` passing `framed_row` an edge on a refused field
    /// → fails at "no typing edge over the ring".
    #[test]
    fn a_refused_glyph_field_keeps_its_ring_while_typed_in() {
        let run = |refused: bool| {
            let ctx = crate::theme::test_context();
            theme::install(&ctx);
            let frame = |events: Vec<egui::Event>| {
                let raw = egui::RawInput {
                    events,
                    ..Default::default()
                };
                ctx.run_ui(raw, |ui| {
                    let mut text = "nope".to_string();
                    let size = egui::vec2(160.0, CONTROL_H);
                    let field = GlyphField {
                        refused,
                        ..GlyphField::new("@", "")
                    };
                    let _ = text_field_glyph(ui, size, &mut text, field);
                })
            };
            frame(Vec::new());
            frame(vec![egui::Event::Key {
                key: egui::Key::Tab,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }]);
            let out = frame(Vec::new());
            let (mut edges, mut rings) = (0, 0);
            let mut count = |s: &egui::Shape| {
                if let egui::Shape::Rect(r) = s {
                    if r.stroke.color == color::accent_700() {
                        edges += 1;
                    }
                    if r.stroke == refused_stroke() {
                        rings += 1;
                    }
                }
            };
            for c in &out.shapes {
                match &c.shape {
                    egui::Shape::Vec(v) => v.iter().for_each(&mut count),
                    s => count(s),
                }
            }
            (edges, rings)
        };
        assert_eq!(
            run(false),
            (1, 0),
            "the control: focused and wearing the edge"
        );
        let (edges, rings) = run(true);
        assert_eq!(rings, 1, "the error ring");
        assert_eq!(edges, 0, "no typing edge over the ring");
    }

    /// A card floating over chrome has an opaque hairline in both themes: egui
    /// paints a frame's stroke beside its fill, so a translucent one shows the
    /// fields under a dropdown as light ticks on its edge.
    /// flip: `theme::apply` setting `window_stroke` to bare `divider()` → fails
    /// at "egui's popups".
    #[test]
    fn a_floating_cards_hairline_is_opaque() {
        use crate::theme::color::Theme;
        for theme in [Theme::Dark, Theme::Light] {
            let ctx = crate::theme::test_context();
            theme::install(&ctx);
            theme::apply(&ctx, theme);
            let window = ctx.global_style().visuals.window_stroke.color;
            for (what, c) in [
                ("egui's popups", window),
                ("menu_frame", menu_frame(MENU_PAD).stroke.color),
                ("card_frame", card_frame().stroke.color),
                ("hover_card_frame", hover_card_frame().stroke.color),
            ] {
                assert_eq!(c.a(), 255, "{what}, {theme:?}: {c:?}");
            }
        }
    }

    /// A draft lives while its field asks for it every pass, is dropped once a
    /// pass goes by unasked, whichever field asks next, and a refused one stays.
    /// flip: `Draft::live` without its missed-pass drop → fails at "dropped".
    #[test]
    fn a_draft_lives_only_while_its_field_is_drawn() {
        let ctx = crate::theme::test_context();
        let pass = |ctx: &egui::Context| {
            let _ = ctx.run_ui(Default::default(), |_| {});
        };
        let mut slot = Some(Draft::<u32>::new(&ctx, 1, "typed".into()));
        pass(&ctx);
        assert!(
            Draft::live(&mut slot, &ctx, 1).is_some(),
            "kept while drawn"
        );
        assert!(Draft::live(&mut slot, &ctx, 2).is_none(), "another key's");
        pass(&ctx);
        pass(&ctx);
        assert!(Draft::live(&mut slot, &ctx, 2).is_none());
        assert!(slot.is_none(), "dropped after a missed pass");

        let mut slot = Some(Draft::<u32>::new(&ctx, 1, "bad".into()).refuse(()));
        pass(&ctx);
        pass(&ctx);
        assert!(
            Draft::live(&mut slot, &ctx, 1).is_some(),
            "a refused one stays"
        );
    }

    /// A focused slider steps on `←`/`→` (a hundredth, a tenth with `Shift`) and keeps the focus.
    #[test]
    fn a_focused_slider_steps_on_the_arrows_and_keeps_the_focus() {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let mut value = 500.0_f64;
        let frame = |value: &mut f64, events: Vec<egui::Event>, shift: bool| {
            let mut id = None;
            let _ = ctx.run_ui(
                crate::input::with_modifiers(
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    match shift {
                        true => egui::Modifiers::SHIFT,
                        false => egui::Modifiers::NONE,
                    },
                ),
                |ui| {
                    let resp = ui.horizontal(|ui| {
                        let resp = slider(ui, 200.0, value, 100.0..=900.0);
                        // A neighbour to the right, for egui's arrow walk to reach.
                        let _ = field_button(ui, icon::X, 28.0, FieldButton::Off);
                        resp
                    });
                    id = Some(resp.inner.id);
                },
            );
            id.expect("drawn")
        };
        let right = |shift: bool| egui::Event::Key {
            key: egui::Key::ArrowRight,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: match shift {
                true => egui::Modifiers::SHIFT,
                false => egui::Modifiers::NONE,
            },
        };
        let slider_id = frame(&mut value, Vec::new(), false);
        ctx.memory_mut(|m| m.request_focus(slider_id));
        frame(&mut value, Vec::new(), false);
        frame(&mut value, vec![right(false)], false);
        frame(&mut value, vec![right(true)], true);
        frame(&mut value, Vec::new(), false);
        assert_eq!(value, 588.0, "8 for →, 80 for Shift+→ over a range of 800");
        assert_eq!(
            ctx.memory(|m| m.focused()),
            Some(slider_id),
            "the arrows stayed its"
        );
    }

    /// `Shift+F10` on a focused slider is a right-click, which moves no value.
    /// flip: `primary_press_pos` returns any button's position → fails at "unmoved".
    #[test]
    fn shift_f10_on_a_focused_slider_leaves_its_value() {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let mut value = 100.0_f64;
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let frame = |value: &mut f64, mut raw: egui::RawInput| {
            raw.screen_rect = Some(screen);
            let mut out = None;
            let _ = ctx.run_ui(raw, |ui| {
                let resp = slider(ui, 200.0, value, 100.0..=900.0);
                out = Some((resp.id, resp.secondary_clicked()));
            });
            out.expect("drawn")
        };
        let (id, _) = frame(&mut value, Default::default());
        ctx.memory_mut(|m| m.request_focus(id));
        frame(&mut value, Default::default());
        let mut raw = crate::input::with_modifiers(
            egui::RawInput {
                events: vec![egui::Event::Key {
                    key: egui::Key::F10,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::SHIFT,
                }],
                ..Default::default()
            },
            egui::Modifiers::SHIFT,
        );
        menu_key_as_right_click(&ctx, &mut raw);
        let (_, right) = frame(&mut value, raw);
        assert!(right, "the key reached the slider as a right-click");
        assert_eq!(value, 100.0, "unmoved");
    }

    /// `Alt+↓` on a focused split button opens its choices, as its caret does; `↓`
    /// alone does not.
    /// flip: `split_button` dropping `|| alt_down` → fails at "Alt+↓ opens".
    #[test]
    fn alt_down_on_a_focused_split_button_opens_its_choices() {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let frame = |events: Vec<egui::Event>, alt: bool| {
            let mut out = None;
            let raw = crate::input::with_modifiers(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                match alt {
                    true => egui::Modifiers::ALT,
                    false => egui::Modifiers::NONE,
                },
            );
            let _ = ctx.run_ui(raw, |ui| {
                let b = split_button(ui, "Merge", CONTROL_H, true);
                out = Some((b.resp.id, b.caret));
            });
            out.expect("drawn")
        };
        let down = |alt: bool| egui::Event::Key {
            key: egui::Key::ArrowDown,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: match alt {
                true => egui::Modifiers::ALT,
                false => egui::Modifiers::NONE,
            },
        };
        let (id, _) = frame(Vec::new(), false);
        ctx.memory_mut(|m| m.request_focus(id));
        frame(Vec::new(), false);
        assert!(!frame(vec![down(false)], false).1, "↓ alone does not");
        ctx.memory_mut(|m| m.request_focus(id));
        frame(Vec::new(), false);
        assert!(frame(vec![down(true)], true).1, "Alt+↓ opens");
    }

    /// A scroll area of tab stops brings the control `Tab` reaches into view, once:
    /// scrolled away again, the focused control is left where the person put it.
    /// flip: `keep_focus_in_view` without its once-per-focus check → fails at "left
    /// where it was scrolled".
    #[test]
    fn a_tabbed_to_control_is_scrolled_into_view_once() {
        let mut f = Fixture::new();
        let frame = |f: &mut Fixture, events: Vec<egui::Event>, offset: Option<f32>| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, 600.0),
                )),
                events,
                ..Default::default()
            };
            let mut at = 0.0;
            let _ = f.ctx.run_ui(input, |ui| {
                let _focus = KeyboardFocus::begin(ui.ctx(), false);
                let mut area = egui::ScrollArea::vertical().max_height(100.0);
                if let Some(y) = offset {
                    area = area.vertical_scroll_offset(y);
                }
                at = area
                    .show(ui, |ui| {
                        for _ in 0..12 {
                            let _ = field_button(ui, icon::X, 28.0, FieldButton::Off);
                        }
                        keep_focus_in_view(ui);
                    })
                    .state
                    .clamped_offset()
                    .y;
            });
            at
        };
        frame(&mut f, Vec::new(), None);
        for _ in 0..12 {
            frame(&mut f, tab(false), None);
            frame(&mut f, Vec::new(), None);
        }
        let moved = frame(&mut f, Vec::new(), None);
        assert!(f.focused().is_some(), "the fixture: Tab reached the list");
        assert!(moved > 200.0, "scrolled to the last: {moved}");
        frame(&mut f, Vec::new(), Some(0.0));
        frame(&mut f, Vec::new(), None);
        let back = frame(&mut f, Vec::new(), None);
        assert_eq!(back, 0.0, "left where it was scrolled");
    }

    /// `Shift+F10` on a focused button is a right-click on it, and the ring stays.
    /// flip: `menu_key_as_right_click` returns before the splice → fails at "a
    /// right-click".
    #[test]
    fn shift_f10_right_clicks_the_focused_control() {
        let mut f = Fixture::new();
        f.idle(true);
        f.frame(tab(false), true, false);
        f.idle(true);
        assert_eq!(
            f.focused(),
            Some(f.popover[0]),
            "the fixture focuses a button"
        );
        let mut raw = crate::input::with_modifiers(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, 600.0),
                )),
                events: vec![egui::Event::Key {
                    key: egui::Key::F10,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::SHIFT,
                }],
                ..Default::default()
            },
            egui::Modifiers::SHIFT,
        );
        menu_key_as_right_click(&f.ctx, &mut raw);
        let mut right = false;
        let out = f.ctx.run_ui(raw, |ui| {
            let _focus = KeyboardFocus::begin(ui.ctx(), false);
            egui::Area::new(egui::Id::unique("popover"))
                .order(egui::Order::Foreground)
                .fixed_pos(egui::pos2(400.0, 100.0))
                .show(ui.ctx(), |ui| {
                    hold_tab(ui);
                    right = field_button(ui, icon::X, 28.0, FieldButton::Off).secondary_clicked();
                    for _ in 0..2 {
                        let _ = field_button(ui, icon::X, 28.0, FieldButton::Off);
                    }
                });
        });
        f.shapes = out.shapes;
        assert!(right, "a right-click on the focused button");
        assert!(
            focus_visible(&f.ctx),
            "and the keyed press left the ring up"
        );
    }
}

#[cfg(test)]
mod prefix_tests {
    use super::*;

    /// No `Prefix::Text` outside this file holds a lowercase letter: a word is a
    /// `Prefix::Label`, drawn at the unit's size. `ui.rs` itself is skipped, as
    /// its tests drive a long word through `Text` on purpose.
    /// flip: `Prefix::Text("Delay")` back in `prototype.rs` → fails at "is a word".
    #[test]
    fn a_word_prefix_is_a_label() {
        fn scan(dir: &std::path::Path, bad: &mut Vec<String>) {
            for entry in std::fs::read_dir(dir).expect("src reads") {
                let path = entry.expect("entry").path();
                if path.is_dir() {
                    scan(&path, bad);
                    continue;
                }
                if path.extension().is_none_or(|e| e != "rs") || path.ends_with("ui.rs") {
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

    /// A well band keeps its id when the bands before it change in number, so a
    /// drag whose preview rewraps the stand-ins stays on the band it grabbed.
    /// flip: `flow_well` keying a band by its place in the list → fails at "the
    /// same band".
    #[test]
    fn a_well_bands_id_follows_its_key() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let band = |key, x: f32| {
            let r = egui::Rect::from_min_size(egui::pos2(x, 0.0), egui::vec2(6.0, 40.0));
            WellBand {
                shown: r,
                hit: r,
                tinted: false,
                vertical: false,
                tip: String::new(),
                live: true,
                key,
            }
        };
        let tips: [String; 9] = Default::default();
        let ids = |bands: &[WellBand]| {
            let mut out = Vec::new();
            let _ = ctx.run_ui(Default::default(), |ui| {
                let w = flow_well(
                    ui,
                    FlowWell {
                        size: egui::vec2(120.0, 60.0),
                        kids: &[],
                        ghosts: &[],
                        faded: false,
                        dots: Default::default(),
                        dot_tips: &tips,
                        dot_inset: 4.0,
                        screen: None,
                        bands,
                        mark: None,
                        tip: "",
                    },
                );
                out = w.bands.iter().map(|r| r.id).collect();
            });
            out
        };
        let before = ids(&[band((1, 0), 10.0), band((1, 1), 30.0)]);
        let after = ids(&[band((2, 0), 50.0), band((1, 0), 10.0), band((1, 1), 30.0)]);
        assert_eq!(before[1], after[2], "the same band");
    }

    /// A child overflowing its parent's well hatches only inside the well.
    /// flip: `hatch` clipping to the child alone (`ui.painter_at`) → fails at
    /// "inside the well".
    #[test]
    fn a_parent_wells_hatching_stays_in_the_well() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let size = egui::vec2(200.0, 60.0);
        let kid = egui::Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(80.0, 180.0));
        let mut well = egui::Rect::NOTHING;
        let out = ctx.run_ui(Default::default(), |ui| {
            let r = parent_well(
                ui,
                size,
                &[WellKid {
                    rect: kid,
                    lit: true,
                    grown: Some(kid),
                    squeezed: false,
                }],
                false,
                "",
            );
            well = r.rect;
        });
        let lines: Vec<_> = out
            .shapes
            .iter()
            .filter(|c| matches!(c.shape, egui::Shape::LineSegment { .. }))
            .collect();
        assert!(!lines.is_empty(), "the fixture hatches");
        for c in lines {
            assert!(
                well.expand(0.5).contains_rect(c.clip_rect),
                "inside the well: {:?} in {well:?}",
                c.clip_rect
            );
        }
    }

    /// A track map's grid keeps its id when it moves on screen, as a scroll mid-drag
    /// moves it, so egui keeps the drag.
    /// flip: `track_map` salting its id with its screen position → fails at "the
    /// same id".
    #[test]
    fn a_track_maps_id_does_not_follow_its_place() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let tracks = [MapTrack {
            start: 0.0,
            end: 40.0,
            implicit: false,
        }];
        let id_at = |above: f32| {
            let mut id = None;
            let _ = ctx.run_ui(Default::default(), |ui| {
                ui.add_space(above);
                let out = track_map(
                    ui,
                    TrackMap {
                        size: egui::vec2(120.0, 80.0),
                        edge: egui::vec2(20.0, 20.0),
                        columns: &tracks,
                        rows: &tracks,
                        column_chips: &[],
                        row_chips: &[],
                        areas: &[],
                        painting: false,
                        kids: &[],
                        faded: false,
                        drags: true,
                        tip: "",
                        mark: None,
                    },
                );
                id = Some(out.resp.id);
            });
            id.expect("drawn")
        };
        assert_eq!(id_at(0.0), id_at(40.0), "the same id");
    }

    /// `code_editor` works its inks out once per text, not on every frame, and
    /// again when the text changes.
    /// flip: the layouter calling `inks` without its cache → fails at "kept".
    #[test]
    fn code_inks_are_worked_out_once_per_text() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let calls = std::cell::Cell::new(0);
        let inks = |_: &str| {
            calls.set(calls.get() + 1);
            CodeInks::new()
        };
        let mut text = "local a = 1".to_string();
        let id = egui::Id::unique("ink-cache");
        for _ in 0..3 {
            let _ = ctx.run_ui(Default::default(), |ui| {
                code_editor(ui, id, &mut text, &inks, &[], false);
            });
        }
        assert_eq!(calls.get(), 1, "kept");
        text.push_str("\nlocal b = 2");
        let _ = ctx.run_ui(Default::default(), |ui| {
            code_editor(ui, id, &mut text, &inks, &[], false);
        });
        assert_eq!(calls.get(), 2, "a new text is inked again");
    }

    /// `code_editor` shifts its rows once per laid-out text and keeps the
    /// result, rather than copying the whole galley every frame; a new text is
    /// shifted again, once.
    /// flip: the layouter shifting a copy without its kept galley → fails at
    /// "the same galley".
    #[test]
    fn code_rows_are_shifted_once_per_text() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let mut text = "local a = 1\nprint(a)".repeat(50);
        let id = egui::Id::unique("galley-kept");
        let frame = |text: &mut String| {
            let mut laid = None;
            let _ = ctx.run_ui(Default::default(), |ui| {
                laid = Some(code_editor(ui, id, text, &|_| CodeInks::new(), &[], true).galley);
            });
            laid.expect("laid out")
        };
        let _ = frame(&mut text);
        let (a, b) = (frame(&mut text), frame(&mut text));
        assert!(std::sync::Arc::ptr_eq(&a, &b), "the same galley");
        assert_eq!(
            a.pos_from_cursor(egui::text::CCursor::new(14)).height(),
            CODE_ROW_H,
            "still shifted"
        );
        text.push('x');
        let c = frame(&mut text);
        assert!(!std::sync::Arc::ptr_eq(&b, &c), "a new text, a new galley");
        assert!(c.text().ends_with('x'));
    }

    /// A code row is the caret's height, centred on its ink within its line,
    /// so a press anywhere over a line's ink, or in the air nearer it, lands on
    /// that line.
    /// flip: `code_editor` keeping egui's rows (whole line, ink at the top) →
    /// fails at "the caret's height".
    #[test]
    fn a_code_row_is_centred_on_its_ink() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let mut text = "local a = 1\nlocal b = 2\nprint(a)".to_string();
        let mut laid = None;
        let _ = ctx.run_ui(Default::default(), |ui| {
            let out = code_editor(
                ui,
                egui::Id::unique("rows"),
                &mut text,
                &|_| CodeInks::new(),
                &[],
                true,
            );
            laid = Some(out.galley);
        });
        let galley = laid.expect("laid out");
        let caret = galley.pos_from_cursor(egui::text::CCursor::new(14));
        assert_eq!(caret.height(), CODE_ROW_H, "the caret's height");
        for (i, placed) in galley.rows.iter().enumerate() {
            let line = i as f32 * CODE_LINE_H;
            // The font's own box (`logical_rect` is the line's height).
            let g = &placed.row.glyphs[0];
            let top = placed.pos.y + g.pos.y - g.font_ascent;
            let ink = egui::Rect::from_x_y_ranges(0.0..=1.0, top..=top + g.font_height);
            let (above, below) = (ink.top() - line, line + CODE_LINE_H - ink.bottom());
            assert!(
                (above - below).abs() <= 1.5,
                "row {i}'s ink centred: {above} vs {below}"
            );
            // Just over the ink, and in the air under the line's middle.
            for y in [ink.top() - 1.0, line + CODE_LINE_H * 0.85] {
                let c = galley.cursor_from_pos(egui::vec2(4.0, y)).index.0;
                let row = text.chars().take(c).filter(|ch| *ch == '\n').count();
                assert_eq!(row, i, "a press at y {y} lands on line {i}");
            }
        }
    }

    /// Each gutter number sits on its code line's baseline.
    /// flip: the numbers centred on the row (`lift` ignored, `top` the row's
    /// centre less half a number) → fails at "on the code's baseline".
    #[test]
    fn gutter_numbers_sit_on_their_lines_baseline() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let mut text = "local a = 1\nlocal b = 2\nprint(a)".to_string();
        let id = egui::Id::unique("gutter-baseline");
        let out = ctx.run_ui(Default::default(), |ui| {
            code_editor(ui, id, &mut text, &|_| CodeInks::new(), &[], true);
        });
        // A text shape's baselines, each row's first glyph, in screen points.
        let baselines = |t: &egui::epaint::TextShape| -> Vec<f32> {
            t.galley
                .rows
                .iter()
                .filter_map(|r| r.row.glyphs.first().map(|g| t.pos.y + r.pos.y + g.pos.y))
                .collect()
        };
        let mut code = Vec::new();
        let mut numbers = Vec::new();
        for c in &out.shapes {
            if let egui::Shape::Text(t) = &c.shape {
                match t.galley.text() {
                    "1" | "2" | "3" => numbers.extend(baselines(t)),
                    s if s.starts_with("local") => code = baselines(t),
                    _ => {}
                }
            }
        }
        assert_eq!(code.len(), 3, "the fixture drew three code lines");
        assert_eq!(numbers.len(), 3, "and three numbers");
        for (c, n) in code.iter().zip(&numbers) {
            assert!((c - n).abs() < 0.51, "on the code's baseline: {c} vs {n}");
        }
    }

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

    /// `hex_of` writes six digits and never a hash or the alpha.
    #[test]
    fn hex_of_writes_six_digits() {
        let c = mastik_core::peniko::Color::from_rgba8(0x6D, 0x8C, 0xD9, 0x80);
        assert_eq!(hex_of(c), "6D8CD9");
    }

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

    /// `Color -> Hsv -> Color` is the identity at 8-bit precision, low alpha included.
    #[test]
    fn hsv_round_trips_every_colour_exactly() {
        use mastik_core::peniko::Color;
        for c in [
            Color::from_rgba8(0x6D, 0x8C, 0xD9, 0xFF),
            Color::from_rgba8(0x6D, 0x8C, 0xD9, 0x40),
            Color::from_rgba8(0x6D, 0x8C, 0xD9, 0x01),
            Color::from_rgba8(0, 0, 0, 0xFF),
            Color::from_rgba8(0xFF, 0xFF, 0xFF, 0xFF),
            Color::from_rgba8(0xFF, 0, 0, 0xFF),
            Color::from_rgba8(0, 0xFF, 0, 0x80),
            Color::from_rgba8(0, 0, 0xFF, 0x80),
            Color::from_rgba8(0x80, 0x80, 0x80, 0x80),
            Color::from_rgba8(0x12, 0x34, 0x56, 0x78),
        ] {
            let back = Hsv::from_color(c).to_color();
            let (a, b) = (c.to_rgba8().to_u8_array(), back.to_rgba8().to_u8_array());
            assert_eq!(a, b, "{a:?} -> {b:?}");
        }
    }

    /// The corner mask stays inside the box it rounds (a mitred tangent vertex once spiked out).
    #[test]
    fn the_corner_mask_never_paints_outside_its_rect() {
        let rect = egui::Rect::from_min_size(egui::pos2(100.0, 100.0), egui::vec2(14.0, 14.0));
        let mut tess = egui::epaint::tessellator::Tessellator::new(
            1.0,
            egui::epaint::TessellationOptions::default(),
            [16, 16],
            vec![],
        );
        let mask = corner_mask(rect, 4.0, egui::Color32::RED);
        assert!(!mask.indices.is_empty(), "the mask covered nothing");

        let mut out = egui::epaint::Mesh::default();
        tess.tessellate_shape(egui::Shape::mesh(mask), &mut out);
        for v in &out.vertices {
            assert!(
                rect.distance_to_pos(v.pos) <= 0.01,
                "mask vertex {:?} escaped {rect:?}",
                v.pos
            );
        }
    }

    /// A grey keeps the hue it is given, so saturating it does not jump to red.
    #[test]
    fn a_grey_keeps_whatever_hue_it_is_given() {
        let c = Hsv::new(0.6, 0.0, 0.5, 1.0).to_color();
        assert_eq!(Hsv::from_color(c).s, 0.0);
        let saturated = Hsv::new(0.6, 1.0, 0.5, 1.0).to_color();
        assert!((Hsv::from_color(saturated).h - 0.6).abs() < 1e-5);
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

    fn press(pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        }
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

    /// A popover card of a `fit_scroll` list and a footer row shrinks with its
    /// list and grows back: the kit update popover's folds.
    /// flip: `footer_row_noted` laid in `with_layout` (the height left) → fails
    /// at "shrinks".
    #[test]
    fn a_fitted_popover_shrinks_and_grows_with_its_list() {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let card = |rows: usize| {
            let mut h = 0.0;
            for _ in 0..4 {
                let _ = ctx.run_ui(Default::default(), |ui| {
                    h = egui::Area::new(egui::Id::unique("fit-card"))
                        .fixed_pos(egui::pos2(10.0, 10.0))
                        .show(ui.ctx(), |ui| {
                            menu_frame(POPOVER_PAD).show(ui, |ui| {
                                ui.set_width(300.0);
                                fit_scroll(ui, "fit-list", 400.0, |ui| {
                                    for _ in 0..rows {
                                        ui.allocate_exact_size(
                                            egui::vec2(300.0, MENU_ROW_H),
                                            egui::Sense::hover(),
                                        );
                                    }
                                });
                                let buttons = [("Later", FieldButton::Off)];
                                crate::ui::footer_row(ui, &buttons);
                            });
                        })
                        .response
                        .rect
                        .height();
                });
            }
            h
        };
        let tall = card(10);
        let short = card(2);
        assert!(
            short < tall - 7.0 * MENU_ROW_H,
            "shrinks: {short:.1} after {tall:.1}"
        );
        let again = card(10);
        assert!(
            (again - tall).abs() < 1.0,
            "grows back: {again:.1}, was {tall:.1}"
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

#[cfg(test)]
mod head_tests {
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

    /// Disabled is one ink however reached, and it clears both "switched off" tiers by `MARGIN` levels.
    #[test]
    fn unavailable_and_switched_off_are_different_greys() {
        const OFF_HIDDEN_ROW: u8 = 95; // HIDDEN_OPACITY (0.6) over muted()
        const OFF_LAYER_ROW: u8 = 102; // layers.rs, absolute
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

    /// Alpha the corner mask of a `swatch` was painted at, if one was; the mask uses the ground colour.
    fn mask_alpha(out: &egui::FullOutput, bg: egui::Color32) -> Option<u8> {
        out.shapes.iter().find_map(|c| match &c.shape {
            egui::Shape::Mesh(m) => m
                .vertices
                .iter()
                .find(|v| {
                    let (a, b) = (v.color.to_srgba_unmultiplied(), bg.to_srgba_unmultiplied());
                    a[0..3] == b[0..3]
                })
                .map(|v| v.color.a()),
            _ => None,
        })
    }

    /// A dimmed row fades but its swatch's corner mask stays opaque (`set_opacity(1.0)` escapes the enclosing `multiply_opacity`).
    #[test]
    fn a_dimmed_row_fades_everything_but_the_swatch() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});

        let chip = egui::Color32::from_rgb(0xEB, 0x6E, 0x5A);
        let draw = |escape: bool| {
            ctx.run_ui(Default::default(), |ui| {
                ui.scope(|ui| {
                    ui.multiply_opacity(0.7);
                    ui.scope(|ui| {
                        if escape {
                            ui.set_opacity(1.0);
                        }
                        swatch(ui, 16.0, color::field(), Swatch::Solid(chip));
                    });
                });
            })
        };

        let faded = mask_alpha(&draw(false), color::field()).expect("a corner mask, faded");
        let kept = mask_alpha(&draw(true), color::field()).expect("a corner mask, escaped");
        assert!(
            faded < 255,
            "the dim did nothing, so this test proves nothing: mask alpha {faded}"
        );
        assert_eq!(
            kept, 255,
            "the swatch's corner mask must stay opaque inside a dimmed row"
        );
    }
}

#[cfg(test)]
mod swatch_hairline_tests {
    use super::*;

    /// One swatch's frame in the dark theme, plus the rect it allocated.
    fn draw(chip: egui::Color32) -> (egui::FullOutput, egui::Rect) {
        draw_in(chip, crate::theme::color::Theme::Dark)
    }

    /// One swatch's frame in `theme`, plus the rect it allocated.
    fn draw_in(
        chip: egui::Color32,
        theme: crate::theme::color::Theme,
    ) -> (egui::FullOutput, egui::Rect) {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        crate::theme::apply(&ctx, theme);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let mut rect = egui::Rect::NOTHING;
        let out = ctx.run_ui(Default::default(), |ui| {
            rect = swatch(ui, 16.0, color::field(), Swatch::Solid(chip)).rect;
        });
        (out, rect)
    }

    /// The chip's hairline (the only stroked rect) and its index in the frame.
    fn hairline(out: &egui::FullOutput) -> (usize, &egui::epaint::RectShape) {
        let mut found = out
            .shapes
            .iter()
            .enumerate()
            .filter_map(|(i, c)| match &c.shape {
                egui::Shape::Rect(r) if r.stroke.width > 0.0 => Some((i, r)),
                _ => None,
            });
        let one = found.next().expect("the chip's hairline: a stroked rect");
        assert!(found.next().is_none(), "expected exactly one stroked rect");
        one
    }

    /// `top` composited over an opaque `under`, in gamma space (the GPU blends linearly).
    fn over(top: egui::Color32, under: egui::Color32) -> egui::Color32 {
        let (t, u) = (top.to_srgba_unmultiplied(), under.to_srgba_unmultiplied());
        let a = t[3] as f32 / 255.0;
        let mix = |i: usize| (t[i] as f32 * a + u[i] as f32 * (1.0 - a)).round() as u8;
        egui::Color32::from_rgb(mix(0), mix(1), mix(2))
    }

    /// The largest per-channel gap between two opaque colours, in 8-bit levels.
    fn apart(a: egui::Color32, b: egui::Color32) -> i32 {
        (0..3)
            .map(|i| {
                (a.to_srgba_unmultiplied()[i] as i32 - b.to_srgba_unmultiplied()[i] as i32).abs()
            })
            .max()
            .unwrap()
    }

    /// A chip the colour of its row stays visible in both themes: `2F2F2F` and
    /// black (which sets `MARGIN`) on the dark field, white and `F1F1F2` on the
    /// light one.
    ///
    /// flip: `from_black_alpha(76)` for the dark hairline → fails the margin on the
    /// `2F2F2F` chip; `from_white_alpha(76)` for the light one → fails on white.
    #[test]
    fn a_chip_the_colour_of_its_row_is_still_visible() {
        use crate::theme::color::Theme;
        const MARGIN: i32 = 25;
        for (theme, name, chip) in [
            (
                Theme::Dark,
                "the reported 2F2F2F",
                egui::Color32::from_rgb(0x2F, 0x2F, 0x2F),
            ),
            (Theme::Dark, "black", egui::Color32::BLACK),
            (Theme::Light, "white", egui::Color32::WHITE),
            (
                Theme::Light,
                "the light field's F1F1F2",
                egui::Color32::from_rgb(0xF1, 0xF1, 0xF2),
            ),
        ] {
            let (out, _) = draw_in(chip, theme);
            let (_, line) = hairline(&out);
            let edge = over(line.stroke.color, chip);
            assert!(
                apart(edge, color::field()) >= MARGIN,
                "{theme:?}, {name}: the chip's edge composites to {edge:?}, only {} levels \
                 from the row's own {:?} — the chip reads as a hole in the row",
                apart(edge, color::field()),
                color::field(),
            );
        }
    }

    /// The hairline is painted after the corner mask (or the mask bites it) and stays inside the chip's rect.
    #[test]
    fn the_hairline_goes_over_the_mask_and_does_not_grow_the_chip() {
        let (out, rect) = draw(egui::Color32::from_rgb(0xEB, 0x6E, 0x5A));
        let mask = out
            .shapes
            .iter()
            .position(|c| matches!(c.shape, egui::Shape::Mesh(_)))
            .expect("the corner mask");
        let (at, line) = hairline(&out);
        assert!(
            at > mask,
            "the hairline is painted at {at} and the corner mask at {mask}, \
             so the mask bites four pieces out of it"
        );
        let grew = egui::Shape::Rect(line.clone()).visual_bounding_rect();
        assert!(
            grew.min.x >= rect.min.x && grew.max.x <= rect.max.x,
            "the hairline reaches {grew:?}, outside the {rect:?} the chip allocated"
        );
    }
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
mod transform_row_tests {
    use super::*;

    /// The inspector card's content width: a 284px card less `CARD_MARGIN_X` either side.
    const CARD: f32 = 284.0 - CARD_MARGIN_X * 2.0;
    const GAP: f32 = 7.0;
    const H: f32 = 28.0;

    /// Every field ground laid out by `body`, left to right.
    fn grounds(mut body: impl FnMut(&mut egui::Ui)) -> Vec<egui::Rect> {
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
mod scrub_tests {
    use super::*;
    use crate::theme::icon;

    /// Drags `dx` horizontally from the prefix or the digits and returns the resulting value.
    fn drag(scrub: Scrub, start_in_prefix: bool, dx: f32) -> f64 {
        drag_in_steps(scrub, start_in_prefix, dx, 1)
    }

    /// `drag`, with the travel split over `steps` passes, as a slow hand delivers it.
    fn drag_in_steps(scrub: Scrub, start_in_prefix: bool, dx: f32, steps: u32) -> f64 {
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
        field(&ctx, Vec::new());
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
mod ramp_tests {
    //! The gradient chip against the gradient on the page.

    use super::*;

    /// The ramp mesh's columns, as `(x, colour)` in build order.
    fn columns(ctx: &egui::Context, stops: &[(f32, egui::Color32)]) -> Vec<(f32, egui::Color32)> {
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(100.0, 20.0));
        let out = ctx.run_ui(Default::default(), |ui| {
            paint_ramp(ui.painter(), rect, stops);
        });
        out.shapes
            .into_iter()
            .filter_map(|c| match c.shape {
                egui::Shape::Mesh(m) => Some(m),
                _ => None,
            })
            .flat_map(|m| {
                m.vertices
                    .iter()
                    .map(|v| (v.pos.x, v.color))
                    .collect::<Vec<_>>()
            })
            // Two vertices per column, top and bottom, so every second one.
            .step_by(2)
            .collect()
    }

    /// A descending stop list is clamped as the canvas clamps it (columns never walk backwards, the first stop's colour fills the box).
    ///
    /// flip: dropping the `monotonic_offset` call → fails the non-decreasing assertion (`0` after `100`).
    #[test]
    fn a_descending_ramp_is_clamped_the_way_the_canvas_clamps_it() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let (red, blue) = (
            egui::Color32::from_rgb(255, 0, 0),
            egui::Color32::from_rgb(0, 0, 255),
        );

        let up = columns(&ctx, &[(0.0, blue), (1.0, red)]);
        assert_eq!(up.len(), 4, "two ends plus a column per stop: {up:?}");
        assert_eq!(
            up.iter().map(|c| c.0).collect::<Vec<_>>(),
            vec![0.0, 0.0, 100.0, 100.0]
        );
        assert_eq!((up[0].1, up[3].1), (blue, red), "blue at the left: {up:?}");

        let down = columns(&ctx, &[(1.0, red), (0.0, blue)]);
        assert!(
            down.windows(2).all(|w| w[0].0 <= w[1].0 + 1e-6),
            "the columns must not walk backwards: {down:?}"
        );
        assert_eq!(
            down[0].1, red,
            "SVG corrects the second offset up to the first, so the ramp is the \
             first stop's colour across the box: {down:?}"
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

#[cfg(test)]
mod segmented_disabled_tests {
    //! What a disabled segmented cell claims.

    use super::*;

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
mod hairline_weight_tests {
    //! A menu separator's rule keeps its weight as the display scale rises.

    use super::*;

    /// The height `menu_sep` paints, in points, at `ppp`.
    fn painted_rule(ppp: f32) -> f32 {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        ctx.set_pixels_per_point(ppp);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let out = ctx.run_ui(Default::default(), |ui| {
            ui.set_max_width(200.0);
            menu_sep(ui);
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
mod picture_swatch_tests {
    //! A picture chip is drawn at the brush's own alpha.

    use super::*;

    /// The vertex colour of each textured mesh a chip paints (callers assert exactly one).
    fn chip_tint(ctx: &egui::Context, alpha: f32) -> Vec<egui::Color32> {
        let out = ctx.run_ui(Default::default(), |ui| {
            // Built inside: `run_ui` takes an `FnMut` and `Swatch` is not `Copy`.
            swatch(
                ui,
                16.0,
                egui::Color32::BLACK,
                Swatch::Picture {
                    id: picture(),
                    alpha,
                },
            );
        });
        out.shapes
            .into_iter()
            .filter_map(|c| match c.shape {
                egui::Shape::Mesh(m) if m.texture_id != egui::TextureId::default() => {
                    Some(m.vertices.first().map(|v| v.color).unwrap_or_default())
                }
                _ => None,
            })
            .collect()
    }

    /// A texture id that is not the font atlas, so `chip_tint` can tell the chip's mesh from glyphs.
    fn picture() -> egui::TextureId {
        egui::TextureId::User(7)
    }

    /// A 30% picture fill draws a fainter chip than an opaque one, whose tint is the identity `WHITE`.
    #[test]
    fn a_faded_picture_chip_is_drawn_faded() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});

        let opaque = chip_tint(&ctx, 1.0);
        assert_eq!(opaque.len(), 1, "one textured mesh, which is the picture");
        assert_eq!(
            opaque[0],
            egui::Color32::WHITE,
            "an opaque picture keeps image's identity multiplier — a chip drawn in \
             any other colour is a photograph in one hue"
        );

        let faint = chip_tint(&ctx, 0.3);
        assert_eq!(faint.len(), 1);
        assert_ne!(
            faint[0],
            egui::Color32::WHITE,
            "a 30% image fill drew an opaque chip — the defect this test is for"
        );
        assert!(
            faint[0].a() < opaque[0].a(),
            "and it has to be fainter than the opaque one, not merely different \
             ({} vs {})",
            faint[0].a(),
            opaque[0].a()
        );
    }

    /// The chip tint is a grey multiplier (r = g = b), so the picture keeps its hues.
    #[test]
    fn the_chip_tint_stays_grey_so_the_picture_keeps_its_hues() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let t = chip_tint(&ctx, 0.4)[0];
        assert_eq!(
            (t.r(), t.g()),
            (t.g(), t.b()),
            "r = g = b, or the chip is tinting the photograph rather than fading it"
        );
    }
}

#[cfg(test)]
mod double_click_tests {
    //! `ui::double_clicked`'s counting, with egui's own answer beside it as the control.

    use super::double_clicked;

    const AREA: egui::Rect = egui::Rect {
        min: egui::Pos2::ZERO,
        max: egui::Pos2::new(400.0, 300.0),
    };

    /// One pass with `events` over a widget covering the area: ours, then egui's `Response::double_clicked`.
    fn pass(ctx: &egui::Context, events: Vec<egui::Event>) -> (bool, bool) {
        let mut out = (false, false);
        let _ = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(AREA),
                events,
                ..Default::default()
            },
            |ui| {
                let resp = ui.interact(AREA, egui::Id::unique("probe"), egui::Sense::click());
                out = (double_clicked(ui, &resp), resp.double_clicked());
            },
        );
        out
    }

    /// A click at `at`, a pass per event; what the release pass answered.
    fn click(ctx: &egui::Context, at: egui::Pos2) -> (bool, bool) {
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        pass(ctx, vec![egui::Event::PointerMoved(at)]);
        pass(ctx, vec![button(true)]);
        pass(ctx, vec![button(false)])
    }

    /// A double is the click before, near and soon; a third click is single, and a click then a fast pair elsewhere is a double (egui says no).
    ///
    /// flip: dropping the `!l.double` term from the chain → fails "a third click on one spot is a single one".
    #[test]
    fn a_double_click_is_the_click_before_near_and_soon() {
        let ctx = crate::theme::test_context();
        let _ = ctx.run_ui(Default::default(), |_| {});
        pass(&ctx, Vec::new());
        let (a, b) = (egui::pos2(50.0, 50.0), egui::pos2(300.0, 200.0));
        assert!(!click(&ctx, a).0, "a first click is a single one");
        assert_eq!(
            click(&ctx, a),
            (true, true),
            "a fast second on the spot is a double"
        );
        assert!(
            !click(&ctx, a).0,
            "a third click on one spot is a single one"
        );
        assert!(click(&ctx, a).0, "and a fourth starts the next double");

        // Clear of every window, then a click at A and a fast pair at B.
        for _ in 0..60 {
            pass(&ctx, Vec::new());
        }
        click(&ctx, a);
        assert!(!click(&ctx, b).0, "a click elsewhere starts a fresh chain");
        assert_eq!(
            click(&ctx, b),
            (true, false),
            "the pair at B is a double — and egui, counting it a triple off the click \
             at A, says no: the quirk this function exists for"
        );

        // Slower than the delay: two singles.
        for _ in 0..60 {
            pass(&ctx, Vec::new());
        }
        click(&ctx, a);
        for _ in 0..30 {
            pass(&ctx, Vec::new());
        }
        assert!(!click(&ctx, a).0, "half a second apart is two clicks");
    }
}

#[cfg(test)]
mod stroke_glyph_tests {
    use super::*;
    use mastik_core::kurbo::{Cap, Join};

    /// The ink `g` lays down drawn in its own box at the origin, as rects.
    fn ink(g: StrokeGlyph<'_>) -> (egui::Rect, Vec<egui::Rect>) {
        let ctx = crate::theme::test_context();
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, g.size());
        let out = ctx.run_ui(Default::default(), |ui| {
            stroke_glyph(ui.painter(), rect, g, egui::Color32::WHITE);
        });
        let parts = out
            .shapes
            .iter()
            .map(|c| c.shape.visual_bounding_rect())
            .filter(|r| r.is_positive())
            .collect();
        (rect, parts)
    }

    fn reach(parts: &[egui::Rect]) -> egui::Rect {
        parts.iter().fold(egui::Rect::NOTHING, |a, r| a.union(*r))
    }

    /// Every cap, join and position glyph stays in its box; a square cap reaches
    /// past a round one; a bevelled corner stops below a round one, which stops
    /// below a mitre's point.
    ///
    /// flip: `glyph_cap` extending a square cap by `h` → fails at "square outruns round"
    #[test]
    fn the_glyphs_stay_in_their_box_and_tell_their_kinds_apart() {
        for at_end in [false, true] {
            let tip = |cap| {
                let (rect, parts) = ink(StrokeGlyph::Cap { cap, at_end });
                let r = reach(&parts);
                assert!(rect.expand(0.5).contains_rect(r), "{cap:?} in its box");
                match at_end {
                    true => r.right(),
                    false => -r.left(),
                }
            };
            assert!(
                tip(Cap::Square) > tip(Cap::Round) + 1.0,
                "square outruns round"
            );
            assert!(tip(Cap::Round) > tip(Cap::Butt) + 1.0, "round outruns butt");
        }
        let top = |join| {
            let (rect, parts) = ink(StrokeGlyph::Join(join));
            let r = reach(&parts);
            assert!(rect.expand(0.5).contains_rect(r), "{join:?} in its box");
            r.top()
        };
        assert!(
            top(Join::Miter) + 1.0 < top(Join::Round),
            "the mitre's point rises above the round"
        );
        assert!(
            top(Join::Round) + 0.5 < top(Join::Bevel),
            "the round rises above the bevel's cut"
        );
        for align in [
            mastik_core::StrokeAlign::Inside,
            mastik_core::StrokeAlign::Center,
            mastik_core::StrokeAlign::Outside,
        ] {
            let (rect, parts) = ink(StrokeGlyph::Align(align));
            assert!(
                rect.expand(0.5).contains_rect(reach(&parts)),
                "{align:?} in its box"
            );
        }
    }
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
mod preview_tile_tests {
    use super::*;

    /// A picture filling a `preview_tile` is drawn with the tile's rounded
    /// corners, so it stays inside the rounded hairline.
    /// flip: the picture drawn with `CornerRadius::ZERO` → fails at "rounded".
    #[test]
    fn a_filling_picture_takes_the_tile_s_corners() {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let size = egui::vec2(120.0, 80.0);
        let texture = ctx.load_texture(
            "tile-test",
            egui::ColorImage::filled([120, 80], egui::Color32::WHITE),
            Default::default(),
        );
        let image = TileImage {
            key: 0,
            texture,
            size,
        };
        let out = ctx.run_ui(Default::default(), |ui| {
            preview_tile(ui, size, Some(&image), egui::Sense::hover());
        });
        let picture = out
            .shapes
            .iter()
            .find_map(|c| match &c.shape {
                egui::Shape::Rect(r) if r.brush.is_some() => Some(r.corner_radius),
                _ => None,
            })
            .expect("fixture: the picture is drawn");
        assert_eq!(picture, egui::CornerRadius::same(BUTTON_R), "rounded");
    }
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
