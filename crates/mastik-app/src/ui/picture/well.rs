//! The picture wells: the readout under a picture, the preview tile, the flow well, the parent
//! well and the track map, with the ground and inks they share.

use super::*;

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
    well_ground_around(&painter, rect, |painter| {
        let Some(t) = image else { return };
        let r5 = egui::CornerRadius::same(BUTTON_R);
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
    });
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
    well_ground_around(painter, rect, |_| {});
}

/// [`well_ground`] with `inside` painted between the ground and its hairline:
/// a popover's tile puts its picture there ([`preview_tile`]).
pub fn well_ground_around(
    painter: &egui::Painter,
    rect: egui::Rect,
    inside: impl FnOnce(&egui::Painter),
) {
    let r5 = egui::CornerRadius::same(BUTTON_R);
    painter.rect_filled(rect, r5, color::field());
    inside(painter);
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
    // A marked map senses clicks even when it does not paint, or its reset's
    // right-click menu could never open; `CLICK`, not `click()`, adds no tab stop.
    let resp = ui.interact(
        grid,
        at.id.with("track-map"),
        match (m.drags, m.mark.is_some()) {
            (true, _) => egui::Sense::click_and_drag(),
            (false, true) => egui::Sense::CLICK,
            (false, false) => egui::Sense::hover(),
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
mod tests {
    use super::*;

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

    /// A marked track map that does not paint still senses a click, which its
    /// reset's right-click menu needs; an unmarked one only hovers.
    /// flip: `track_map` sensing hover alone when `drags` is false → fails at
    /// "a marked map takes a right-click".
    #[test]
    fn a_marked_track_map_takes_a_right_click_without_painting() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let tracks = [MapTrack {
            start: 0.0,
            end: 40.0,
            implicit: false,
        }];
        let senses_click = |mark: Option<FieldMark<'_>>| {
            let mut click = None;
            let _ = ctx.run_ui(Default::default(), |ui| {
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
                        drags: false,
                        tip: "",
                        mark,
                    },
                );
                click = Some(out.resp.sense.senses_click());
            });
            click.expect("drawn")
        };
        assert!(
            senses_click(Some(FieldMark { tip: "Reset" })),
            "a marked map takes a right-click"
        );
        assert!(!senses_click(None), "an unmarked one only hovers");
    }
}
