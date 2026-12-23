//! Panels, cards, popovers and their frames, edges, close buttons and scrolling.

use super::*;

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
/// bar past it: the kit update and publish popovers, the file import's pages and
/// report. ⚠️ `max_h` is asked as the minimum too: an `Area` hands a scroll area
/// last frame's size, so a maximum alone would never grow back after the content
/// shrank, and the shrink cuts it to the content. A change of height paints one
/// more frame, for the popover's place.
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
        .min_scrolled_height(max_h)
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
