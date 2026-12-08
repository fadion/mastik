//! The Vello canvas embedded in egui, and the interaction on top of it (§9.2).
//!
//! Two halves that share one coordinate story (egui points → canvas device
//! pixels → world units, via `Camera`):
//!
//! - [`CanvasRenderer`] owns the wgpu texture Vello draws into and egui
//!   composites. This is the only place in the app that touches GPU resources;
//!   everything about *what* is drawn lives in `EditorSession`, which stays
//!   device-free so it can be tested and reused headlessly.
//! - The `MastikApp` methods below turn pointer and keyboard input into gestures
//!   and, on release, into exactly one `Transaction` (§9.3).
//!
//! Overlays — selection outlines, handles, marquee, pen rubber-band, caret,
//! snap guides — are drawn with egui directly. They are not document content,
//! so they never go near the renderer or the model.

use crate::app::{LoadedImage, MastikApp};
#[cfg(test)]
use crate::cursor::resize_icon;
use crate::cursor::{
    Badge, Bitmap, Pointer, Remaining, Turn, arrow, create_cursor, handle_cursor, node_arrow,
    resize_cursor, skew_cursor,
};
use crate::import::vector::{Decoded, PdfRead, SvgImport, root_op};
use crate::input::Mode;
use crate::measure::{self, Axis};
use crate::preview::{
    Drag, Handle, LineEnd, MarqueeMode, PenAnchor, PenEdit, PenState, PenSubpath, PointRef, Side,
    Target, TextSession,
};
use crate::session::{EditInk, EditorSession, InkLog};
use crate::snap;
use crate::theme::{self, color, icon};
use crate::tools::{self, ClickCreate, Tool};
use crate::ui::{self, Frame2, color_to_egui};
use crate::view::Camera;
use eframe::egui;
use eframe::egui_wgpu::RenderState;
use eframe::wgpu;
use mastik_core::kurbo::{Affine, PathEl, PathSeg, Point, Rect as KRect, Vec2};
use mastik_core::peniko::Color;
use mastik_core::text::TextParts;
use mastik_core::{
    CharSpans, Document, NodeId, NodeKind, Operation, ParaSpans, Pivot, Resolved, TextEdit,
    TextRef, Transaction, build, geometry, hit_test,
};
use mastik_render::gpu::Region;
use mastik_render::{RenderOverrides, VelloGpuRenderer};

mod crop;
mod frame_labels;
mod pen;
mod pivot;
mod render;

use crop::{crop_exit_layer, crop_handle_cursor};
use pivot::{ORIGIN_MIN_EXTENT, fraction_in, origin_fields_layer};
pub use render::CanvasRenderer;
pub(crate) use render::{LOUPE_SIDE, Sample, SampleKey};

// --- interaction ----------------------------------------------------------

/// How much of the photograph shows outside the crop window, as a multiplier on
/// the layer's own opacity.
const GHOST_ALPHA: f32 = 0.3;

/// The most layers the canvas weighs for its visual-centre marks: each marked
/// layer and, under one weighed by its ink, every layer it holds
/// (`visual_marks_weight`). Weighing unions all that ink on the UI thread (about
/// 94 ms for 1,000 circles in release, selected or in one group), and past this
/// many marked layers the diamonds are a field nobody reads.
pub(crate) const VISUAL_MARKS_MAX: usize = 100;

/// How many layers weighing `members` for their visual centres reads, counted
/// only until it passes [`VISUAL_MARKS_MAX`]: each member, and every layer under
/// one that is weighed by its ink. A frame and a text are weighed by their box.
fn visual_marks_weight(doc: &mastik_core::Document, res: &Resolved, members: &[NodeId]) -> usize {
    let mut weight = 0;
    let mut under = Vec::new();
    for &m in members {
        weight += 1;
        let by_box = res
            .used_kind(doc, m)
            .is_some_and(|k| matches!(k, NodeKind::Artboard { .. } | NodeKind::Text { .. }));
        if !by_box && let Some(n) = doc.get(m) {
            under.extend_from_slice(n.children());
        }
        while let Some(id) = under.pop() {
            weight += 1;
            if weight > VISUAL_MARKS_MAX {
                return weight;
            }
            if let Some(n) = doc.get(id) {
                under.extend_from_slice(n.children());
            }
        }
        if weight > VISUAL_MARKS_MAX {
            return weight;
        }
    }
    weight
}

/// The visual centres the canvas marks, with the document revision, selection
/// and key layer they were weighed for.
pub(crate) struct VisualMarks {
    rev: u64,
    ids: Vec<NodeId>,
    key: Option<NodeId>,
    marks: Vec<Point>,
}

/// A component set's tab's padding round its text.
const SET_TAB_PAD: egui::Vec2 = egui::vec2(6.0, 3.0);

/// A frame tag's point size.
const LABEL_PT: f32 = crate::ui::SMALL_PT;

/// The padding inside a main's chip: its tag on the `COMPONENT` ground.
const CHIP_PAD: egui::Vec2 = egui::vec2(4.0, 2.0);

/// The radius of a selected set's `+` disc on its bottom edge, in points.
const SET_PLUS_R: f32 = 8.0;

/// The id the crop ghost wears — see `MastikApp::image_ghost`.
const GHOST_ID: NodeId = NodeId {
    actor: u64::MAX,
    seq: u64::MAX,
};

/// How close the pointer must be to grab a corner handle, in logical points.
/// Every pointer-aimed `*_PX` allowance below is in points too.
pub(crate) const HANDLE_PICK_PX: f32 = 9.0;
/// The handle square, in screen px.
const HANDLE_PX: f32 = 7.0;
/// The handle's border. Handles are hollow, since a filled square hides the
/// corner it is there to place.
const HANDLE_STROKE_PX: f32 = 2.0;
/// The ring round the layer a click would take or a drop would land in (the
/// hover outline, a pick's, the key object's, a drop target's): one weight, so
/// "this one" reads the same whichever tool asks.
const HOVER_RING_PX: f32 = 3.0;
/// The crop window's dash: length, gap, and weight. Heavier than the selection
/// hairline so the crop box never reads as the selection box.
const CROP_DASH_PX: f32 = 6.0;
const CROP_GAP_PX: f32 = 6.0;
const CROP_STROKE_PX: f32 = 3.0;
/// How far off a stroke-only shape (a `Line`) a click still counts, in screen
/// points.
const PICK_SLOP_PX: f32 = 4.0;
/// How far either side of an occupied frame's border a press takes the frame
/// ([`MastikApp::frame_edge_at`]); the chain's last link, so a layer wins its pixels.
const FRAME_EDGE_PICK_PX: f32 = 8.0;
/// How close to a pen anchor or a path's segment counts as hitting it, in
/// screen pt. The pen's snap and the click must share this one number.
const PEN_PICK_PX: f32 = 7.0;
/// What the node tool would take at a given point.
///
/// Tried in order: a handle (beats its anchor, which it can sit on), an anchor
/// (beats a box corner), a box corner or side (beats a segment flush with it),
/// a segment, then a marquee.
#[derive(Clone, Copy, PartialEq, Debug)]
enum NodeGrab {
    Anchor(PointRef),
    Handle(PointRef, Side),
    /// A corner or side of the box over the selected points, which scales the set.
    Box(Handle),
    /// The band just outside a corner of that box, which turns the set.
    BoxRotate,
    /// The segment leaving this anchor, at parameter `t`: a press on the ink but
    /// on none of its points.
    Segment(PointRef, f64),
}

/// What a press would do while the pen is armed inside the node tool's edit
/// (`app::pen_bias`, §15 D125) — or `None` when the bias is off, or when the
/// target under the pointer is one the node tool keeps.
///
/// An open end continues the path, its ink inserts a point, bare canvas starts
/// another subpath; middle anchors, handles and the point box keep node-tool meanings.
pub(crate) enum PenVerb {
    /// An open end of the edited path: pick it up and keep drawing. Carries the
    /// [`PenEdit`] `pen_resume` would build, so hover ring and press agree.
    Continue(Box<PenEdit>),
    /// The path's ink: add an anchor to the segment leaving `.0` at parameter `.1`.
    Insert(PointRef, f64),
    /// Bare canvas: begin a fresh subpath in this same node.
    NewSubpath,
}

/// Length above which an anchor's handle is drawn, and therefore grabbable.
/// `draw_points` and `node_grab` both ask this, so a grab never lands on an
/// undrawn zero-length handle.
const HANDLE_DRAWN: f64 = 1e-9;
/// How close (screen pt) a dragged handle has to come to collinear with its
/// partner, or one of the eight axes and diagonals, before it lands on it
/// (`tools::tangent_snap`).
const TANGENT_SNAP_PX: f32 = 4.0;
/// The ring that marks an armed snap target: radius and weight, in screen pt.
/// Deliberately not [`PEN_PICK_PX`], which is a target area.
pub(crate) const SNAP_RING_PX: f32 = 5.0;
pub(crate) const SNAP_RING_STROKE_PX: f32 = 2.0;
/// How far a snap target's name sits right of and above its ring, in screen pt.
const SNAP_CHIP_GAP: f32 = 8.0;
/// The radius of the dot on each point the Clean up card would take away, in
/// screen pt: under an anchor marker's half side, so a kept anchor beside one
/// still reads as a marker.
const DROPPING_DOT_PX: f32 = 2.5;
/// How far a Shift-stepped handle's dashed line runs past the handle's end, and
/// as far the other way from the anchor, in screen pt.
const HANDLE_STEP_OVERHANG_PX: f32 = 40.0;
/// Half the arms of the × inside an intersection's ring, in screen pt: an
/// intersection has no anchor of its own to sit on.
const SNAP_CROSS_PX: f32 = 2.5;

/// A point a placed or dragged point lands on: a ring in the snaps' red and a pill
/// naming it (*Anchor*, *On axis*, …), with a × in the ring when `cross`.
pub(crate) fn draw_snap_target(painter: &egui::Painter, at: egui::Pos2, name: &str, cross: bool) {
    let stroke = egui::Stroke::new(SNAP_RING_STROKE_PX, color::MEASURE);
    painter.circle_stroke(at, SNAP_RING_PX, stroke);
    if cross {
        let (d, e) = (
            egui::vec2(SNAP_CROSS_PX, SNAP_CROSS_PX),
            egui::vec2(SNAP_CROSS_PX, -SNAP_CROSS_PX),
        );
        let thin = egui::Stroke::new(1.0, color::MEASURE);
        painter.line_segment([at - d, at + d], thin);
        painter.line_segment([at - e, at + e], thin);
    }
    crate::ui::canvas_pill(
        painter,
        at + egui::vec2(SNAP_CHIP_GAP, -SNAP_CHIP_GAP),
        egui::Align2::LEFT_BOTTOM,
        name,
        color::MEASURE,
    );
}

/// Side of the square marking a point target a dragged point is near but not on,
/// in screen pt: smaller than the snap's ring, so the hint never reads as a snap.
const SNAP_HINT_PX: f32 = 5.0;

/// A point target within reach of the pointer but not yet caught: a small square in
/// the snaps' red, with no name, which the ring and pill replace once it snaps.
fn draw_snap_hint(painter: &egui::Painter, at: egui::Pos2) {
    painter.rect_filled(
        egui::Rect::from_center_size(at, egui::Vec2::splat(SNAP_HINT_PX)),
        egui::CornerRadius::ZERO,
        color::MEASURE,
    );
}

/// The anchors joined to `at` by a segment — the one before it and the one after,
/// across the join of a closed subpath — that are not in `moving`: what a dragged
/// anchor's tangent and perpendicular snaps are drawn from.
fn joined_anchors(subpaths: &[PenSubpath], at: PointRef, moving: &[PointRef]) -> Vec<Point> {
    let after = tools::segment_ends(subpaths, at).map(|(_, to)| to);
    let sub = subpaths.get(at.0);
    let n = sub.map_or(0, |s| s.anchors.len());
    let before = match at.1.checked_sub(1) {
        Some(a) => Some((at.0, a)),
        None => sub.filter(|s| s.closed && n > 1).map(|_| (at.0, n - 1)),
    };
    let still = [before, after].into_iter().flatten();
    let still = still.filter(|p| *p != at && !moving.contains(p));
    let at_of = |p: PointRef| Some(subpaths.get(p.0)?.anchors.get(p.1)?.at);
    still.filter_map(at_of).collect()
}

/// Side of a path anchor's marker in the node tool, in screen pt. Its corners
/// sit just inside `PEN_PICK_PX`; raise that too, or they stop being grabbable.
const POINT_PX: f32 = 9.0;
/// The marker's outline, and what it becomes under the pointer. Hover is on the
/// stroke, laid inside the edge so the silhouette does not swell
/// (`the_hover_weight_does_not_change_a_markers_silhouette`).
const POINT_STROKE_PX: f32 = 1.0;
const POINT_STROKE_HOVER_PX: f32 = 2.0;
/// Radius of the dot on the end of a handle's stalk, in screen pt.
pub(crate) const HANDLE_DOT_PX: f32 = 3.0;
/// How close to a side of the selection box counts as grabbing that side.
const EDGE_PICK_PX: f32 = 6.0;
/// How far outside a handle the rotation ring reaches.
const ROTATE_RING_PX: f32 = 15.0;
/// Drag distance (screen px) below which a shape-create drag is discarded. A
/// still press is a click, and `click_create` makes a default-sized shape.
const MIN_CREATE_PX: f64 = 3.0;
/// Cap on how many neighbours a snap considers, so a dense viewport cannot make
/// dragging quadratic.
pub(crate) const SNAP_TARGET_LIMIT: usize = 200;
/// Rotation snap step with Shift held: 15°.
const ROTATE_SNAP: f64 = std::f64::consts::FRAC_PI_2 / 6.0;
/// Band at the canvas edge inside which a drag in flight scrolls the view, in
/// points.
const AUTOPAN_BAND: f32 = 32.0;
/// Fastest the view auto-scrolls, in screen points per second.
const AUTOPAN_MAX: f32 = 900.0;
/// Longest frame the auto-scroll integrates over, so a hitch does not throw the
/// view across the document.
const AUTOPAN_MAX_DT: f32 = 1.0 / 15.0;

/// The canvas band's share of [`crate::ui::edge_scroll_speed`], whose curve the
/// layers tree shares.
fn autopan_axis(p: f32, min: f32, max: f32) -> f32 {
    crate::ui::edge_scroll_speed(p, min, max, AUTOPAN_BAND, AUTOPAN_MAX)
}

/// Whether `Space` is held for the canvas (the pan, a create drag's reposition).
/// Not while a control holds the keyboard: there `Space` presses the control, and
/// one key must not do both.
pub(crate) fn space_down(ui: &egui::Ui) -> bool {
    // Two reads, never nested: the context lock is not re-entrant.
    let control = ui.ctx().memory(|m| m.focused()).is_some();
    // `Shift+Space` plays Motion mode's timeline, so Space under Shift is no pan.
    !control && ui.input(|i| i.key_down(egui::Key::Space) && !i.modifiers.shift)
}

/// The key holding the canvas's peek, from `was` and this frame's key events:
/// the physical key of the press that started it (its logical key when the
/// platform gives none). A press counts when it types `\` (or `|` on the `\` key
/// under Shift) with no Ctrl or Cmd (those are the panel toggles' `\`); Option is
/// allowed, which some Mac layouts type `\` with, and an ISO `#` on the `\` key
/// is not a peek. The release counts on that same physical key however the
/// modifiers left held spell it (`/` once Option is up), so a peek never sticks
/// on; an unfocused window drops it, its release lost.
fn peek_key_held(ui: &egui::Ui, was: Option<egui::Key>) -> Option<egui::Key> {
    ui.input(|i| {
        let mut held = was;
        for e in &i.events {
            match e {
                egui::Event::Key {
                    key,
                    physical_key,
                    pressed,
                    modifiers,
                    ..
                } => {
                    let on = physical_key.unwrap_or(*key);
                    let types = *key == egui::Key::Backslash
                        || (*key == egui::Key::Pipe && on == egui::Key::Backslash);
                    match pressed {
                        true if types => {
                            held = (!(modifiers.command || modifiers.ctrl)).then_some(on);
                        }
                        false if held == Some(on) || types => held = None,
                        _ => {}
                    }
                }
                egui::Event::WindowFocused(false) => held = None,
                _ => {}
            }
        }
        held.filter(|_| i.focused)
    })
}

/// Whether the peek's key is held for the canvas: never while a control holds
/// the keyboard, whose `\` it is.
fn peek_held(ui: &egui::Ui, key: Option<egui::Key>) -> bool {
    key.is_some() && ui.ctx().memory(|m| m.focused()).is_none()
}

#[cfg(test)]
mod peek_tests {
    use crate::app::MastikApp;
    use eframe::egui;

    fn backslash(pressed: bool) -> egui::Event {
        egui::Event::Key {
            key: egui::Key::Backslash,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    /// Holding `\` hides the canvas chrome (here the pixel grid's lines) until it
    /// is released, and a window that loses focus ends it.
    ///
    /// flip: `draw_canvas` without its `peeking` return → fails at "held, the grid is hidden"
    #[test]
    fn holding_backslash_hides_the_chrome_until_released() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        app.show_grid = true;
        app.show_rulers = false;
        app.session.camera.zoom = 16.0;
        app.prefs.canvas.grid_adaptive = false;
        let ink = crate::ui::color_to_egui(app.prefs.canvas.grid_ink);
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(400.0, 300.0));
        let frame = |app: &mut MastikApp, events: Vec<egui::Event>| {
            let out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(rect),
                    events,
                    ..Default::default()
                },
                |ui| app.canvas_ui(ui),
            );
            out.shapes
                .iter()
                .filter(|c| {
                    matches!(&c.shape, egui::Shape::LineSegment { stroke, .. } if stroke.color == ink)
                })
                .count()
        };
        frame(&mut app, Vec::new());
        assert!(frame(&mut app, Vec::new()) > 8, "fixture: the grid shows");
        assert_eq!(
            frame(&mut app, vec![backslash(true)]),
            0,
            "held, the grid is hidden"
        );
        assert!(app.peeking);
        assert_eq!(
            frame(&mut app, Vec::new()),
            0,
            "and stays hidden while held"
        );
        assert!(
            frame(&mut app, vec![backslash(false)]) > 8,
            "released, it is back"
        );
        frame(&mut app, vec![backslash(true)]);
        assert!(app.peeking, "fixture: peeking again");
        frame(&mut app, vec![egui::Event::WindowFocused(false)]);
        assert!(!app.peeking, "losing focus ends the peek");
    }

    /// A release Shift spells as `|` still ends the peek, and a press made during
    /// it sits out to its release.
    /// flip: `peek_key_held` clearing only on a `Backslash` release → fails at
    /// "ended by the `|` release".
    #[test]
    fn a_shifted_release_ends_the_peek_and_a_press_in_it_sits_out() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(400.0, 300.0));
        let frame = |app: &mut MastikApp, events: Vec<egui::Event>, m: egui::Modifiers| {
            let _ = ctx.run_ui(
                crate::input::with_modifiers(
                    egui::RawInput {
                        screen_rect: Some(rect),
                        events,
                        ..Default::default()
                    },
                    m,
                ),
                |ui| app.canvas_ui(ui),
            );
        };
        let shift = egui::Modifiers::SHIFT;
        frame(&mut app, vec![backslash(true)], egui::Modifiers::NONE);
        assert!(app.peeking, "the fixture: peeking");
        let press = egui::Event::PointerButton {
            pos: egui::pos2(200.0, 150.0),
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: shift,
        };
        frame(&mut app, vec![press], shift);
        assert!(app.gesture_cancelled, "the press sits out");
        let pipe_up = egui::Event::Key {
            key: egui::Key::Pipe,
            physical_key: Some(egui::Key::Backslash),
            pressed: false,
            repeat: false,
            modifiers: shift,
        };
        frame(&mut app, vec![pipe_up], shift);
        frame(&mut app, Vec::new(), egui::Modifiers::NONE);
        assert!(!app.peeking, "ended by the `|` release");
    }

    /// A `\` typed with Shift+Option+7 (a German Mac) ends on its own key's
    /// release, which arrives as `/` once Option is up; the `#` an ISO layout
    /// types on the `\` key starts no peek.
    /// flip: `peek_key_held` ending only on a `\`/`|` release → fails at "ended by
    /// the 7's release"; starting on the physical `\` key → fails at "no peek".
    #[test]
    fn an_option_typed_backslash_ends_on_its_own_key() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(400.0, 300.0));
        let frame = |app: &mut MastikApp, events: Vec<egui::Event>, m: egui::Modifiers| {
            let _ = ctx.run_ui(
                crate::input::with_modifiers(
                    egui::RawInput {
                        screen_rect: Some(rect),
                        events,
                        ..Default::default()
                    },
                    m,
                ),
                |ui| app.canvas_ui(ui),
            );
        };
        let key = |key, physical, pressed, modifiers| egui::Event::Key {
            key,
            physical_key: Some(physical),
            pressed,
            repeat: false,
            modifiers,
        };
        let shift = egui::Modifiers::SHIFT;
        let shift_alt = egui::Modifiers { alt: true, ..shift };
        let seven = egui::Key::Num7;
        frame(
            &mut app,
            vec![key(egui::Key::Backslash, seven, true, shift_alt)],
            shift_alt,
        );
        assert!(app.peeking, "the fixture: peeking");
        frame(
            &mut app,
            vec![key(egui::Key::Slash, seven, false, shift)],
            shift,
        );
        frame(&mut app, Vec::new(), egui::Modifiers::NONE);
        assert!(!app.peeking, "ended by the 7's release");

        // An ISO `#` on the `\` key: no `Key` of its own, so egui names the
        // physical key's unshifted character, which is not `\`'s.
        let hash = egui::Key::Backslash;
        frame(
            &mut app,
            vec![key(egui::Key::Num3, hash, true, egui::Modifiers::NONE)],
            egui::Modifiers::NONE,
        );
        assert!(!app.peeking, "no peek");
    }
}

#[cfg(test)]
mod space_down_tests {
    use eframe::egui;

    /// `Space` held arms the canvas until a control holds the keyboard, whose
    /// press it is then.
    #[test]
    fn a_focused_control_keeps_space_from_the_canvas() {
        let ctx = crate::theme::test_context();
        let space = egui::Event::Key {
            key: egui::Key::Space,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let frame = |events: Vec<egui::Event>, focus: bool| {
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let mut seen = false;
            let _ = ctx.run_ui(input, |ui| {
                let id = ui.make_persistent_id("control");
                let _ = ui.interact(ui.max_rect(), id, egui::Sense::click());
                if focus {
                    ui.memory_mut(|m| m.request_focus(id));
                }
                seen = super::space_down(ui);
            });
            seen
        };
        assert!(
            frame(vec![space.clone()], false),
            "the control: nothing focused, Space is the canvas's"
        );
        frame(Vec::new(), true);
        assert!(!frame(vec![space], true), "a focused control keeps Space");
    }
}

/// One auto-scroll frame, as the argument [`Camera::pan_pixels`] takes (device
/// px), or `None` when the pointer is clear of both bands on both axes.
///
/// Negated: `pan_pixels` takes the delta the content moves by, and auto-scroll
/// moves the view toward the pointer. The sign has a test of its own.
fn autopan_delta(p: egui::Pos2, rect: egui::Rect, dt: f32, ppp: f32) -> Option<Vec2> {
    let vx = autopan_axis(p.x, rect.left(), rect.right());
    let vy = autopan_axis(p.y, rect.top(), rect.bottom());
    if vx == 0.0 && vy == 0.0 {
        return None;
    }
    Some(-Vec2::new(
        f64::from(vx * dt * ppp),
        f64::from(vy * dt * ppp),
    ))
}

/// Pixel preview's view of `camera` on a canvas `px` device pixels big: a camera
/// drawing one world unit to a pixel over the whole units in view, the texture size
/// it draws at, and that texture's place on the canvas in device pixels from the
/// canvas corner (`x0, y0, x1, y1`), where nearest sampling enlarges it.
///
/// `None` at 100% or below: the canvas already draws a unit to a pixel or less,
/// and the preview would only throw detail away.
pub(crate) fn pixel_preview(
    camera: &Camera,
    px: (u32, u32),
) -> Option<(Camera, (u32, u32), KRect)> {
    if camera.zoom <= 1.0 {
        return None;
    }
    let view = camera.viewport(px).view;
    // Whole units, so each texel is one pixel of the artwork at 1x. A unit over the
    // view's span whatever its corner, so a pan keeps the size and can move the last
    // frame (`DrawnKey::pan_to`) instead of drawing anew.
    let (x0, y0) = (view.x0.floor(), view.y0.floor());
    let size = (
        view.width().ceil() as u32 + 1,
        view.height().ceil() as u32 + 1,
    );
    let (x1, y1) = (x0 + f64::from(size.0), y0 + f64::from(size.1));
    // At zoom 1 `viewport` rounds the corner to a whole unit, which `x0` already is.
    let one = Camera {
        center: Point::new(x0 + (x1 - x0) / 2.0, y0 + (y1 - y0) / 2.0),
        zoom: 1.0,
    };
    let at = |v: f64, from: f64| (v - from) * camera.zoom;
    let placed = KRect::new(
        at(x0, view.x0),
        at(y0, view.y0),
        at(x1, view.x0),
        at(y1, view.y0),
    );
    Some((one, size, placed))
}

/// Outline mode's ink on a page of `ground`: near-black on a light page,
/// near-white on a dark one, by the ground's luminance.
fn outline_ink(ground: Color) -> Color {
    if is_light_ground(ground) {
        Color::from_rgba8(24, 24, 24, 255)
    } else {
        Color::from_rgba8(232, 232, 232, 255)
    }
}

/// Whether a page of `ground` is light enough that chrome drawn straight on it
/// needs dark ink. A saturated mid ground (red, yellow) falls either side.
fn is_light_ground(ground: Color) -> bool {
    let [r, g, b, _] = ground.components;
    0.2126 * r + 0.7152 * g + 0.0722 * b > 0.5
}

/// A frame name's alpha on the page: `text::muted()`'s in the dark theme, kept
/// whatever the chrome's theme since the page decides the ink.
const MUTED_ON_PAGE: u8 = 158;

/// Text drawn straight on the canvas, at `alpha`: light text on a dark page,
/// near-black on a light one, so a frame's name survives either. `ground` is the
/// resolved page ground, not the chrome's theme: a page with a dark colour of its
/// own still takes light ink under the light theme.
fn ground_text(ground: Color, alpha: u8) -> egui::Color32 {
    if is_light_ground(ground) {
        egui::Color32::from_rgba_unmultiplied(24, 24, 24, alpha)
    } else {
        color::by_theme(
            color::text_a(alpha),
            egui::Color32::from_rgba_unmultiplied(233, 233, 237, alpha),
        )
    }
}

/// A component set's resting outline on a page of `ground`, picked by the
/// ground's luminance as [`ground_text`] is: a dark hairline on a light page, a
/// light one on a dark page (over the dark theme's page, the card border's grey).
fn set_outline(ground: Color) -> egui::Color32 {
    if is_light_ground(ground) {
        egui::Color32::from_black_alpha(48)
    } else {
        egui::Color32::from_white_alpha(33)
    }
}

/// A shape a double-click outlined for point editing, kept to take back if the
/// editing changes nothing ([`MastikApp::settle_trial_outline`]).
pub(crate) struct TrialOutline {
    /// The shape outlined, which comes back.
    shape: NodeId,
    /// The path it became, being point-edited.
    path: NodeId,
    /// Where the document stood before the outline.
    before: crate::session::Mark,
    /// The revision the outline left, which any edit moves.
    revision: u64,
}

/// The sampling cell [`carve`] tests a tag on, in points across and down: fine
/// across, where a shape's edge usually crosses a tag, and coarser down a tag a
/// few cells tall, to keep the test cheap.
const CARVE_CELL: egui::Vec2 = egui::vec2(1.0, 2.0);

/// Whether the preview `over` draws `top` or a layer under it otherwise than
/// the document holds it, beyond a move of `top`: a new shape, paint, text,
/// visibility, layout or child order, or a layer under it moved (a group's
/// child, a boolean's operand). The carve reads through a move of `top` alone.
fn reshaped_in(
    doc: &mastik_core::Document,
    over: &mastik_render::RenderOverrides,
    top: NodeId,
) -> bool {
    let mut stack = vec![top];
    while let Some(id) = stack.pop() {
        if over.children_of(id).is_some() || over.ghosts_of(id).next().is_some() {
            return true;
        }
        if over.get(id).is_some_and(|n| {
            (id != top && n.transform.is_some())
                || n.kind.is_some()
                || n.paint.is_some()
                || n.text.is_some()
                || n.visible.is_some()
                || n.display.is_some()
                || n.item.is_some()
                || n.insets.is_some()
                || n.laid_out
        }) {
            return true;
        }
        if let Some(node) = doc.get(id) {
            stack.extend(node.children().iter().copied());
        }
    }
    false
}

/// What of `pieces` `covered` leaves uncovered, tested at each [`CARVE_CELL`]'s
/// centre: each piece cut into bands, each band into runs of uncovered cells, and
/// a run merged with the identical run in the band above.
fn carve(pieces: &[egui::Rect], covered: impl Fn(egui::Pos2) -> bool) -> Vec<egui::Rect> {
    let mut out: Vec<egui::Rect> = Vec::new();
    for piece in pieces {
        // The runs of the band above, to extend downward rather than stack.
        let mut above: Vec<usize> = Vec::new();
        let mut y = piece.top();
        while y < piece.bottom() {
            let y1 = (y + CARVE_CELL.y).min(piece.bottom());
            let cy = (y + y1) * 0.5;
            let mut band = Vec::new();
            let mut x = piece.left();
            let mut run: Option<f32> = None;
            while x < piece.right() {
                let x1 = (x + CARVE_CELL.x).min(piece.right());
                let open = !covered(egui::pos2((x + x1) * 0.5, cy));
                match (open, run) {
                    (true, None) => run = Some(x),
                    (false, Some(x0)) => {
                        band.push((x0, x));
                        run = None;
                    }
                    _ => {}
                }
                x = x1;
            }
            if let Some(x0) = run {
                band.push((x0, piece.right()));
            }
            let mut next = Vec::new();
            for (x0, x1) in band {
                let same = above
                    .iter()
                    .copied()
                    .find(|&i| out[i].left() == x0 && out[i].right() == x1);
                match same {
                    Some(i) => {
                        out[i].max.y = y1;
                        next.push(i);
                    }
                    None => {
                        out.push(egui::Rect::from_min_max(
                            egui::pos2(x0, y),
                            egui::pos2(x1, y1),
                        ));
                        next.push(out.len() - 1);
                    }
                }
            }
            above = next;
            y = y1;
        }
    }
    out
}

/// What of `r` lies outside `cut`, as up to four rects: the bands above and
/// below the cut, then the two beside it.
fn rect_minus(r: egui::Rect, cut: egui::Rect) -> Vec<egui::Rect> {
    let c = r.intersect(cut);
    if !c.is_positive() {
        return vec![r];
    }
    let mut out = Vec::new();
    if c.top() > r.top() {
        out.push(egui::Rect::from_min_max(
            r.min,
            egui::pos2(r.right(), c.top()),
        ));
    }
    if c.bottom() < r.bottom() {
        out.push(egui::Rect::from_min_max(
            egui::pos2(r.left(), c.bottom()),
            r.max,
        ));
    }
    if c.left() > r.left() {
        out.push(egui::Rect::from_min_max(
            egui::pos2(r.left(), c.top()),
            egui::pos2(c.left(), c.bottom()),
        ));
    }
    if c.right() < r.right() {
        out.push(egui::Rect::from_min_max(
            egui::pos2(c.right(), c.top()),
            egui::pos2(r.right(), c.bottom()),
        ));
    }
    out
}

/// The stroke a freshly drawn pen path and line get, which the pen's preview
/// shares, and the pencil's first path.
pub(crate) const PEN_STROKE_COLOR: Color = Color::BLACK;
pub(crate) const PEN_STROKE_WIDTH: f64 = 2.0;

/// The nine places on a box, row by row from the top left: what the pivot's pill
/// names and *Blend shapes* matches points from.
pub(crate) const NINE_POINTS: [&str; 9] = [
    "Top left",
    "Top",
    "Top right",
    "Left",
    "Centre",
    "Right",
    "Bottom left",
    "Bottom",
    "Bottom right",
];

/// The transform box and its four corners, in screen space.
///
/// For a single node this is its own local box through its world transform; for a
/// multi-selection the union in the set's session orientation (§15 D326), with
/// `world` the identity while that is upright.
struct Handles {
    target: Target,
    /// World-space point a rotation turns about: the node's `mastik_core::Pivot`,
    /// or a set's placed origin (`Selection::pivot`), else its box's centre.
    /// Rotation only; an Alt-resize holds the centre.
    pivot: Point,
    /// Box → world, for turning a handle's box-local direction into a screen one.
    world: Affine,
    /// The four corners, clockwise from the top-left. The box itself is not
    /// kept: `resize_tx` recomputes it from the committed tree, since scaling
    /// against the mid-drag preview compounds every frame.
    corners: [(Handle, egui::Pos2); 4],
    /// The selection holds a locked layer: the handles are drawn and arm nothing.
    locked: bool,
}

/// Which pivot marker to draw: draggable, or a read-only hint that the pivot
/// was moved. Two glyph shapes rather than two tints, so it survives small sizes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Marker {
    /// The toggle is on and this pivot is draggable.
    Editable,
    /// Shown on hover on a layer whose pivot has been placed, and nothing more.
    ReadOnly,
}

impl Marker {
    fn glyph(self) -> &'static str {
        match self {
            Marker::Editable => icon::CROSSHAIR,
            Marker::ReadOnly => icon::CROSSHAIR_SIMPLE,
        }
    }
}

/// What the pointer is over on a selection box: a part that resizes, a side
/// that leans under Ctrl, or the band outside a corner that rotates.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Armed {
    Resize(Handle),
    Skew(Handle),
    Rotate(Handle),
}

/// The copy an Alt-drag is carrying: one remapped subtree per selected layer,
/// prepared when Alt went down ([`MastikApp::sync_alt_clone`]).
pub(crate) struct AltClone {
    copies: Vec<ClonedSubtree>,
    /// Where the copy sits relative to its original, in world units, stashed by
    /// the gesture so the chrome can follow ([`MastikApp::alt_clone_offset`]).
    delta: Vec2,
}

/// One layer's worth of an Alt-drag copy, with its ids already minted.
struct ClonedSubtree {
    /// The layer being copied: the copy is offset from its world transform, and
    /// its frame membership decides the copy's.
    source: NodeId,
    /// The source's parent — where the copy lands if the drop crosses no frame.
    parent: NodeId,
    /// The remapped subtree, ready for `Operation::InsertSubtree`.
    nodes: Vec<mastik_core::Node>,
    /// The remapped root's id, which gets positioned and then selected.
    root: NodeId,
    /// The copy is an instance of the main it was copied from, and so keeps the
    /// main's name rather than taking a copy number.
    instance: bool,
}

impl Handles {
    /// The corner handle under `screen`, if any is close enough to grab.
    fn grab(&self, screen: egui::Pos2) -> Option<Handle> {
        self.corners
            .iter()
            .filter(|(_, pos)| screen.distance(*pos) <= HANDLE_PICK_PX)
            .min_by(|a, b| screen.distance(a.1).total_cmp(&screen.distance(b.1)))
            .map(|(h, _)| *h)
    }

    /// The side of the box `screen` is hugging, if any. `Handle::EDGES[i]` runs
    /// from corner `i` to corner `i + 1`.
    fn grab_edge(&self, screen: egui::Pos2) -> Option<Handle> {
        Handle::EDGES
            .iter()
            .enumerate()
            .map(|(i, h)| {
                let a = self.corners[i].1;
                let b = self.corners[(i + 1) % 4].1;
                (*h, distance_to_segment(screen, a, b))
            })
            .filter(|(_, d)| *d <= EDGE_PICK_PX)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(h, _)| h)
    }

    /// The corner whose rotation band `screen` falls in — outside the box only,
    /// since inside the box a press means move.
    fn rotate_zone(&self, screen: egui::Pos2) -> Option<Handle> {
        if self.contains(screen) {
            return None;
        }
        self.corners
            .iter()
            .find(|(_, pos)| {
                let d = screen.distance(*pos);
                d > HANDLE_PICK_PX && d <= HANDLE_PICK_PX + ROTATE_RING_PX
            })
            .map(|(h, _)| *h)
    }

    /// Whether `screen` is inside the (possibly rotated or sheared) selection
    /// box — a convex-quad test.
    fn contains(&self, screen: egui::Pos2) -> bool {
        let (mut left, mut right) = (false, false);
        for i in 0..4 {
            let a = self.corners[i].1;
            let b = self.corners[(i + 1) % 4].1;
            let cross = (b.x - a.x) * (screen.y - a.y) - (b.y - a.y) * (screen.x - a.x);
            left |= cross > 0.0;
            right |= cross < 0.0;
        }
        // Consistently on one side of every edge — a mirrored box winds the
        // other way, so neither sign alone can be the test.
        !(left && right)
    }

    /// What a press at `screen` would do to the selection — the one statement of
    /// the priority, so cursor, gesture and hover outline agree. Corners beat
    /// sides, sides beat rotation. `skewing` (Ctrl) re-reads the side bands only.
    fn armed(&self, screen: egui::Pos2, skewing: bool) -> Option<Armed> {
        if self.locked {
            return None;
        }
        if let Some(h) = self.grab(screen) {
            return Some(Armed::Resize(h));
        }
        if let Some(h) = self.grab_edge(screen) {
            return Some(if skewing {
                Armed::Skew(h)
            } else {
                Armed::Resize(h)
            });
        }
        self.rotate_zone(screen).map(Armed::Rotate)
    }

    /// Where a handle faces on screen, which the resize cursor points along.
    fn screen_direction(&self, handle: Handle) -> egui::Vec2 {
        let (ux, uy) = handle.outward();
        let [a, b, c, d, _, _] = self.world.as_coeffs();
        let v = Vec2::new(a * ux + c * uy, b * ux + d * uy);
        egui::vec2(v.x as f32, v.y as f32)
    }

    /// Where a side runs on screen, which the skew cursor points along. Turned a
    /// quarter in the box's own frame, so a sheared box reports its real direction.
    fn screen_tangent(&self, handle: Handle) -> egui::Vec2 {
        let (ux, uy) = handle.outward();
        let [a, b, c, d, _, _] = self.world.as_coeffs();
        let v = Vec2::new(a * -uy + c * ux, b * -uy + d * ux);
        egui::vec2(v.x as f32, v.y as f32)
    }
}

/// Where a handle sits on an upright world-space box — the point box's corners
/// and the midpoints of its sides.
fn box_handle_at(box_: KRect, handle: Handle) -> Point {
    let (ux, uy) = handle.unit();
    Point::new(
        box_.min_x() + box_.width() * ux,
        box_.min_y() + box_.height() * uy,
    )
}

/// How far `p` is from the side of `box_` that `handle` names, in world units.
/// Measured to the segment, so the band does not run on past the corners.
fn box_edge_distance(box_: KRect, handle: Handle, p: Point) -> f64 {
    let (a, b) = match handle {
        Handle::Top => (box_.min_x(), box_.max_x()),
        Handle::Bottom => (box_.min_x(), box_.max_x()),
        Handle::Left | Handle::Right => (box_.min_y(), box_.max_y()),
        // A corner names no side; keep it out of the band test entirely.
        _ => return f64::INFINITY,
    };
    let (along, across, edge) = match handle {
        Handle::Top => (p.x, p.y, box_.min_y()),
        Handle::Bottom => (p.x, p.y, box_.max_y()),
        Handle::Left => (p.y, p.x, box_.min_x()),
        _ => (p.y, p.x, box_.max_x()),
    };
    let over = (along.clamp(a, b) - along).abs();
    (across - edge).hypot(over)
}

/// Shortest distance from `p` to the segment `a`..`b`: every screen-space hit
/// test against a segment (handles, gradient guides, connectors) reads this one.
pub(crate) fn distance_to_segment(p: egui::Pos2, a: egui::Pos2, b: egui::Pos2) -> f32 {
    let ab = b - a;
    let len_sq = ab.length_sq();
    if len_sq <= f32::EPSILON {
        return p.distance(a);
    }
    let t = ((p - a).dot(ab) / len_sq).clamp(0.0, 1.0);
    p.distance(a + ab * t)
}

/// A flattened subpath in screen space (see [`MastikApp::flatten_to_screen`]).
pub(crate) struct Polyline {
    pts: Vec<egui::Pos2>,
    closed: bool,
}

impl Polyline {
    /// The subpath as a stroked shape, closed or open as the path was.
    pub(crate) fn stroked(self, stroke: egui::Stroke) -> egui::Shape {
        match (self.pts.len(), self.closed) {
            (0..=1, _) => egui::Shape::Noop,
            (_, true) => egui::Shape::closed_line(self.pts, stroke),
            (_, false) => egui::Shape::line(self.pts, stroke),
        }
    }

    /// The subpath dashed, `dash` on and `gap` off, closed or open as the path was.
    pub(crate) fn dashed(mut self, stroke: egui::Stroke, dash: f32, gap: f32) -> Vec<egui::Shape> {
        if self.closed
            && let Some(first) = self.pts.first().copied()
        {
            self.pts.push(first);
        }
        match self.pts.len() {
            0..=1 => Vec::new(),
            _ => egui::Shape::dashed_line(&self.pts, stroke, dash, gap),
        }
    }
}

/// A grid container's track lines and gaps in its own space
/// ([`MastikApp::track_lines`]).
#[derive(Debug, Default)]
struct TrackLines {
    lines: Vec<(Point, Point, bool)>,
    gaps: Vec<KRect>,
}

#[cfg(test)]
thread_local! {
    /// How many grids `MastikApp::draw_grid_tracks` has laid on this thread, so a
    /// test can see the container-wide cull skip a layout pass.
    static GRIDS_LAID: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl MastikApp {
    pub(crate) fn canvas_ui(&mut self, ui: &mut egui::Ui) {
        let size = ui.available_size();
        let (resp, painter) = ui.allocate_painter(size, egui::Sense::click_and_drag());
        let rect = resp.rect;
        let ppp = ui.ctx().pixels_per_point();
        let was = (self.canvas_rect, self.canvas_px.1);
        self.canvas_px = (
            ((rect.width() * ppp).round() as u32).max(1),
            ((rect.height() * ppp).round() as u32).max(1),
        );
        // Only the bottom edge moved (the timeline opened, closed or was resized):
        // the panel covers the canvas rather than pushing it, so the world under
        // the top edge stays put. The camera is centred, so it moves half the change.
        if was.0.min == rect.min && was.0.width() == rect.width() && was.0.height() > 0.0 {
            let grew = f64::from(self.canvas_px.1) - f64::from(was.1);
            self.session.camera.center.y += grew / 2.0 / self.session.camera.zoom;
        }
        self.canvas_ppp = ppp;
        // `fold_chrome_hold` runs before this and reads the previous frame's.
        self.canvas_rect = rect;
        // Needs the size just measured, which a document opened before its first
        // frame never had.
        if std::mem::take(&mut self.session.home_pending) {
            self.home_camera();
        }
        self.settle_trial_outline();

        // A second finger turns the first finger's press into a pinch: what that
        // press started is abandoned, and the tools sit the touch out.
        let (began, pinching) = self.track_pinch(ui.ctx());
        if began {
            self.undo_pen_touch();
            self.cancel_gesture(ui.ctx());
            self.gesture_cancelled = true;
        }

        self.wheel_input(ui, &resp, rect, ppp);

        // Only from rest, so a gesture never loses its release to a peek; a compare
        // spends bare `\` on its own toggle, and in text it types.
        self.peek_key = peek_key_held(ui, self.peek_key);
        self.peeking = self.mode == Mode::Normal
            && matches!(self.drag, Drag::None)
            && self.session.compare.is_none()
            && self.dropper_armed().is_none()
            && peek_held(ui, self.peek_key);
        // A press made during the peek sits out to its release, or it would come
        // back as a click once the peek ends.
        if self.peeking && ui.input(|i| i.pointer.any_pressed()) {
            self.gesture_cancelled = true;
        }

        self.canvas_cursor(ui, &resp, rect, ppp);

        // Before the mode input, so this frame's gesture reads the panned camera
        // and a still hand's drag keeps advancing.
        self.autopan(ui, &resp, rect, ppp);

        // A click that dismisses a menu is spent doing so (`docs/context-menus.md`
        // §0 R4); `context_menu_ui` handles the dismissal itself further down, and
        // the tab menu's was done by the strip, which latched `menu_was_up` first.
        if self.session.compare.is_some() {
            // Read-only: the canvas pans and picks a mark, nothing else.
            self.compare_input(ui, &resp, rect, ppp);
            self.draw_canvas(ui, &painter, rect, ppp, &resp);
            return;
        }
        // Before the tools, which would read the same press as a click or the
        // start of an `Alt` duplicate-drag.
        self.bar_alt_click(ui, &resp, rect, ppp);
        if self.context_menu.is_none() && !self.tabs.menu_was_up && !self.peeking && !pinching {
            match self.mode {
                // A picker opened over a text session can pick too.
                Mode::TextInsert if self.dropper_armed().is_some() => {
                    if !self.gesture_cancelled {
                        self.dropper_input(ui, &resp, rect, ppp);
                    }
                }
                Mode::TextInsert => self.text_mode_input(ui, &resp, rect, ppp),
                // `mode` never holds Navigate, Pick's keymap only (`MastikApp::keymap_mode`).
                Mode::Normal | Mode::Navigate => self.normal_mode_input(ui, &resp, rect, ppp),
            }
        }

        // After the mode input, so a gesture the same button cancelled has
        // already set the flag that spends this click (§0 R1).
        self.canvas_context_menu(ui, &resp, rect, ppp);

        self.draw_canvas(ui, &painter, rect, ppp, &resp);
    }

    /// Follow a two-finger touch, whose first finger egui-winit emulates as a
    /// mouse press: `(began, pinching)`, `began` on the frame a second finger
    /// lands, `pinching` while one is held and through the frame the fingers lift,
    /// whose emulated release belongs to the pinch rather than to a click.
    pub(crate) fn track_pinch(&mut self, ctx: &egui::Context) -> (bool, bool) {
        let (pinch, touching) = ctx.input(|i| (i.multi_touch().is_some(), i.any_touches()));
        let was = self.pinch_held;
        self.pinch_held = pinch || (was && touching);
        (pinch && !was, self.pinch_held || was)
    }

    /// A pinch began: take back what its first finger's press did to the pen —
    /// the anchor it planted, or the run it started or resumed — and end the
    /// shaping, whose release the pinch keeps from the pen.
    pub(crate) fn undo_pen_touch(&mut self) {
        match self.pen_touch.take().map(|t| t.anchors) {
            Some(None) => self.pen = None,
            Some(Some(n)) => {
                if let Some(pen) = self.pen.as_mut() {
                    pen.anchors.truncate(n);
                }
            }
            None => {}
        }
        if let Some(pen) = self.pen.as_mut() {
            pen.shaping = false;
        }
    }

    /// The canvas's door onto the context menu (`docs/context-menus.md` §2).
    ///
    /// Opens on release at the press position (`secondary_press`), so jitter does
    /// not shift it. Claimants are asked in §2's order: mode, guide, layer, page.
    fn canvas_context_menu(
        &mut self,
        ui: &mut egui::Ui,
        resp: &egui::Response,
        rect: egui::Rect,
        ppp: f32,
    ) {
        if !resp.secondary_clicked() || self.peeking {
            return;
        }
        // A right-click that cancelled a gesture is spent, selection included: the
        // branches below select before `open_context_menu` would refuse.
        if self.gesture_cancelled {
            return;
        }
        let ctx = ui.ctx().clone();
        let screen = self
            .secondary_press
            .or_else(|| resp.interact_pointer_pos())
            .unwrap_or_default();
        let world = self.to_world(screen, rect, ppp);

        // C8: a live text session or point edit claims its own menu.
        if self.mode == Mode::TextInsert {
            self.open_context_menu(&ctx, crate::menu::Target::TextSession, Some(world));
            return;
        }
        if self.tool == Tool::Node && self.edited_path().is_some() {
            self.open_context_menu(&ctx, crate::menu::Target::Points, Some(world));
            return;
        }
        // A gradient's handles keep the secondary button, as the stop bar does: a
        // stop's dot is removed by it.
        if self.gradient_secondary(screen, rect, ppp) {
            return;
        }
        // A mesh point opens its own menu.
        if self.mesh_secondary(&ctx, screen, rect, ppp) {
            return;
        }
        // So do the width handles: a point is removed by it.
        if self.width_secondary(screen, rect, ppp) {
            return;
        }
        // A flow's chip sits over its frame and takes its own menu.
        if let Some(flow) = self.flow_chip_at(ui, screen, rect, ppp) {
            self.open_context_menu(&ctx, crate::menu::Target::Flow(flow), Some(world));
            return;
        }
        // C7: guides out-rank layers while unlocked (`guide_at` answers `None`
        // once locked, which is why the canvas menu carries *Lock guides*).
        if let Some(g) = self.guide_at(screen, rect, ppp) {
            self.session.selection.set_guide(g);
            self.open_context_menu(&ctx, crate::menu::Target::Guide(g), Some(world));
            return;
        }
        // C1/C5: the target is whatever a left-click would have selected, by the
        // same chain (`pick_at_pointer`, which includes an occupied frame's name
        // tag and edge).
        let Some(leaf) = self.pick_at_pointer(ui, screen, world, rect, ppp) else {
            // C3: empty canvas does not clear the selection.
            self.open_context_menu(&ctx, crate::menu::Target::Canvas, Some(world));
            return;
        };
        let id = self.pick_for_click(leaf, ui);
        // C2: a hit inside the selection leaves it whole; outside replaces it.
        if !self.session.selection.contains(id) {
            self.session.selection.set_one(id);
        }
        self.open_context_menu(
            &ctx,
            crate::menu::Target::Layer {
                id,
                door: crate::menu::Door::Canvas,
            },
            Some(world),
        );
    }

    /// Scroll the view while a gesture is dragged into the canvas edge; which
    /// drags qualify is [`Drag::autopans`]'s decision.
    ///
    /// Runs before the input handlers, so the gesture sees the new camera this
    /// frame. It must `request_repaint`, or a still hand at the edge gets no more
    /// frames. Snap candidates re-cull as the view moves, on purpose.
    fn autopan(&mut self, ui: &egui::Ui, resp: &egui::Response, rect: egui::Rect, ppp: f32) {
        if !self.drag.autopans() {
            return;
        }
        // The pointer keeps reporting past the widget's edge while a drag holds it.
        let Some(p) = resp.interact_pointer_pos() else {
            return;
        };
        let dt = ui.input(|i| i.stable_dt).min(AUTOPAN_MAX_DT);
        let Some(pan) = autopan_delta(p, rect, dt, ppp) else {
            return;
        };
        let before = self.session.camera.center;
        self.session.camera.pan_pixels(pan);
        // World units, so `cancel_gesture` can undo the pan without undoing a zoom.
        self.autopan_total += self.session.camera.center - before;
        ui.ctx().request_repaint();
    }

    /// The cursor over the canvas: what the armed gesture or the active tool is
    /// about to do. Panning outranks the tool; otherwise the tool decides.
    ///
    /// Only claims a cursor, never resets one off-canvas: egui starts each frame
    /// at `Default`, and a reset would erase one the layers panel claimed earlier.
    fn canvas_cursor(&mut self, ui: &egui::Ui, resp: &egui::Response, rect: egui::Rect, ppp: f32) {
        let ctx = ui.ctx();
        // A mirror axis's pill, which covers the canvas, and its drag wherever it goes.
        let grip = ctx.pointer_hover_pos().filter(|_| resp.contains_pointer());
        if let Some(grip) = self.mirror_grip(grip) {
            // An axis pill wears the drawn resize cursor every other canvas
            // handle does.
            let (icon, bitmap) = match grip {
                crate::mirror::Grip::Axis(true) => resize_cursor(egui::vec2(1.0, 0.0)),
                crate::mirror::Grip::Axis(false) => resize_cursor(egui::vec2(0.0, 1.0)),
                crate::mirror::Grip::Centre => (egui::CursorIcon::Move, None),
            };
            ctx.set_cursor_icon(icon);
            ctx.set_cursor_image(bitmap.and_then(|b| self.cursors.image(ctx, b)));
            return;
        }
        // `hovered` goes false once a drag leaves the widget.
        let on_canvas = resp.hovered() || resp.dragged();
        if !on_canvas {
            return;
        }

        let space = space_down(ui);
        let middle = ui.input(|i| i.pointer.middle_down());
        let panning = matches!(self.drag, Drag::Pan);
        // Space repositions a shape being drawn instead (`reshape_create`).
        let armed = ((space && self.mode == Mode::Normal) || self.tool == Tool::Hand)
            && !matches!(self.drag, Drag::Create { .. });

        // `icon` is the stock fallback when `bitmap` is absent or cannot rasterize.
        let pointer = resp.hover_pos().or(resp.interact_pointer_pos());
        let world = pointer.map(|p| self.to_world(p, rect, ppp));
        let mods = ui.input(|i| i.modifiers);
        let (icon, bitmap) = if self.peeking {
            // A peek takes no press, so the cursor promises none.
            arrow(None)
        } else if panning || middle {
            (egui::CursorIcon::Grabbing, Some(Bitmap::Panning))
        } else if armed {
            (egui::CursorIcon::Grab, Some(Bitmap::Pan))
        } else if self.dropper_armed().is_some() {
            // The loupe is the cursor; its ringed middle pixel is the hotspot.
            (egui::CursorIcon::None, None)
        } else if self.blend_picking() || self.brush_picking() || self.pattern_picking() {
            // *Blend shapes* waits for a path, *Apply brush* for a shape, a
            // pattern for its source: a click takes one.
            (egui::CursorIcon::Crosshair, None)
        } else if self.text.is_some()
            && (resp.dragged() || pointer.is_some_and(|p| self.over_edited_text(p, rect, ppp)))
        {
            // A live text session owns the cursor over its layer; `dragged()`
            // keeps it through a selection that overshoots the box.
            (egui::CursorIcon::Text, Some(Bitmap::IBeam))
        } else if let Some(cursor) = pointer.and_then(|p| self.ruler_cursor(p, rect)) {
            // The ruler bar takes the press from every tool, so the cursor too.
            cursor
        } else if let Some(s) = &self.warp {
            // An open envelope swallows every press but its handles' (`warp_input`),
            // so the selection's resize and rotate cursors would promise a drag.
            let grabbing = s.grab.is_some();
            let over =
                grabbing || pointer.is_some_and(|p| self.warp_handle_at(p, rect, ppp).is_some());
            match over {
                true => handle_cursor(grabbing),
                false => arrow(None),
            }
        } else {
            match self.tool {
                Tool::Frame
                | Tool::Slice
                | Tool::Rect
                | Tool::Ellipse
                | Tool::Polygon
                | Tool::Star
                | Tool::Line
                | Tool::Spiral
                | Tool::Arc
                | Tool::Chart => create_cursor(mods.alt),
                // A line drawn through shapes, as the pencil's is: the crosshair.
                Tool::Knife => create_cursor(false),
                // The same crosshair, badged with how many images are left to place.
                Tool::Image => {
                    match Remaining::of(self.pending_images.len() + self.pending_videos) {
                        Some(n) => (egui::CursorIcon::Crosshair, Some(Bitmap::Loaded(n))),
                        None => create_cursor(mods.alt),
                    }
                }
                Tool::Pen if self.pen_holds_points(mods.ctrl || mods.command) => {
                    self.pen_points_cursor(world)
                }
                Tool::Pen => (
                    egui::CursorIcon::Crosshair,
                    Some(Bitmap::Pen(self.pen_badge(world, mods.alt))),
                ),
                // Over the selected open path's end, a stroke carries it on.
                Tool::Pencil => {
                    let extends = self.drag.is_none()
                        && world.is_some_and(|w| self.pencil_extend_target(w).is_some());
                    (
                        egui::CursorIcon::Crosshair,
                        Some(Bitmap::Pencil(extends.then_some(Badge::Continue))),
                    )
                }
                Tool::Node => match self.point_box_cursor(resp, rect, ppp) {
                    Some(c) => c,
                    None => self.node_cursor(world, mods),
                },
                // An I-beam over a text layer, else the crosshair; not re-read
                // mid-drag. A drag on empty canvas makes a text box, so the plain
                // crosshair, Alt or not.
                Tool::Text => {
                    let world = world.filter(|_| self.drag.is_none());
                    // The press's order: existing text beats an outline.
                    match world {
                        Some(w) if self.text_layer_at(w).is_some() => {
                            (egui::CursorIcon::Text, Some(Bitmap::IBeam))
                        }
                        // An outline under the pointer: a click writes along it.
                        Some(w) if self.rail_at(w).is_some() => {
                            (egui::CursorIcon::Text, Some(Bitmap::TextOnPath))
                        }
                        _ => create_cursor(false),
                    }
                }
                // The loupe arm above answers first; this is the fallback.
                Tool::Eyedropper => (egui::CursorIcon::None, None),
                // What a press would do: merge, or with Alt held, remove.
                Tool::ShapeBuilder => arrow(Some(match mods.alt {
                    true => Badge::Minus,
                    false => Badge::Plus,
                })),
                // Handles get resize cursors from `crop_hover`; a held handle
                // keeps its own wherever the pointer goes.
                // The brush's ring is the cursor while retouching.
                Tool::ImageEdit if self.retouch.is_some() => (egui::CursorIcon::None, None),
                Tool::ImageEdit => match self.drag {
                    Drag::CropPan { .. } => (egui::CursorIcon::Grabbing, Some(Bitmap::Panning)),
                    Drag::CropResize { id, handle, .. } => match self.crop_frame(id) {
                        Some((world, _)) => crop_handle_cursor(world, handle),
                        None => arrow(None),
                    },
                    _ => match self.crop_hover(resp, rect, ppp) {
                        Some(c) => c,
                        None => arrow(None),
                    },
                },
                // Select and Scale differ only in the rest state.
                Tool::Select | Tool::Scale => {
                    // The press order (`normal_mode_input`): pivot, link dots, handles, guide, rest.
                    if matches!(self.drag, Drag::Pivot { .. })
                        || pointer.is_some_and(|p| self.on_pivot(p, rect, ppp).is_some())
                    {
                        (
                            egui::CursorIcon::Move,
                            Some(Bitmap::Arrow(Some(Badge::Pivot))),
                        )
                    } else if matches!(
                        self.drag,
                        Drag::Link { .. } | Drag::OverlayAt { .. } | Drag::ProtoMark { .. }
                    ) || pointer.is_some_and(|p| {
                        self.link_knob_at(p, rect, ppp).is_some()
                            || self.ghost_at(p)
                            || self.proto_mark_at(p).is_some()
                    }) {
                        // A link dot or a placed overlay's ghost is taken ahead
                        // of the box's handles under it.
                        self.rest_cursor(None)
                    } else {
                        match &self.drag {
                            // A move or marquee passes over handles and guides it
                            // will never grab; zoomed out, the dragged layer's own
                            // handles sit under the pointer the whole way. Alt makes
                            // the move a copy at any point in it.
                            Drag::Move { .. } => match self.alt_clone.is_some() {
                                true => arrow(Some(Badge::Duplicate)),
                                false => self.rest_cursor(None),
                            },
                            // The mode the press fixed, not the keys held now.
                            Drag::Marquee { mode, .. } => match mode {
                                MarqueeMode::Toggle => arrow(Some(Badge::Plus)),
                                MarqueeMode::Subtract => arrow(Some(Badge::Minus)),
                                MarqueeMode::Replace => self.rest_cursor(None),
                            },
                            _ => match self.select_cursor(resp, rect, ppp) {
                                Some(c) => c,
                                None => match pointer {
                                    Some(p) => match self.guide_cursor(p, rect, ppp) {
                                        Some(c) => c,
                                        None => self.select_rest_cursor(ui, p, rect, ppp),
                                    },
                                    None => self.rest_cursor(None),
                                },
                            },
                        }
                    }
                }
                Tool::Hand => (egui::CursorIcon::Default, None),
            }
        };
        ctx.set_cursor_icon(icon);
        ctx.set_cursor_image(bitmap.and_then(|b| self.cursors.image(ctx, b)));
    }

    /// The tool's arrow at rest, or `badge` in place of the tool's own: on the
    /// Scale tool a modifier's badge replaces the scale badge.
    fn rest_cursor(&self, badge: Option<Badge>) -> Pointer {
        match badge {
            Some(b) => arrow(Some(b)),
            None => rest_cursor(self.tool),
        }
    }

    /// The Select tool's arrow over a layer or empty canvas, badged with what the
    /// held modifiers make a press there do, in the press's own order.
    fn select_rest_cursor(
        &self,
        ui: &egui::Ui,
        p: egui::Pos2,
        rect: egui::Rect,
        ppp: f32,
    ) -> Pointer {
        let mods = ui.input(|i| i.modifiers);
        let over = self.layer_under(ui, p, rect, ppp);
        let badge = if mods.shift {
            Some(Badge::Plus)
        } else if mods.alt {
            // Over a layer a drag duplicates; over empty canvas the marquee removes.
            Some(match over {
                Some(_) => Badge::Duplicate,
                None => Badge::Minus,
            })
        } else if mods.ctrl || mods.command {
            over.map(|_| Badge::Deep)
        } else {
            // A locked selection: a press selects, never moves.
            over.filter(|id| self.session.selection.contains(*id) && self.selection_locked())
                .map(|_| Badge::No)
        };
        self.rest_cursor(badge)
    }

    /// The layer a Select press at `p` would take: `begin_select_drag`'s chain,
    /// without its side effects.
    fn layer_under(
        &self,
        ui: &egui::Ui,
        p: egui::Pos2,
        rect: egui::Rect,
        ppp: f32,
    ) -> Option<NodeId> {
        let world = self.to_world(p, rect, ppp);
        if let Some(slice) = self.selected_slice_at(world) {
            return Some(slice);
        }
        self.frame_label_at(ui, p, rect, ppp)
            .or_else(|| self.pick_leaf(world))
            .or_else(|| self.selected_frame_at(world))
            .or_else(|| self.frame_edge_at(world))
            .map(|leaf| self.pick_preview(leaf, ui))
    }

    /// What the pen's press at `world` would do, as its badge: close on the run's
    /// first anchor, join another open end, continue an open end when no path is
    /// in flight, and convert while Alt breaks the handle being pulled.
    fn pen_badge(&self, world: Option<Point>, alt: bool) -> Option<Badge> {
        let Some(pen) = &self.pen else {
            return world
                .and_then(|w| self.pen_resume_target(w))
                .map(|_| Badge::Continue);
        };
        if pen.shaping {
            return alt.then_some(Badge::Convert);
        }
        let w = world?;
        // The press snaps before its close test, so the badge does too.
        let at = self.pen_point(w, false).0;
        let closes = tools::pen_close_snap(
            &pen.anchors,
            at,
            self.points_per_world(),
            f64::from(PEN_PICK_PX),
        );
        if closes.is_some() {
            return Some(Badge::Close);
        }
        self.pen_join_target(w).map(|_| Badge::Join)
    }

    /// The node tool away from the point box: the pen where its bias arms a verb,
    /// else the node arrow badged with what is under the pointer.
    fn node_cursor(&self, world: Option<Point>, mods: egui::Modifiers) -> Pointer {
        let ctrl = mods.ctrl || mods.command;
        // A path in flight is the pen, or with Ctrl the hand on its points.
        if self.pen.is_some() {
            if self.pen_holds_points(ctrl) {
                return self.pen_points_cursor(world);
            }
            return (
                egui::CursorIcon::Crosshair,
                Some(Bitmap::Pen(self.pen_badge(world, mods.alt))),
            );
        }
        // The armed pen's Ctrl is point editing, without Ctrl's own meanings here.
        let pen = !(self.pen_bias && ctrl);
        let mods = match self.pen_bias {
            true => egui::Modifiers {
                ctrl: false,
                command: false,
                ..mods
            },
            false => mods,
        };
        let resting = self.drag.is_none();
        if resting
            && pen
            && let Some(verb) = world.and_then(|w| self.pen_verb(w))
        {
            let badge = match verb {
                PenVerb::Continue(_) => Badge::Continue,
                PenVerb::Insert(..) => Badge::Plus,
                PenVerb::NewSubpath => Badge::Star,
            };
            return (egui::CursorIcon::Crosshair, Some(Bitmap::Pen(Some(badge))));
        }
        if let Drag::Marquee { mode, .. } = &self.drag {
            return node_arrow(match mode {
                MarqueeMode::Toggle => Some(Badge::Plus),
                MarqueeMode::Subtract => Some(Badge::Minus),
                MarqueeMode::Replace => None,
            });
        }
        let ctrl = mods.ctrl || mods.command;
        // Mid-drag the badge is the drag's, with the keys it reads live: Ctrl
        // bends a segment, Alt breaks a handle's pair.
        match &self.drag {
            Drag::Segment { .. } => {
                return node_arrow(Some(if ctrl { Badge::Bend } else { Badge::Segment }));
            }
            Drag::Handle { .. } => {
                return node_arrow(Some(if mods.alt { Badge::Convert } else { Badge::Dot }));
            }
            Drag::Points { .. } => return node_arrow(Some(Badge::Anchor)),
            Drag::None => {}
            _ => return node_arrow(None),
        }
        // At rest, in `node_press`'s order: a handle ignores Shift, and Ctrl on an
        // anchor pulls its handles before Shift would select it.
        let grab = world.and_then(|w| self.node_grab(w));
        let badge = match grab {
            Some(NodeGrab::Handle(..)) => Some(if mods.alt { Badge::Convert } else { Badge::Dot }),
            Some(NodeGrab::Anchor(_)) if ctrl => Some(Badge::Convert),
            Some(NodeGrab::Anchor(_)) if mods.shift => Some(Badge::Plus),
            Some(NodeGrab::Anchor(_)) => Some(Badge::Anchor),
            Some(NodeGrab::Segment(..)) if mods.shift => Some(Badge::Plus),
            Some(NodeGrab::Segment(..)) => Some(if ctrl { Badge::Bend } else { Badge::Segment }),
            Some(NodeGrab::Box(_) | NodeGrab::BoxRotate) => None,
            None if mods.shift => Some(Badge::Plus),
            None => mods.alt.then_some(Badge::Minus),
        };
        node_arrow(badge)
    }

    /// What the Select tool's cursor should be over a handle under (or just
    /// outside) the pointer, or through a handle's drag; `None` elsewhere.
    /// Directions are measured in screen space, so they are right on a rotated
    /// layer.
    fn select_cursor(&self, resp: &egui::Response, rect: egui::Rect, ppp: f32) -> Option<Pointer> {
        // The edited gradient's handles, in the press's order.
        if let Some(c) = self.gradient_cursor(resp.hover_pos(), rect, ppp) {
            return Some(c);
        }
        if let Some(c) = self.mesh_cursor(resp.hover_pos(), rect, ppp) {
            return Some(c);
        }
        if let Some(c) = self.width_cursor(resp.hover_pos(), rect, ppp) {
            return Some(c);
        }
        // Mid-gesture the cursor reports the gesture, so a resize dragged past the
        // opposite corner does not flicker.
        let handles = self.selection_handles(rect, ppp);
        match &self.drag {
            // The arc faces from the pivot to the pointer, not the grabbed corner.
            Drag::Rotate { pivot, .. } => {
                let facing = resp
                    .hover_pos()
                    .or_else(|| resp.interact_pointer_pos())
                    .map(|p| Turn::toward(p - self.to_screen(*pivot, rect, ppp)))
                    .unwrap_or_default();
                return Some((egui::CursorIcon::Grabbing, Some(Bitmap::Rotate(facing))));
            }
            Drag::Resize { handle, .. } => {
                return handles.map(|h| resize_cursor(h.screen_direction(*handle)));
            }
            // Along the side, held even if Ctrl is let go part way.
            Drag::Skew { handle, .. } => {
                return handles.map(|h| skew_cursor(h.screen_tangent(*handle)));
            }
            Drag::LineEnd { .. } | Drag::RailOffset { .. } | Drag::ShapeHandle { .. } => {
                return Some(handle_cursor(true));
            }
            Drag::Spacing { id, band, .. } => return Some(self.spacing_cursor(*id, *band)),
            Drag::LooseGap { .. } | Drag::LooseReorder { .. } => return self.loose_cursor(None),
            _ => {}
        }
        let p = resp.hover_pos()?;

        // A shape's corner or arc dot, in the press's order: ahead of the box
        // handles, whose sides and corners it may sit on.
        if let Some(c) = self.shape_handle_cursor(self.shape_handle_at(p, rect, ppp)) {
            return Some(c);
        }

        // A selected set's `+` resolves ahead of the box handles, as the press
        // does: the plain arrow, since no control shows a pointing hand.
        if self.set_plus_at(p, rect, ppp).is_some() {
            return Some(arrow(None));
        }

        // A line's ends, then the rail handle, in the press's order.
        if self.grab_line_end(p, rect, ppp).is_some()
            || self.grab_rail_handle(p, rect, ppp).is_some()
        {
            return Some(handle_cursor(false));
        }

        // A spacing band, in the press's order.
        if let Some((s, i)) = self.spacing_at(p, rect, ppp) {
            return Some(self.spacing_cursor(s.id, s.bands[i].kind));
        }
        if let Some(c) = self.loose_cursor(self.loose_at(p, rect, ppp)) {
            return Some(c);
        }

        let h = handles?;
        let skewing = resp.ctx.input(|i| i.modifiers.ctrl || i.modifiers.command);
        match h.armed(p, skewing)? {
            Armed::Resize(handle) => Some(resize_cursor(h.screen_direction(handle))),
            Armed::Skew(handle) => Some(skew_cursor(h.screen_tangent(handle))),
            Armed::Rotate(handle) => Some((
                egui::CursorIcon::Grab,
                Some(Bitmap::Rotate(Turn::toward(h.screen_direction(handle)))),
            )),
        }
    }

    /// The arrow for a corner of the point box, or `None` anywhere else in the
    /// node tool. Measured on screen from the box's centre.
    fn point_box_cursor(
        &self,
        resp: &egui::Response,
        rect: egui::Rect,
        ppp: f32,
    ) -> Option<Pointer> {
        let id = self.edited_path()?;
        let turning = |pivot: Point, at: Option<egui::Pos2>| {
            let facing = at
                .map(|p| Turn::toward(p - self.to_screen(pivot, rect, ppp)))
                .unwrap_or_default();
            (egui::CursorIcon::Grabbing, Some(Bitmap::Rotate(facing)))
        };
        if let Drag::PointRotate { pivot, .. } = self.drag {
            let at = resp.hover_pos().or_else(|| resp.interact_pointer_pos());
            return Some(turning(pivot, at));
        }
        let (handle, box_) = match self.drag {
            Drag::PointBox { handle, box_, .. } => (handle, box_),
            Drag::None => {
                let p = resp.hover_pos()?;
                let box_ = self.point_box(id)?;
                match self.node_grab(self.to_world(p, rect, ppp))? {
                    NodeGrab::Box(handle) => (handle, box_),
                    // Armed but not yet turning: the open hand.
                    NodeGrab::BoxRotate => {
                        let (_, bitmap) = turning(box_.center(), Some(p));
                        return Some((egui::CursorIcon::Grab, bitmap));
                    }
                    _ => return None,
                }
            }
            _ => return None,
        };
        let out = self.to_screen(box_handle_at(box_, handle), rect, ppp)
            - self.to_screen(box_.center(), rect, ppp);
        Some(resize_cursor(out))
    }

    // --- normal mode ------------------------------------------------------

    fn normal_mode_input(
        &mut self,
        ui: &mut egui::Ui,
        resp: &egui::Response,
        rect: egui::Rect,
        ppp: f32,
    ) {
        // The button is still down after a cancel; sit the press out, or a short
        // cancelled drag comes back as a `clicked()`.
        if self.gesture_cancelled {
            return;
        }

        // The auto-scroll total resets here, above the tool routing, since the
        // pen, node and image-edit inputs return before `finish_drag`. Safe
        // against a cancel because `cancel_gesture` sets `gesture_cancelled` first.
        if resp.drag_started() || resp.drag_stopped() {
            self.autopan_total = Vec2::ZERO;
        }

        let handles = self.selection_handles(rect, ppp);
        let (shift, alt) = ui.input(|i| (i.modifiers.shift, i.modifiers.alt));
        let space = space_down(ui);
        // Space arms a pan from any tool, so it outranks the tool's own gesture.
        let panning_armed = space
            || self.tool == Tool::Hand
            || resp.dragged_by(egui::PointerButton::Middle)
            || self.right_pan(resp);

        // An armed eyedropper owns every press an armed pan does not, chrome included.
        if self.dropper_armed().is_some() && !panning_armed && !matches!(self.drag, Drag::Pan) {
            self.dropper_input(ui, resp, rect, ppp);
            return;
        }

        // *Blend shapes* waiting for a path owns every press an armed pan does
        // not: a click on a path it can follow takes it, any other does nothing.
        if self.blend_picking() && !panning_armed && !matches!(self.drag, Drag::Pan) {
            if resp.clicked()
                && let Some(p) = resp.interact_pointer_pos()
            {
                let world = self.to_world(p, rect, ppp);
                self.blend_pick_at(world);
            }
            return;
        }

        // A pattern waiting for its source owns presses the same way.
        if self.pattern_picking() && !panning_armed && !matches!(self.drag, Drag::Pan) {
            if resp.clicked()
                && let Some(p) = resp.interact_pointer_pos()
            {
                let world = self.to_world(p, rect, ppp);
                self.pattern_pick_at(world);
            }
            return;
        }

        // *Apply brush* waiting for a shape owns presses the same way.
        if self.brush_picking() && !panning_armed && !matches!(self.drag, Drag::Pan) {
            if resp.clicked()
                && let Some(p) = resp.interact_pointer_pos()
            {
                let world = self.to_world(p, rect, ppp);
                self.brush_pick_at(world);
            }
            return;
        }

        // An open envelope owns every press an armed pan does not, so the selection
        // it wraps cannot change under it (`crate::warp`).
        if self.warp.is_some() && !panning_armed && !matches!(self.drag, Drag::Pan) {
            self.warp_input(ui, resp, rect, ppp);
            return;
        }

        // A mirror axis's pill moves the axis: the pen, the pencil and the node
        // tool sit out its press and drag. Not mid-gesture, whose release they need.
        if !panning_armed
            && matches!(self.drag, Drag::None)
            && self.pen.as_ref().is_none_or(|p| !p.shaping)
            && self.pencil.is_none()
            && self
                .mirror_grip(
                    ui.ctx()
                        .pointer_interact_pos()
                        .filter(|_| resp.contains_pointer()),
                )
                .is_some()
        {
            return;
        }

        // Rulers and guides, ahead of the tools but behind an armed pan and any
        // selection chrome the guide lies across ([`Self::chrome_claims`]).
        let on_handle = resp
            .hover_pos()
            .or(resp.interact_pointer_pos())
            .is_some_and(|p| self.chrome_claims(p, rect, ppp, &handles));
        if !panning_armed
            && !matches!(self.drag, Drag::Pan)
            && self.guide_input(resp, rect, ppp, on_handle)
        {
            return;
        }

        // A path in flight owns the pointer whichever tool armed it, so this
        // sits ahead of the node tool's arm.
        if (self.tool == Tool::Pen || self.pen.is_some())
            && !panning_armed
            && !matches!(self.drag, Drag::Pan)
        {
            self.pen_input(ui, resp, rect, ppp);
            return;
        }

        // A stroke in flight keeps the pencil's input under Space too, or its
        // release would go unseen and the trail follow the hover.
        if self.tool == Tool::Pencil
            && (self.pencil.is_some() || !panning_armed && !matches!(self.drag, Drag::Pan))
        {
            self.pencil_input(ui, resp, rect, ppp);
            return;
        }
        // The shape builder's drag, routed the same way.
        if self.tool == Tool::ShapeBuilder
            && (self.builder.is_some() || !panning_armed && !matches!(self.drag, Drag::Pan))
        {
            self.builder_input(ui, resp, rect, ppp);
            return;
        }
        // And the knife's.
        if self.tool == Tool::Knife
            && (self.knife.is_some() || !panning_armed && !matches!(self.drag, Drag::Pan))
        {
            self.knife_input(ui, resp, rect, ppp);
            return;
        }

        if self.tool == Tool::Node && !panning_armed && !matches!(self.drag, Drag::Pan) {
            self.node_input(ui, resp, rect, ppp);
            return;
        }

        // Routed from here to keep this path's guards (pan, Space, focus).
        if self.tool == Tool::ImageEdit && !panning_armed && !matches!(self.drag, Drag::Pan) {
            match self.retouch.is_some() {
                true => self.retouch_input(ui, resp, rect, ppp),
                false => self.image_edit_input(ui, resp, rect, ppp),
            }
            return;
        }

        // A Space+click is a pan that did not travel.
        let clicked = resp.clicked() && !panning_armed;

        // The Slice tool's click picks the slice under it; elsewhere it makes nothing.
        if clicked
            && self.tool == Tool::Slice
            && let Some(p) = resp.interact_pointer_pos()
        {
            if let Some(id) = self.slice_at(self.to_world(p, rect, ppp)) {
                self.session.selection.set_one(id);
            }
            return;
        }

        // Every creation tool's click, dispatched on the exhaustive `Tool::click_makes`.
        if clicked
            && let Some(answer) = self.tool.click_makes()
            && let Some(p) = resp.interact_pointer_pos()
        {
            let world = self.to_world(p, rect, ppp);
            match answer {
                // Existing text, then an outline, then bare canvas — the cursor arm's order.
                ClickCreate::TextNode => match self.text_layer_at(world) {
                    Some(id) => self.begin_edit_text(Some(id), Some(world)),
                    None => match self.rail_at(world) {
                        Some(path) => self.begin_text_on_path(path, world),
                        None => self.begin_text(world),
                    },
                },
                ClickCreate::FittedImage => self.place_image_at(self.pixel_point(world)),
                ClickCreate::DefaultBox => self.click_create(world, alt),
            }
            return;
        }

        // The edited gradient's handles select a stop, its bare guide adds one.
        if clicked
            && let Some(p) = resp.interact_pointer_pos()
            && self.gradient_click(p, rect, ppp)
        {
            return;
        }
        // The edited mesh's points pick, its bare lines add a line.
        if clicked
            && let Some(p) = resp.interact_pointer_pos()
            && self.mesh_click(p, rect, ppp, ui.input(|i| i.modifiers.shift))
        {
            return;
        }
        // The edited stroke's bare path adds a width point.
        if clicked
            && let Some(p) = resp.interact_pointer_pos()
            && self.width_click(p, rect, ppp)
        {
            return;
        }

        // A selected set's `+`, ahead of every pick: it sits over the set's edge.
        if self.tool.selects()
            && clicked
            && let Some(p) = resp.interact_pointer_pos()
            && self.set_plus_at(p, rect, ppp).is_some()
        {
            self.add_variant();
            return;
        }

        // A flow's chip plays that flow over the canvas.
        if clicked
            && let Some(p) = resp.interact_pointer_pos()
            && let Some(flow) = self.flow_chip_at(ui, p, rect, ppp)
        {
            let ctx = ui.ctx().clone();
            self.play_at(
                &ctx,
                mastik_play::Start::Flow(flow),
                crate::player::Place::Over,
                false,
            );
            return;
        }

        // A click on a prototype mode link dot links nothing and keeps the selection.
        if self.tool.selects()
            && clicked
            && let Some(p) = resp.interact_pointer_pos()
            && self.link_knob_at(p, rect, ppp).is_some()
        {
            self.session.info("Drag the dot onto a frame to link to it");
            return;
        }
        // Nor does a click on a placed overlay's ghost, which only drags.
        if self.tool.selects()
            && clicked
            && let Some(p) = resp.interact_pointer_pos()
            && self.ghost_at(p)
        {
            return;
        }
        // A click on a connector opens its action on the layer holding it.
        if self.tool.selects()
            && clicked
            && let Some(p) = resp.interact_pointer_pos()
            && let Some(at) = self.connector_at(p, rect, ppp)
        {
            self.open_link(at);
            return;
        }

        if self.tool.selects()
            && clicked
            && let Some(p) = resp.interact_pointer_pos()
        {
            // A click that is not on a connector picks no interaction.
            self.proto.block = None;
            let world = self.to_world(p, rect, ppp);
            let leaf = self.pick_at_pointer(ui, p, world, rect, ppp);
            // Counted by `ui::double_clicked`, not egui's.
            if crate::ui::double_clicked(ui, resp) {
                self.double_click_pick(leaf, world);
            } else {
                let picked = leaf.map(|id| self.pick_for_click(id, ui));
                match picked {
                    // Alt+Shift designates the key layer (§9.4); Ctrl+Shift stays
                    // deep-select plus extend.
                    Some(id) if alt && shift => self.designate_key(id),
                    Some(id) if shift => self.session.selection.toggle(id),
                    Some(id) => self.session.selection.set_one(id),
                    // Clicking nothing leaves the group you had stepped into.
                    None if !shift => {
                        self.entered_group = None;
                        self.session.selection.clear();
                    }
                    None => {}
                }
            }
        }

        if resp.drag_started()
            && let Some(p) = resp.interact_pointer_pos()
        {
            let world = self.to_world(p, rect, ppp);
            // The Slice tool stays armed over the slice it just cut, whose handles
            // show: a press on one resizes it rather than cutting another.
            let origin = ui.input(|i| i.pointer.press_origin()).unwrap_or(p);
            let on_handle = self.tool == Tool::Slice
                && handles
                    .as_ref()
                    .is_some_and(|h| h.armed(origin, false).is_some());
            if panning_armed {
                self.drag = Drag::Pan;
            } else if on_handle {
                self.begin_select_drag(ui, p, rect, ppp, &handles, shift);
            } else if self.tool.drags_a_box() {
                // The start corner takes the grid but no constraint: no extent yet.
                self.begin_create(self.pixel_point(world));
            } else if self.tool.selects() {
                self.begin_select_drag(ui, p, rect, ppp, &handles, shift);
            }
        }

        if resp.dragged()
            && let Some(p) = resp.interact_pointer_pos()
        {
            let world = self.to_world(p, rect, ppp);
            self.update_drag(ui, resp, world, shift, alt);
        }

        if resp.drag_stopped() {
            let world = resp
                .interact_pointer_pos()
                .map(|p| self.to_world(p, rect, ppp));
            self.finish_drag(world, shift, alt);
        }
    }

    // --- what a click on a grouped layer actually selects --------------------

    /// Turn the leaf the hit test found into the node a click should select.
    ///
    /// A click on any part of a group selects the whole group. Ctrl reaches the
    /// leaf; Ctrl+Alt picks the outermost group's immediate child. Inside
    /// `entered_group` ([`Self::double_click_pick`]) the chain stops at that group.
    pub(crate) fn pick_for_click(&mut self, leaf: NodeId, ui: &egui::Ui) -> NodeId {
        // A click outside the entered group ends the isolation before the chain
        // is built.
        if let Some(g) = self.entered_group
            && !mastik_core::is_within(&self.session.doc, leaf, g)
        {
            self.entered_group = None;
        }
        let picked = self.pick_preview(leaf, ui);

        // Ctrl-reaching into a group opens the isolation a double-click does; after
        // `pick_preview`, which must see the old scope.
        if ui.input(|i| i.modifiers.ctrl || i.modifiers.command)
            && let Some(outermost) =
                mastik_core::group_chain(&self.session.doc, leaf, self.entered_group).first()
        {
            self.entered_group = Some(*outermost);
        }
        picked
    }

    /// [`Self::pick_for_click`] without the side effect, for the hover outline.
    fn pick_preview(&self, leaf: NodeId, ui: &egui::Ui) -> NodeId {
        let (ctrl, alt) = ui.input(|i| (i.modifiers.ctrl || i.modifiers.command, i.modifiers.alt));
        let chain = mastik_core::group_chain(&self.session.doc, leaf, self.entered_group);
        pick_from_chain(ctrl, alt, &chain, leaf)
    }

    /// The template of list `leaf` when `world` lands on one of its copies.
    fn copy_template_at(&self, leaf: NodeId, world: Point) -> Option<NodeId> {
        let doc = &self.session.doc;
        let list = doc.get(leaf)?.list()?;
        let res = &self.session.resolved;
        list.copies
            .iter()
            .any(|c| res.world_bounds(*c).is_some_and(|b| b.contains(world)))
            .then(|| mastik_core::list::template(doc, leaf))
            .flatten()
    }

    /// A double-click goes one level in: steps into a group, opens a text node,
    /// crops a picture, or opens a path for point editing.
    ///
    /// One level means one: descend while there is a group to enter
    /// (`entered_group` remembers how far), then open the content.
    pub(crate) fn double_click_pick(&mut self, leaf: Option<NodeId>, world: Point) {
        let Some(leaf) = leaf else {
            self.entered_group = None;
            self.session.selection.clear();
            return;
        };
        // A list's copy picks as its list; double-clicked, it selects the template,
        // the one row that is edited, wherever the click landed.
        if let Some(tpl) = self.copy_template_at(leaf, world) {
            self.entered_group = Some(leaf);
            self.session.selection.set_one(tpl);
            return;
        }
        let chain = mastik_core::group_chain(&self.session.doc, leaf, self.entered_group);
        // A chart reached opens its data at the cell behind the clicked mark.
        if chain.is_empty()
            && let Some(chart) = self.session.doc.get(leaf).and_then(|n| n.chart())
        {
            let key = mastik_core::chart_part_at(
                &self.session.resolved,
                &self.session.doc,
                self.session.page,
                leaf,
                world,
            );
            self.session.selection.set_one(leaf);
            // A reference opens its popover on the card rather than the data.
            use mastik_core::chart::PartRole as R;
            if let Some(k) = key
                && matches!(k.role, R::Reference | R::ReferenceLabel | R::Band)
            {
                self.chart_tab = crate::app::ChartTab::References;
                self.open_reference = Some((leaf, k.index));
                return;
            }
            let cell = crate::chart_data::cell_of(chart, key);
            self.open_chart_data(leaf, cell);
            return;
        }
        if let [outermost, rest @ ..] = chain.as_slice() {
            self.entered_group = Some(*outermost);
            self.session
                .selection
                .set_one(rest.first().copied().unwrap_or(leaf));
            return;
        }
        // An instance double-clicked on its own background steps in, as `Enter`
        // does; its group chain starts above it.
        if mastik_core::component::instance_root(&self.session.doc, leaf) == Some(leaf)
            && self.entered_group != Some(leaf)
            && self
                .session
                .doc
                .get(leaf)
                .is_some_and(|n| !n.children().is_empty())
        {
            self.enter_container(leaf, Some(world));
            return;
        }
        if matches!(
            self.session.doc.get(leaf).map(|n| n.kind()),
            Some(NodeKind::Text { .. })
        ) {
            self.begin_edit_text(Some(leaf), Some(world));
            return;
        }
        // A picture's only door to image editing; behind text (an image-filled
        // text node is type first).
        if self
            .session
            .doc
            .get(leaf)
            .and_then(|n| tools::croppable_fill(n.paint()))
            .is_some()
        {
            self.begin_image_edit(leaf);
            return;
        }
        if self.edit_points_of(leaf) {
            return;
        }
        self.session.selection.set_one(leaf);
    }

    /// Take the node tool to `id`'s points: a path's own, or a primitive's through
    /// a trial outline ([`Self::begin_trial_outline`]). Answers whether `id` is
    /// either; a locked one is refused with a word, since nothing in `tools/`
    /// re-checks the lock once armed. The double-click and `Enter` both come here.
    pub(crate) fn edit_points_of(&mut self, id: NodeId) -> bool {
        let pointed = self.session.doc.get(id).is_some_and(|n| {
            mastik_core::build::can_outline(n.kind()) || matches!(n.kind(), NodeKind::Path { .. })
        });
        if !pointed {
            return false;
        }
        if mastik_core::is_effectively_locked(&self.session.doc, id) {
            self.session
                .info("This layer is locked — unlock it to edit its points");
            return true;
        }
        let path = match self.is_path(id) {
            true => id,
            false => match self.begin_trial_outline(id) {
                Some(path) => path,
                None => return false,
            },
        };
        self.session.selection.set_one(path);
        self.points.clear();
        self.choose_tool(Tool::Node);
        self.session.info(
            "Editing points: drag an anchor, a handle or a segment, Ctrl+drag to shape the \
             curve; double-click a segment to add a point; Delete to remove",
        );
        true
    }

    /// Outline shape `id` (a rect, oval, polygon, star, line, spiral or arc) into
    /// the path it traces, on trial: [`Self::settle_trial_outline`] takes it back
    /// if point editing ends with nothing changed. Answers the path it made.
    fn begin_trial_outline(&mut self, id: NodeId) -> Option<NodeId> {
        let outlinable = self.session.doc.get(id).is_some_and(|n| {
            mastik_core::build::can_outline(n.kind()) && !matches!(n.kind(), NodeKind::Path { .. })
        });
        if !outlinable {
            return None;
        }
        let before = self.session.mark();
        // A layer an instance holds is refused here; the double-click then selects it.
        let Ok((tx, path)) = mastik_core::build::outline(
            &self.session.doc,
            &self.session.resolved,
            &mut self.session.ids,
            id,
        ) else {
            return None;
        };
        self.name_step_as(crate::menu::Item::OutlineShape);
        if !self.commit_edit(tx) {
            return None;
        }
        self.trial_outline = Some(TrialOutline {
            shape: id,
            path,
            before,
            revision: self.session.revision(),
        });
        Some(path)
    }

    /// End a trial outline once its path is no longer being point-edited: when
    /// the document has not moved since the outline, nothing was edited, so it is
    /// taken back with no redo left and no unsaved mark, and the shape is selected
    /// in the path's place. An edit undone again still counts as an edit. Run
    /// every frame, before the canvas reads its tools.
    pub(crate) fn settle_trial_outline(&mut self) {
        let Some(t) = &self.trial_outline else {
            return;
        };
        if self.tool == Tool::Node && self.session.selection.ids() == [t.path] {
            return;
        }
        self.end_trial_outline();
    }

    /// End the trial outline now, taking the outline back if nothing was edited:
    /// for a document leaving the fields, which must not save or park the trial.
    pub(crate) fn end_trial_outline(&mut self) {
        let Some(t) = self.trial_outline.take() else {
            return;
        };
        if self.session.revision() != t.revision {
            return;
        }
        // Read first: taking the step back drops the path from the selection.
        let held = self.session.selection.contains(t.path);
        if self.session.take_back() {
            self.session.rewind(&t.before);
            self.points.clear();
            if held {
                self.session.selection.set_one(t.shape);
            }
        }
    }

    /// `Alt+Shift`+click: make `id` the key — the layer align aligns *to*, and the
    /// base operand of a boolean.
    ///
    /// Inside a `Boolean`, operand order is child order (`boolean::evaluate`), so
    /// it is an undoable reorder to index 0; elsewhere a designation on the selection.
    pub(crate) fn designate_key(&mut self, id: NodeId) {
        let parent = self.session.doc.get(id).and_then(|n| n.parent());
        if let Some(parent) = parent
            && let Some(op) = match self.session.doc.get(parent).map(|n| n.kind()) {
                Some(NodeKind::Boolean { op }) => Some(*op),
                _ => None,
            }
        {
            let tx = Transaction(vec![Operation::Reorder { id, index: 0 }]);
            self.name_step_as(crate::menu::Item::MakeBaseOperand);
            if self.session.commit(tx) {
                // Only `Subtract` reads the order; say so for the others.
                self.session.info(match op {
                    mastik_core::BoolOp::Subtract => "Base operand",
                    _ => "Moved to the bottom — this operation ignores operand order",
                });
            }
            return;
        }
        // An unselected layer is added first, so the key has a selection to be in.
        if !self.session.selection.contains(id) {
            self.session.selection.add(id);
        }
        self.session.selection.set_key(id);
    }

    /// Whether the selection chrome would claim a press at `screen` — the rungs
    /// [`Self::begin_select_drag`] walks, as a yes/no for `rulers::guide_input`.
    /// A parallel ladder; `a_guide_does_not_steal_a_press_the_chrome_claims`
    /// asserts the two agree.
    fn chrome_claims(
        &self,
        screen: egui::Pos2,
        rect: egui::Rect,
        ppp: f32,
        handles: &Option<Handles>,
    ) -> bool {
        self.on_pivot(screen, rect, ppp).is_some()
            || self.link_knob_at(screen, rect, ppp).is_some()
            || self.ghost_at(screen)
            || self.proto_mark_at(screen).is_some()
            || self.gradient_claims(screen, rect, ppp)
            || self.mesh_claims(screen, rect, ppp)
            || self.width_claims(screen, rect, ppp)
            || self.set_plus_at(screen, rect, ppp).is_some()
            || self.shape_handle_at(screen, rect, ppp).is_some()
            || (self.line_ends(rect, ppp).is_some()
                && self.grab_line_end(screen, rect, ppp).is_some())
            || self.grab_rail_handle(screen, rect, ppp).is_some()
            || handles
                .as_ref()
                .is_some_and(|h| h.armed(screen, false).is_some())
            || self.spacing_at(screen, rect, ppp).is_some()
            || self.loose_at(screen, rect, ppp).is_some()
    }

    fn begin_select_drag(
        &mut self,
        ui: &egui::Ui,
        screen: egui::Pos2,
        rect: egui::Rect,
        ppp: f32,
        handles: &Option<Handles>,
        shift: bool,
    ) {
        let world = self.to_world(screen, rect, ppp);

        // What was grabbed is decided at the press origin, not past egui's drag
        // threshold, so it matches what the cursor promised.
        let grab = ui.input(|i| i.pointer.press_origin()).unwrap_or(screen);
        let grab_world = self.to_world(grab, rect, ppp);

        if let Some(target) = self.on_pivot(grab, rect, ppp) {
            self.drag = Drag::Pivot { target };
            return;
        }

        // Prototype mode's link dots, over the box handles they sit on. A
        // hovered layer's dot selects it, so the Interactions card shows the link.
        if let Some((from, edge)) = self.link_knob_at(grab, rect, ppp) {
            if self.session.selection.single() != Some(from) {
                self.session.selection.set(vec![from]);
            }
            self.drag = Drag::Link { from, edge };
            return;
        }

        // A manual overlay's ghost, over the artwork it hangs above.
        if self.ghost_at(grab)
            && let Some(p) = self.overlay_placing()
        {
            self.drag = Drag::OverlayAt {
                action: p.at,
                grab: grab_world,
                from: p.offset,
                now: p.offset,
            };
            return;
        }

        // A snap point's ghost or a scroll trigger's line, over the artwork.
        if let Some(mark) = self.proto_mark_at(grab)
            && let Some(from) = self.proto_mark_value(mark)
        {
            self.drag = Drag::ProtoMark {
                mark,
                grab: grab_world,
                from,
                now: from,
            };
            return;
        }

        // The edited gradient's handles and stops, over the artwork they sit on.
        if self.begin_gradient_drag(grab, rect, ppp) {
            return;
        }
        // The edited mesh's points and handles, and a Shift-drag's box pick.
        if self.begin_mesh_drag(grab, rect, ppp, shift) {
            return;
        }
        // The edited stroke's width handles, likewise.
        if self.begin_width_drag(grab, rect, ppp) {
            return;
        }

        // A press that slides off a set's `+` starts nothing.
        if self.set_plus_at(grab, rect, ppp).is_some() {
            return;
        }

        // A shape's corner or arc dot, ahead of the box handles it may sit on.
        let alt = ui.input(|i| i.modifiers.alt);
        if self.begin_shape_drag(grab, rect, ppp, alt) {
            return;
        }

        if let Some((id, _, _)) = self.line_ends(rect, ppp)
            && let Some(which) = self.grab_line_end(grab, rect, ppp)
        {
            self.drag = Drag::LineEnd { id, which };
            return;
        }

        if let Some(id) = self.grab_rail_handle(grab, rect, ppp) {
            self.drag = Drag::RailOffset { id };
            return;
        }

        if let Some(h) = handles {
            let skewing = ui.input(|i| i.modifiers.ctrl || i.modifiers.command);
            match h.armed(grab, skewing) {
                Some(Armed::Resize(handle)) => {
                    self.drag = Drag::Resize {
                        target: h.target,
                        handle,
                    };
                    return;
                }
                Some(Armed::Skew(handle)) => {
                    self.drag = Drag::Skew {
                        target: h.target,
                        handle,
                        press: world,
                        lean: Affine::IDENTITY,
                    };
                    return;
                }
                Some(Armed::Rotate(_)) => {
                    let v = world - h.pivot;
                    self.drag = Drag::Rotate {
                        target: h.target,
                        pivot: h.pivot,
                        start: v.y.atan2(v.x),
                        turn: Affine::IDENTITY,
                    };
                    return;
                }
                None => {}
            }
        }

        // A selected container's gap or padding band, ahead of the artwork, whose
        // Alt+Shift drag is a constrained duplicate.
        if self.begin_spacing_drag(grab, rect, ppp) {
            return;
        }
        // A loose run's gap band or centre dot, ahead of the layers it lies over.
        if self.begin_loose_drag(grab, rect, ppp) {
            return;
        }

        // A selected slice's inside, ahead of the art under it the press would
        // otherwise pass through to.
        if self.selected_slice_at(grab_world).is_some() {
            if !self.selection_locked() {
                self.drag = Drag::Move { anchor: world };
            }
            return;
        }

        // A click's `pick_at_pointer` chain, with a selected frame's whole box
        // ahead of the layers in it: a drag anywhere over a selected frame moves
        // the frame, not what it holds. Ctrl grabs nothing, so the drag draws a
        // marquee over the layers.
        let over = ui.input(|i| i.modifiers.ctrl || i.modifiers.command);
        let grabbed = (!over)
            .then(|| {
                self.frame_label_at(ui, grab, rect, ppp)
                    .or_else(|| self.selected_frame_at(grab_world))
                    .or_else(|| self.pick_leaf(grab_world))
                    .or_else(|| self.frame_edge_at(grab_world))
            })
            .flatten();
        match grabbed {
            Some(leaf) => {
                let top = self.pick_for_click(leaf, ui);
                if !self.session.selection.contains(top) {
                    if shift {
                        self.session.selection.add(top);
                    } else {
                        self.session.selection.set_one(top);
                    }
                }
                // A locked selection is not dragged; the press still selected.
                if self.selection_locked() {
                    return;
                }
                self.drag = Drag::Move { anchor: world };
            }
            None => {
                self.entered_group = None;
                self.drag = Drag::Marquee {
                    // The press, not where the drag was recognised.
                    origin: grab_world,
                    mode: MarqueeMode::from_modifiers(shift, ui.input(|i| i.modifiers.alt)),
                    base: Box::new(self.session.selection.clone()),
                    points: None,
                    lasso: self.lasso.then(|| vec![grab_world]),
                };
            }
        }
    }

    fn update_drag(
        &mut self,
        ui: &mut egui::Ui,
        resp: &egui::Response,
        world: Point,
        shift: bool,
        alt: bool,
    ) {
        // Ahead of the match, which borrows the drag it reads.
        if matches!(self.drag, Drag::Gradient { .. }) {
            self.update_gradient_drag(world, shift);
            ui.ctx().request_repaint();
            return;
        }
        if matches!(self.drag, Drag::Mesh { .. } | Drag::MeshPick { .. }) {
            self.update_mesh_drag(world, shift, alt);
            ui.ctx().request_repaint();
            return;
        }
        if matches!(self.drag, Drag::EffectHandle { .. }) {
            self.update_handle_drag(world, shift);
            ui.ctx().request_repaint();
            return;
        }
        if matches!(self.drag, Drag::WidthPoint { .. }) {
            self.update_width_drag(world, shift, alt);
            ui.ctx().request_repaint();
            return;
        }
        // The ghost follows the pointer in whole points, snapping as a moved
        // layer does; the chrome ghost is rebuilt from it next frame.
        if let Drag::OverlayAt { grab, from, .. } = self.drag {
            let (to, _) = self.snapped_overlay(from, grab, world, shift);
            if let Drag::OverlayAt { now, .. } = &mut self.drag {
                *now = to;
            }
            ui.ctx().request_repaint();
            return;
        }
        if let Drag::ProtoMark {
            mark, grab, from, ..
        } = self.drag
        {
            let alt = ui.input(|i| i.modifiers.alt);
            let (to, _) = self.moved_proto_mark(mark, grab, from, world, shift, alt);
            if let Drag::ProtoMark { now, .. } = &mut self.drag {
                *now = to;
            }
            ui.ctx().request_repaint();
            return;
        }
        match &self.drag {
            Drag::Pan => self.pan_by_drag(ui, resp),
            Drag::Move { anchor } => {
                let raw = world - *anchor;
                // Alt turns the move into a copy at any point in the drag; synced
                // first, since whether the originals are snap targets hangs on it.
                self.sync_alt_clone(alt);
                let (delta, _) = self.snapped_move(raw, shift);
                match &mut self.alt_clone {
                    Some(clone) => {
                        clone.delta = delta;
                        let tx = self.clone_tx(delta);
                        let leaving = !self.leaving_their_frames(delta).is_empty();
                        self.session.set_preview_escaping_ghosts(&tx, leaving);
                    }
                    None => {
                        if let Some(tx) = self.move_preview_tx(delta) {
                            let leaving = self.leaving_their_frames(delta);
                            self.session.set_preview_escaping(&tx, &leaving);
                        }
                    }
                }
            }
            Drag::Resize { target, handle } => {
                let (at, _) = self.snapped_resize(*target, *handle, world);
                let tx =
                    self.resize_tx(*target, *handle, at, self.resize_opts(*target, shift, alt));
                self.session.set_preview(&tx);
                // The Transform card's Scale field reads out the drag; its valve
                // fires only on the field's own engagement.
                if self.tool == Tool::Scale {
                    self.scale_pct = self.live_scale_pct().unwrap_or(100.0);
                }
            }
            Drag::LineEnd { id, which } => {
                let tx = self.line_end_tx(*id, *which, world, shift);
                self.session.set_preview(&tx);
            }
            Drag::RailOffset { id } => {
                let tx = self.rail_offset_tx(*id, world);
                self.session.set_preview(&tx);
            }
            // Modifiers are read every frame, so they can change mid-drag.
            Drag::Spacing { .. } => {
                if let Some((tx, ..)) = self.band_drag_tx(world, shift, alt) {
                    self.session.set_preview(&tx);
                }
            }
            Drag::LooseGap { .. } | Drag::LooseReorder { .. } => {
                if let Some((tx, _)) = self.loose_drag_tx(world, shift) {
                    self.session.set_preview(&tx);
                }
            }
            Drag::ShapeHandle { .. } => self.preview_shape_drag(world, shift),
            // `node_input` and `pen_input` run first and own their drags end to end.
            Drag::Points { .. }
            | Drag::Handle { .. }
            | Drag::Segment { .. }
            | Drag::PointBox { .. }
            | Drag::PointRotate { .. }
            | Drag::PenPoint { .. } => {}
            // Unsnapped to guides, since the pointer stands for an angle.
            Drag::Skew {
                target,
                handle,
                press,
                ..
            } => {
                let (target, handle, press) = (*target, *handle, *press);
                let (tx, lean) = self.skew_tx(target, handle, press, world, shift);
                self.session.set_preview(&tx);
                // Stored from the transaction's own computation so the drawn frame agrees.
                if let Drag::Skew { lean: slot, .. } = &mut self.drag {
                    *slot = lean;
                }
            }
            Drag::Rotate {
                target,
                pivot,
                start,
                ..
            } => {
                let (target, pivot, start) = (*target, *pivot, *start);
                let (tx, turn) = self.rotate_tx(target, pivot, start, world, shift);
                self.session.set_preview(&tx);
                if let Drag::Rotate { turn: slot, .. } = &mut self.drag {
                    *slot = turn;
                }
            }
            Drag::Create { .. } => {
                // The mid-draw keys act before the box is rebuilt from the gesture.
                self.reshape_create(ui, world);
                let Drag::Create { start, shape, .. } = &self.drag else {
                    return;
                };
                let (from, to) = self.create_box(*shape, *start, world, shift, alt);
                if let Some(tx) = self.create_tx(from, to) {
                    self.session.set_preview(&tx);
                }
            }
            // Selects as it goes, so the layers it takes light up under it.
            Drag::Marquee { .. } => {
                self.extend_lasso(world);
                let Drag::Marquee {
                    origin,
                    mode,
                    base,
                    lasso,
                    ..
                } = &self.drag
                else {
                    return;
                };
                let (origin, mode, base, lasso) = (*origin, *mode, base.clone(), lasso.clone());
                self.apply_marquee(origin, world, mode, &base, lasso.as_deref());
            }
            // Guide and crop drags are owned by `guide_input`/`image_edit_input`;
            // a pivot drag has nothing to preview through the renderer; a gradient's
            // returned above, and so did a ramp's and a width handle's.
            Drag::Gradient { .. }
            | Drag::Mesh { .. }
            | Drag::MeshPick { .. }
            | Drag::EffectHandle { .. }
            | Drag::WidthPoint { .. }
            | Drag::CropPan { .. }
            | Drag::CropResize { .. }
            | Drag::Pivot { .. }
            | Drag::Link { .. }
            | Drag::OverlayAt { .. }
            | Drag::ProtoMark { .. }
            | Drag::Guide(_)
            | Drag::TextSelect
            | Drag::None => {}
        }
        ui.ctx().request_repaint();
    }

    fn finish_drag(&mut self, world: Option<Point>, shift: bool, alt: bool) {
        let drag = std::mem::replace(&mut self.drag, Drag::None);
        // Only a cancel unwinds the auto-scroll.
        self.autopan_total = Vec2::ZERO;
        let Some(world) = world else {
            self.alt_clone = None;
            self.session.clear_preview();
            return;
        };
        match drag {
            Drag::Move { anchor } => {
                let raw = world - anchor;
                if raw.hypot() > 1e-4 {
                    self.sync_alt_clone(alt);
                    let (delta, _) = self.snapped_move(raw, shift);
                    // Built with the drag back in place: whether an in-flow item
                    // leaves its layout is read off the drag's pointer (`move_pointer`).
                    self.drag = Drag::Move { anchor };
                    let built = match &self.alt_clone {
                        Some(_) => self.clone_tx(delta),
                        None => self.move_tx(delta),
                    };
                    self.drag = Drag::None;
                    match &self.alt_clone {
                        Some(clone) => {
                            let roots: Vec<NodeId> = clone.copies.iter().map(|c| c.root).collect();
                            let tx = built;
                            self.session.name_step("Duplicate", icon::COPY_SIMPLE);
                            if self.session.commit(tx) {
                                // The copy is what stays selected.
                                self.session.selection.set(roots);
                            }
                        }
                        None => {
                            // Asked before the commit, so a refused drop says why.
                            let refused_set = self.drops_into_a_set_of_another_kind(delta);
                            self.session.name_step("Move", icon::ARROWS_OUT_CARDINAL);
                            if self.session.commit(built)
                                && let Some(why) = refused_set
                            {
                                self.session.info(why);
                            }
                        }
                    }
                }
                self.alt_clone = None;
            }
            Drag::Resize { target, handle } => {
                let (at, _) = self.snapped_resize(target, handle, world);
                let tx = self.resize_tx(target, handle, at, self.resize_opts(target, shift, alt));
                // The Scale tool's drag is a scale, as its row's is, which
                // *Transform again* learns by the name.
                match self.tool {
                    Tool::Scale => self.session.name_step("Scale", icon::RESIZE),
                    _ => self.session.name_step("Resize", icon::ARROWS_OUT),
                }
                self.session.commit(tx);
            }
            Drag::LineEnd { id, which } => {
                let tx = self.line_end_tx(id, which, world, shift);
                self.session.name_step("Resize", icon::ARROWS_OUT);
                self.session.commit(tx);
            }
            Drag::RailOffset { id } => {
                let tx = self.rail_offset_tx(id, world);
                self.session.name_step("Path offset", icon::TEXT_T);
                self.session.commit(tx);
            }
            Drag::Gradient {
                id,
                slot,
                grab,
                from,
            } => self.finish_gradient_drag(id, slot, grab, &from, world, shift),
            Drag::Mesh {
                id,
                slot,
                grab,
                from,
                press,
            } => self.finish_mesh_drag(id, slot, grab, &from, press, world, (shift, alt)),
            Drag::MeshPick { origin } => self.finish_mesh_pick(origin, world),
            Drag::EffectHandle {
                id,
                index,
                grab,
                from,
                press,
            } => self.finish_handle_drag((id, index, grab), (&from, press), world, shift),
            Drag::WidthPoint {
                id,
                index,
                grab,
                from,
            } => self.finish_width_drag((id, index, grab), &from, world, (shift, alt)),
            // A release where every slot already draws the value commits nothing,
            // compared against the drawn value so a bound slot is right.
            drag @ Drag::Spacing { id, band, .. } => {
                self.drag = drag;
                let built = self.band_drag_tx(world, shift, alt);
                self.drag = Drag::None;
                let drawn = self.session.doc.resolved_display(id).map(|d| d.spacing());
                match built {
                    Some((tx, value, slots))
                        if !drawn.is_some_and(|s| slots.iter().all(|i| s[*i] == value)) =>
                    {
                        let cut = self.band_drag_cut(&tx);
                        let label = match band {
                            crate::spacing::BandKind::Padding(_) => "Padding",
                            _ => "Gap",
                        };
                        self.session
                            .name_step(label, icon::ARROWS_OUT_LINE_HORIZONTAL);
                        if self.session.commit(tx) && !cut.is_empty() {
                            let (styles, mut vars) = self.session.last_detached().clone();
                            vars.extend(cut);
                            vars.sort();
                            vars.dedup();
                            if let Some(said) = crate::session::said_detached(styles, vars) {
                                self.session.info(said);
                            }
                        }
                    }
                    _ => self.session.clear_preview(),
                }
            }
            drag @ (Drag::LooseGap { .. } | Drag::LooseReorder { .. }) => {
                self.drag = drag;
                self.finish_loose_drag(world, shift);
            }
            drag @ Drag::ShapeHandle { .. } => {
                self.drag = drag;
                self.finish_shape_drag(world, shift);
            }
            // `node_input` commits its own release; `pen_input` ends its own.
            Drag::Points { .. }
            | Drag::Handle { .. }
            | Drag::Segment { .. }
            | Drag::PointBox { .. }
            | Drag::PointRotate { .. }
            | Drag::PenPoint { .. } => {}
            Drag::Skew {
                target,
                handle,
                press,
                ..
            } => {
                let (tx, lean) = self.skew_tx(target, handle, press, world, shift);
                self.session.name_step("Skew", icon::SKEW);
                let before = self.selection_turn_state();
                if self.session.commit(tx) && matches!(target, Target::Selection) {
                    // A set has no stored frame; keep its lean on the selection.
                    let was = self.session.selection.frame();
                    self.session.selection.set_frame(lean * was);
                    self.note_selection_turn(before);
                }
            }
            Drag::Rotate {
                target,
                pivot,
                start,
                ..
            } => {
                let (tx, turn) = self.rotate_tx(target, pivot, start, world, shift);
                self.session.name_step("Rotate", icon::ROTATION);
                let before = self.selection_turn_state();
                if self.session.commit(tx) && matches!(target, Target::Selection) {
                    let was = self.session.selection.frame();
                    self.session.selection.set_frame(turn * was);
                    self.note_selection_turn(before);
                }
            }
            Drag::Create {
                id, start, shape, ..
            } => {
                let screen_len = (world - start).hypot() * self.points_per_world();
                if screen_len > MIN_CREATE_PX {
                    // `create_tx` reads the still-live gesture, so restore it.
                    self.drag = drag_create_again(&drag, id, start);
                    let (from, to) = self.create_box(shape, start, world, shift, alt);
                    self.commit_create(id, shape, from, to);
                } else if shape == Tool::Text {
                    // An out-and-back drag is a click, and for text that still plants
                    // a caret (a shape abandons it); egui's drag threshold exceeds
                    // `MIN_CREATE_PX`, so only a return to the origin gets here.
                    self.drag = Drag::None;
                    self.begin_text(start);
                } else if shape == Tool::Image {
                    self.drag = Drag::None;
                    self.place_image_at(start);
                }
            }
            Drag::Marquee {
                origin,
                mode,
                base,
                lasso,
                ..
            } => self.apply_marquee(origin, world, mode, &base, lasso.as_deref()),
            // `pivot_at` answers `None` back at the centre, which clears the field.
            Drag::Pivot {
                target: Target::Layer(id),
            } => {
                let pivot = self.pivot_at(id, world);
                if self.session.doc.get(id).is_some_and(|n| n.pivot() != pivot) {
                    self.session
                        .name_step("Move origin", icon::CROSSHAIR_SIMPLE);
                    self.session
                        .commit(Transaction(vec![Operation::SetPivot { id, pivot }]));
                }
            }
            // A set's origin is the session's, as its frame is: no history step.
            Drag::Pivot {
                target: Target::Selection,
            } => {
                let f = self.set_pivot_at(world);
                self.session.selection.set_pivot(f);
            }
            Drag::Link { from, .. } => self.drop_link(from, world),
            Drag::OverlayAt { action, now, .. } => self.drop_overlay(action, now),
            Drag::ProtoMark { mark, now, .. } => self.drop_proto_mark(mark, now),
            // Guide and crop releases are finished by their own input paths.
            Drag::CropPan { .. }
            | Drag::CropResize { .. }
            | Drag::Guide(_)
            | Drag::Pan
            | Drag::TextSelect
            | Drag::None => {}
        }
        self.session.clear_preview();
    }

    /// Prepare the copy an Alt-drag will carry, or throw it away when Alt is
    /// released. The capture runs on the edge; ids are minted once, so every
    /// [`Self::clone_tx`] — each preview frame and the commit — is the same copy (§6.2).
    fn sync_alt_clone(&mut self, alt: bool) {
        if !alt {
            self.alt_clone = None;
            return;
        }
        if self.alt_clone.is_some() {
            return;
        }
        let doc = &self.session.doc;
        let mut copies = Vec::new();
        for source in build::outermost(doc, self.session.selection.ids()) {
            let Some(template) = doc.capture_subtree(source) else {
                continue;
            };
            let Some(parent) = doc.get(source).and_then(|n| n.parent()) else {
                continue;
            };
            let Some((mut nodes, root)) =
                mastik_core::remap_subtree(&template, &mut self.session.ids)
            else {
                continue;
            };
            // As duplicate and paste settle a copy: a main's lands as its instance.
            let instance = mastik_core::component::settle_copy(
                doc,
                &template,
                &mut nodes,
                mastik_core::component::MainCopy::Instance,
            );
            copies.push(ClonedSubtree {
                source,
                parent,
                nodes,
                root,
                instance,
            });
        }
        self.alt_clone = (!copies.is_empty()).then_some(AltClone {
            copies,
            delta: Vec2::ZERO,
        });
    }

    /// The transaction that drops the prepared copy `delta` from its original.
    /// The copy lands in the frame the move's rule picks ([`Self::move_destination`]),
    /// just above its original among its siblings, appended otherwise; the ghost
    /// previews in the same slot (`render::Ghost::index`).
    fn clone_tx(&self, delta: Vec2) -> Transaction {
        let Some(clone) = &self.alt_clone else {
            return Transaction::default();
        };
        let res = &self.session.resolved;
        let moved = Affine::translate(delta);
        // The indices already inserted at, per parent — not a count: the selection
        // is in pick order, so an earlier insert may land above this one.
        let mut done: Vec<(NodeId, Vec<usize>)> = Vec::new();
        let mut ops = Vec::new();
        // Copies in one transaction cannot see each other's names yet.
        let mut names = build::CopyNames::default();

        for copy in &clone.copies {
            let Some(old_world) = res.world_transform(copy.source) else {
                continue;
            };
            let parent = self
                .move_destination(copy.source, delta)
                .unwrap_or(copy.parent);
            // Just above the original among its siblings; appended in another frame.
            let above = (parent == copy.parent)
                .then(|| {
                    self.session
                        .doc
                        .get(parent)?
                        .children()
                        .iter()
                        .position(|c| *c == copy.source)
                        .map(|i| i + 1)
                })
                .flatten();
            let base_index = above.unwrap_or_else(|| self.child_count(parent));
            let at = match done.iter_mut().find(|(p, _)| *p == parent) {
                Some((_, seen)) => seen,
                None => {
                    done.push((parent, Vec::new()));
                    &mut done.last_mut().expect("just pushed").1
                }
            };
            let shift = at.iter().filter(|i| **i <= base_index).count();
            at.push(base_index);
            ops.push(Operation::InsertSubtree {
                nodes: copy.nodes.clone(),
                parent,
                index: base_index + shift,
            });
            // Through the destination's world transform, which differs once the
            // copy crosses into a frame.
            let to_world = res.world_transform(parent).unwrap_or(Affine::IDENTITY);
            ops.push(Operation::SetTransform {
                id: copy.root,
                transform: to_world.inverse() * moved * old_world,
            });
            if copy.instance {
                continue;
            }
            let was_called = copy
                .nodes
                .iter()
                .find(|n| n.id() == copy.root)
                .map(|n| n.name().to_string())
                .unwrap_or_default();
            ops.extend(names.rename(&self.session.doc, parent, copy.root, &was_called));
        }
        Transaction(ops)
    }

    /// Where `id` would land if the move committed now: `Some(parent)` when the
    /// move changes its parent, `None` when it stays where it is.
    ///
    /// An in-flow item stays while the pointer is inside its container (or, if
    /// pressed on an overflowing part, while its box still meets it) unless a
    /// frame inside the container covers most of its box; any other layer goes to
    /// the frame covering most of its moved box. Only children of the root or a
    /// frame hop, and a layer in a frame inside a group only between that group's
    /// frames. Shared with [`Self::draw_frame_drop_outline`].
    fn move_destination(&self, id: NodeId, delta: Vec2) -> Option<NodeId> {
        let doc = &self.session.doc;
        let root = self.session.page;
        let node = doc.get(id)?;
        let parent = node.parent();

        // A layer inside a group stays in it; children of the root or a frame,
        // frames included, may hop.
        let can_hop = parent.is_some_and(|p| {
            p == root
                || matches!(
                    doc.get(p).map(|n| n.kind()),
                    Some(NodeKind::Artboard { .. })
                )
        });
        if !can_hop {
            return None;
        }
        // Where it is drawn: in Motion mode a posed layer lands from the playhead's place.
        let landed = self.session.playhead_bounds(id)? + delta;
        // An in-flow item leaves its layout only when the pointer does: its box
        // may overflow the frame, while the pointer is shared by a block's items.
        if build::is_flex_item(doc, id)
            && let Some(p) = parent
        {
            // A frame inside the item's own container takes it by the half-area
            // rule first, since the pointer over it is always "in the container".
            if let Some(nested) = self
                .frame_covering_except(landed, id)
                .filter(|d| *d != p)
                .filter(|d| mastik_core::is_within(doc, *d, p))
            {
                return Some(nested);
            }
            if self.pointer_in(p, self.move_pointer(id, delta)?) {
                return None;
            }
            let pressed_in = self.pointer_in(p, self.move_pointer(id, Vec2::ZERO)?);
            if !pressed_in && self.box_meets(p, landed) {
                return None;
            }
        }
        if let Some(fence) = group_fence(doc, id) {
            let moving = self.moving_with(id);
            let destination = self.with_frames(|i| {
                // Never the moved layer, one moving with it, or a frame inside either.
                let inside: Vec<(NodeId, KRect)> = i
                    .boxes
                    .iter()
                    .filter(|(f, _)| mastik_core::is_within(doc, *f, fence))
                    .filter(|(f, _)| !within_moving(doc, *f, &moving))
                    .copied()
                    .collect();
                self.covering_that_holds(landed, id, inside, i.components)
            })?;
            return (Some(destination) != parent).then_some(destination);
        }
        // A frame cannot land in itself or its descendants (`Reparent` refuses the cycle).
        let destination = self.frame_covering_except(landed, id).unwrap_or(root);
        (Some(destination) != parent).then_some(destination)
    }

    /// Where the pointer is in world space for a move of `id` by `delta`: the
    /// drag's anchor carried by the delta, else (no drag, as a test asks) the
    /// middle of `id`'s box carried the same way.
    fn move_pointer(&self, id: NodeId, delta: Vec2) -> Option<Point> {
        match self.drag {
            Drag::Move { anchor } => Some(anchor + delta),
            _ => Some(self.session.resolved.world_bounds(id)?.center() + delta),
        }
    }

    /// Whether world point `at` is inside container `id`'s own box through its
    /// world transform, so a rotated container answers for its turned box.
    fn pointer_in(&self, id: NodeId, at: Point) -> bool {
        let (doc, res) = (&self.session.doc, &self.session.resolved);
        let (Some(local), Some(world)) = (
            mastik_core::local_box(doc, res, id),
            res.world_transform(id),
        ) else {
            return false;
        };
        local.contains(world.inverse() * at)
    }

    /// Whether the world rectangle `r` meets container `id`'s own box through its
    /// world transform — [`Self::pointer_in`]'s twin for a box.
    ///
    /// Separating axes over the rectangle's two and the quad's two edge
    /// directions; open intervals, so a box that only touches an edge misses.
    fn box_meets(&self, id: NodeId, r: KRect) -> bool {
        let (doc, res) = (&self.session.doc, &self.session.resolved);
        let (Some(local), Some(world)) = (
            mastik_core::local_box(doc, res, id),
            res.world_transform(id),
        ) else {
            return false;
        };
        let corners = |b: KRect| {
            [
                Point::new(b.x0, b.y0),
                Point::new(b.x1, b.y0),
                Point::new(b.x1, b.y1),
                Point::new(b.x0, b.y1),
            ]
        };
        let quad = corners(local).map(|p| world * p);
        let rect = corners(r);
        let axes = [
            Vec2::new(1.0, 0.0),
            Vec2::new(0.0, 1.0),
            quad[1] - quad[0],
            quad[3] - quad[0],
        ];
        axes.iter().all(|axis| {
            if axis.hypot2() == 0.0 {
                return true;
            }
            let span = |pts: &[Point; 4]| {
                pts.iter()
                    .map(|p| p.to_vec2().dot(*axis))
                    .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
                        (lo.min(v), hi.max(v))
                    })
            };
            let ((a0, a1), (b0, b1)) = (span(&quad), span(&rect));
            a0 < b1 && b0 < a1
        })
    }

    /// Which of the moving layers this `delta` would take out of their frame —
    /// the ones the preview draws unclipped. Asked through
    /// [`Self::move_destination`], the release's own question.
    fn leaving_their_frames(&self, delta: Vec2) -> Vec<NodeId> {
        build::outermost(&self.session.doc, self.session.selection.ids())
            .into_iter()
            .filter(|id| self.move_destination(*id, delta).is_some())
            .collect()
    }

    /// Whether moving the selection by `delta` is a **reorder in a flex
    /// container** rather than a move — and if so, which item and the `Reorder` it
    /// asks for (`None` inside: it lands where it was).
    ///
    /// One selected in-flow layer the move does not take out of its parent. In a
    /// grid the drop writes lines instead (`build::layout_drop` answers for both).
    /// Several layers are [`Self::flex_block_reorder_of`]'s.
    fn flex_reorder_of(&self, delta: Vec2) -> Option<(NodeId, Option<Operation>)> {
        let (doc, res) = (&self.session.doc, &self.session.resolved);
        let [id] = build::outermost(doc, self.session.selection.ids())[..] else {
            return None;
        };
        if !build::is_flex_item(doc, id) || self.move_destination(id, delta).is_some() {
            return None;
        }
        Some((id, build::layout_drop(doc, res, id, delta)))
    }

    /// [`Self::flex_reorder_of`] for **several** layers: when every one is an
    /// in-flow item of the same container and none leaves it, the move drops the
    /// block (`build::layout_drop_many`'s ops, empty when it lands where it was).
    fn flex_block_reorder_of(&self, delta: Vec2) -> Option<Vec<Operation>> {
        let (doc, res) = (&self.session.doc, &self.session.resolved);
        let ids = build::outermost(doc, self.session.selection.ids());
        if ids.len() < 2
            || ids
                .iter()
                .any(|id| self.move_destination(*id, delta).is_some())
        {
            return None;
        }
        build::layout_drop_many(doc, res, &ids, delta)
    }

    /// The transaction a move of the selection by `delta` **previews** — what
    /// [`Self::move_tx`] commits, drawn the way a drag has to be drawn.
    ///
    /// `build::move_by_world`'s translation for every selected layer, so the
    /// dragged layer stays under the hand; one in-flow item, or several of one
    /// container, also gain the reorder or grid lines the release commits, and any
    /// other selection drops the translation of every item that keeps its slot
    /// ([`Self::stays_in_flow`]).
    fn move_preview_tx(&self, delta: Vec2) -> Option<Transaction> {
        let mut tx = build::move_by_world(
            &self.session.doc,
            &self.session.resolved,
            self.session.selection.ids(),
            delta,
        )
        .ok()?;
        match self.flex_reorder_of(delta) {
            Some((_, Some(reorder))) => tx.0.push(reorder),
            Some((_, None)) => {}
            None => match self.flex_block_reorder_of(delta) {
                Some(reorders) => tx.0.extend(reorders),
                None => tx.0.retain(|op| match op {
                    Operation::SetTransform { id, .. } => !self.stays_in_flow(*id, delta),
                    _ => true,
                }),
            },
        }
        Some(tx)
    }

    /// Whether `id`, moved by `delta` as one of several, **keeps its slot in its
    /// container's flow** — an in-flow flex item the move does not take out of its
    /// parent. Commit and preview both ask it.
    fn stays_in_flow(&self, id: NodeId, delta: Vec2) -> bool {
        build::is_flex_item(&self.session.doc, id) && self.move_destination(id, delta).is_none()
    }

    /// The transaction that finishes a move: the translation, plus any change
    /// of frame the move implies ([`Self::move_destination`]), as one undo step.
    /// Built by hand because a reparent projects the new transform through the
    /// destination's world transform, not the current parent's.
    fn move_tx(&self, delta: Vec2) -> Transaction {
        // An in-flow item commits only its reorder (or grid lines): a stored
        // translation would be invisible until the layout is removed.
        if let Some((_, reorder)) = self.flex_reorder_of(delta) {
            return Transaction(reorder.into_iter().collect());
        }
        if let Some(reorders) = self.flex_block_reorder_of(delta) {
            return Transaction(reorders);
        }
        let (doc, res) = (&self.session.doc, &self.session.resolved);
        let moved = Affine::translate(delta);
        // Net change to each parent's child count: a `Reparent` index is validated
        // against the list as it stands when the op runs.
        let mut net: Vec<(NodeId, isize)> = Vec::new();
        let mut ops = Vec::new();

        for id in build::outermost(doc, self.session.selection.ids()) {
            let Some(node) = doc.get(id) else { continue };
            let Some(old_world) = res.world_transform(id) else {
                continue;
            };
            let new_world = moved * old_world;
            let parent = node.parent();

            match self.move_destination(id, delta) {
                Some(to) => {
                    let mut bump =
                        |p: NodeId, by: isize| match net.iter_mut().find(|(q, _)| *q == p) {
                            Some((_, n)) => {
                                let before = *n;
                                *n += by;
                                before
                            }
                            None => {
                                net.push((p, by));
                                0
                            }
                        };
                    let shift = bump(to, 1);
                    if let Some(from) = parent {
                        bump(from, -1);
                    }
                    let index = (self.child_count(to) as isize + shift).max(0) as usize;
                    let to_world = res.world_transform(to).unwrap_or(Affine::IDENTITY);
                    ops.push(Operation::Reparent {
                        id,
                        new_parent: to,
                        index,
                    });
                    ops.push(Operation::SetTransform {
                        id,
                        transform: to_world.inverse() * new_world,
                    });
                }
                None if self.stays_in_flow(id, delta) => {}
                None => ops.push(Operation::SetTransform {
                    id,
                    transform: build::local_for_world(doc, res, id, new_world),
                }),
            }
        }
        Transaction(ops)
    }

    /// The frame that owns `bounds` for a move of `moved`, out of the document's
    /// artboards but those moving with it ([`Self::moving_with`]) and anything
    /// inside them. Excluded before the topmost is chosen: a moved frame lies
    /// over its own moved box, and the frame under it must still be a candidate.
    fn frame_covering_except(&self, bounds: KRect, moved: NodeId) -> Option<NodeId> {
        let doc = &self.session.doc;
        let moving = self.moving_with(moved);
        self.with_frames(|i| {
            let others: Vec<(NodeId, KRect)> = i
                .boxes
                .iter()
                .filter(|(f, _)| !within_moving(doc, *f, &moving))
                .copied()
                .collect();
            self.covering_that_holds(bounds, moved, others, i.components)
        })
    }

    /// [`frame_covering`] over `candidates`, skipping a frame the component rules
    /// (`Self::holds`) would refuse `moved` in, so the frame underneath is still a
    /// candidate. Skipped in a document with no components ([`FrameIndex`]'s `components`).
    ///
    /// [`FrameIndex`]: crate::app::FrameIndex
    fn covering_that_holds(
        &self,
        bounds: KRect,
        moved: NodeId,
        mut candidates: Vec<(NodeId, KRect)>,
        components: bool,
    ) -> Option<NodeId> {
        loop {
            let f = frame_covering(bounds, &candidates)?;
            if !components || self.holds(f, moved) {
                return Some(f);
            }
            candidates.retain(|(g, _)| *g != f);
        }
    }

    /// Whether frame `f` may hold `moved` dropped into it by this move:
    /// `component::can_hold`, and for a main entering a component set, the set
    /// taking every main moving with it (`variant::takes_together`). An Alt-drag
    /// of a main lands an instance of it, which is asked as one.
    fn holds(&self, f: NodeId, moved: NodeId) -> bool {
        let instance_copy = self
            .alt_clone
            .as_ref()
            .is_some_and(|c| c.copies.iter().any(|k| k.source == moved && k.instance));
        if instance_copy {
            return mastik_core::component::can_hold_instance_of(&self.session.doc, f, moved);
        }
        mastik_core::component::can_hold(&self.session.doc, f, moved)
            && self.set_takes_moving(f, moved)
    }

    /// [`Self::holds`]'s second half: `true` unless `moved` is a main entering
    /// the set `f` beside mains of another kind, or of a kind other than the set's.
    /// An Alt-drag asks `moved` alone ([`Self::moving_with`]): its copies are instances.
    fn set_takes_moving(&self, f: NodeId, moved: NodeId) -> bool {
        let doc = &self.session.doc;
        if !mastik_core::variant::is_set(doc, f)
            || !doc
                .get(moved)
                .is_some_and(|n| n.component() && n.parent() != Some(f))
        {
            return true;
        }
        let moving: Vec<NodeId> = self.moving_with(moved).into_iter().collect();
        mastik_core::variant::takes_together(doc, f, &moving)
    }

    /// Whether a move of the selection by `delta` drops a main over a component
    /// set of another kind, which [`Self::covering_that_holds`] passed over — the
    /// one refusal the release explains. Answers the message: [`SET_OF_ANOTHER_KIND`]
    /// for a main of a kind the set's variants are not, [`SET_OF_MIXED_KINDS`] for
    /// mains of two kinds moving into it together (an empty set fits either alone).
    fn drops_into_a_set_of_another_kind(&self, delta: Vec2) -> Option<&'static str> {
        let (doc, res) = (&self.session.doc, &self.session.resolved);
        build::outermost(doc, self.session.selection.ids())
            .into_iter()
            .filter(|id| doc.get(*id).is_some_and(|n| n.component()))
            .find_map(|id| {
                let landed = res.world_bounds(id).map(|b| b + delta)?;
                let moving = self.moving_with(id);
                let mut candidates: Vec<(NodeId, KRect)> = self.with_frames(|i| {
                    i.boxes
                        .iter()
                        .filter(|(f, _)| !within_moving(doc, *f, &moving))
                        .copied()
                        .collect()
                });
                let kind = doc.get(id).expect("filtered on it").kind();
                // The frames `covering_that_holds` passed over, topmost first.
                while let Some(f) = frame_covering(landed, &candidates) {
                    if self.holds(f, id) {
                        return None;
                    }
                    if mastik_core::variant::is_set(doc, f) {
                        if !mastik_core::variant::fits_set(doc, f, kind, Some(id)) {
                            return Some(SET_OF_ANOTHER_KIND);
                        }
                        if !self.set_takes_moving(f, id) {
                            return Some(SET_OF_MIXED_KINDS);
                        }
                    }
                    candidates.retain(|(g, _)| *g != f);
                }
                None
            })
    }

    /// The layers that move with `id` in a move of it — none of them, nor anything
    /// inside them, can be the frame it lands in. `id` and the selection's
    /// outermost roots for a plain move; `id` alone for an Alt-drag. A hash set so
    /// [`within_moving`] needs one walk up per candidate frame.
    fn moving_with(&self, id: NodeId) -> std::collections::HashSet<NodeId> {
        let mut moving = std::collections::HashSet::from([id]);
        if self.alt_clone.is_none() {
            moving.extend(build::outermost(
                &self.session.doc,
                self.session.selection.ids(),
            ));
        }
        moving
    }

    /// The snapped pointer position for a resize, and the lines explaining it.
    /// Snapping the pointer rather than the box keeps the anchored edge still
    /// ([`snap::snap_point`]); the ratio constraint is applied after the snap.
    fn snapped_resize(
        &self,
        target: Target,
        handle: Handle,
        world: Point,
    ) -> (Point, Vec<snap::Guide>) {
        let moving: Vec<NodeId> = match target {
            Target::Layer(id) => vec![id],
            Target::Selection => self.session.selection.ids().to_vec(),
        };
        let axes = self.resize_axes(target, handle);
        let result = snap::snap_point(world, axes, &self.snapping(&moving));
        (result.at, result.guides)
    }

    /// Which world axes a resize handle travels along: [`Handle::outward`] mapped
    /// through the box's world transform, so a rotated side snaps on both axes.
    /// Axes it does not travel along are left alone, or the anchored edge would
    /// shift. A multi-selection uses [`Self::selection_frame`].
    fn resize_axes(&self, target: Target, handle: Handle) -> (bool, bool) {
        /// Well inside 1/√2, so a 45° edge claims both axes rather than neither.
        const AXIS: f64 = 0.3;
        let (ox, oy) = handle.outward();
        let world = match target {
            Target::Selection => self.selection_frame(),
            Target::Layer(id) => match self.session.preview_world_transform(id) {
                Some(w) => w,
                None => return (ox != 0.0, oy != 0.0),
            },
        };
        let out = world * Point::new(ox, oy) - world * Point::ZERO;
        if out.hypot() < 1e-9 {
            return (ox != 0.0, oy != 0.0);
        }
        let out = out.normalize();
        (out.x.abs() > AXIS, out.y.abs() > AXIS)
    }

    /// Whether a resize of `id` should hold its aspect ratio: Shift XOR the
    /// proportion lock, so Shift frees a locked layer. A multi-selection is locked
    /// only when every member is. The Scale tool counts as locked, since one
    /// stroke width has no answer for two factors ([`tools::Scaling`]).
    fn keep_ratio(&self, target: Target, shift: bool) -> bool {
        let doc = &self.session.doc;
        let locked = self.tool == Tool::Scale
            || match target {
                Target::Layer(id) => tools::proportions_locked(doc, &[id]),
                Target::Selection => tools::proportions_locked(doc, self.session.selection.ids()),
            };
        locked != shift
    }

    /// The terms of a handle drag: the ratio lock, Alt, and what the active tool
    /// says it means — the whole difference between Select and Scale.
    fn resize_opts(&self, target: Target, shift: bool, alt: bool) -> tools::Resize {
        tools::Resize {
            keep_ratio: self.keep_ratio(target, shift),
            symmetric: alt,
            scaling: self.tool.scaling(),
        }
    }

    /// How far a resize in flight has scaled the selection, as a percentage, for
    /// the Transform card's Scale field. The previewed box against the committed
    /// one, as the geometric mean of the two factors (as `Scaling::scalar`); an
    /// axis with no extent contributes 1.
    pub(crate) fn live_scale_pct(&self) -> Option<f64> {
        let (roots, before) = self.selection_union()?;
        let after = roots
            .iter()
            .filter_map(|id| self.session.preview_world_bounds(*id))
            .reduce(|a, b| a.union(b))?;
        let ratio = |a: f64, b: f64| if b.abs() < 1e-9 { 1.0 } else { a / b };
        let (sx, sy) = (
            ratio(after.width(), before.width()),
            ratio(after.height(), before.height()),
        );
        Some((sx * sy).abs().sqrt() * 100.0)
    }

    /// The resize transaction for whatever kind of node is being dragged: a
    /// geometry edit on a shape, a recursive scale on a container, each outermost
    /// member about the drawn box for a multi-selection. `opts.symmetric` is Alt
    /// (grow about the centre).
    fn resize_tx(
        &self,
        target: Target,
        handle: Handle,
        world: Point,
        opts: tools::Resize,
    ) -> Transaction {
        let (doc, res) = (&self.session.doc, &self.session.resolved);
        let id = match target {
            Target::Layer(id) => id,
            Target::Selection => {
                // The committed tree, not the gesture's preview (scaling a box
                // being scaled compounds), posed by the playhead as the chrome
                // draws it, the moves carried back onto the committed layers.
                return self.session.as_drawn(|doc, res| {
                    let roots = build::outermost(doc, self.session.selection.ids());
                    match self.selection_resize_box_in(doc, res) {
                        Some(sel) => {
                            tools::resize_selection(doc, res, &roots, sel, handle, world, opts)
                        }
                        None => Transaction(Vec::new()),
                    }
                });
            }
        };
        // A handle stands on the box the playhead draws; the resize reads the
        // committed box, so the pointer is carried back onto it.
        let world = self.session.unposed_point(id, world);
        tools::resize_layer(doc, res, id, handle, world, opts)
    }

    /// Lean the dragged side, holding the one facing it still.
    ///
    /// A skew always goes into the transform: a shape or group leans on its own
    /// local box, a multi-selection about the upright union as one parallelogram.
    fn skew_tx(
        &self,
        target: Target,
        handle: Handle,
        press: Point,
        world: Point,
        snap_to_steps: bool,
    ) -> (Transaction, Affine) {
        let (doc, res) = (&self.session.doc, &self.session.resolved);
        let drag = tools::SideDrag { press, at: world };
        match target {
            Target::Layer(id) => match mastik_core::local_box(doc, res, id) {
                Some(local) => (
                    tools::skew_to_handle(doc, res, id, local, handle, drag, snap_to_steps),
                    Affine::IDENTITY,
                ),
                None => (Transaction(Vec::new()), Affine::IDENTITY),
            },
            Target::Selection => {
                let roots = build::outermost(doc, self.session.selection.ids());
                let Some(union) = roots
                    .iter()
                    .filter_map(|id| res.world_bounds(*id))
                    .reduce(|a, b| a.union(b))
                else {
                    return (Transaction(Vec::new()), Affine::IDENTITY);
                };
                // One shear for the shapes and the frame drawn round them.
                let Some(shear) = tools::side_shear(union, handle, drag, snap_to_steps) else {
                    return (Transaction(Vec::new()), Affine::IDENTITY);
                };
                (tools::skew_selection(doc, res, &roots, shear), shear)
            }
        }
    }

    /// A multi-selection turns about the shared pivot the handles were built from
    /// (its placed origin, else its box's centre), so the set holds its arrangement.
    fn rotate_tx(
        &self,
        target: Target,
        pivot: Point,
        start: f64,
        world: Point,
        snap_to_steps: bool,
    ) -> (Transaction, Affine) {
        let (doc, res) = (&self.session.doc, &self.session.resolved);
        let v = world - pivot;
        let mut angle = v.y.atan2(v.x) - start;
        if snap_to_steps {
            angle = (angle / ROTATE_SNAP).round() * ROTATE_SNAP;
        }
        match target {
            Target::Layer(id) => (
                tools::rotate_node(doc, res, id, pivot, angle),
                Affine::IDENTITY,
            ),
            Target::Selection => {
                let roots = build::outermost(doc, self.session.selection.ids());
                (
                    tools::rotate_selection(doc, res, &roots, pivot, angle),
                    tools::turn_about(pivot, angle),
                )
            }
        }
    }

    /// The snap sources the top bar's **Snap** menu currently admits, with
    /// `moving` excluded from the shape targets. A toggle that is off contributes
    /// an empty candidate list ([`snap::Snapping`]); no modifier switches snapping off.
    pub(crate) fn snapping(&self, moving: &[NodeId]) -> snap::Snapping {
        let zoom = self.points_per_world();
        let view = self.session.camera.viewport(self.canvas_px).view;
        snap::Snapping {
            targets: if self.snap_shapes {
                self.shape_targets(moving, view)
            } else {
                Vec::new()
            },
            // A moved box's row and column, which only `snapped_move` knows.
            beyond: Vec::new(),
            outlines: snap::Outlines::default(),
            guides: if self.snap_guides {
                let mut lines = self.guide_lines();
                let grids = self.layout_grid_lines(moving);
                lines.x.extend(grids.x);
                lines.y.extend(grids.y);
                lines
            } else {
                snap::GuideLines::default()
            },
            baselines: if self.snap_baselines {
                self.baseline_lines(moving, view)
            } else {
                Vec::new()
            },
            pixel: self.snap_grid,
            zoom,
            tolerance_px: f64::from(self.prefs.canvas.snap_px()),
            // The moved layers' centres, which only `snapped_move` knows.
            visual: Vec::new(),
        }
    }

    /// [`snap::targets`] as the canvas draws them: in Motion mode a layer the
    /// playhead moves, and everything under it, is a target where it is drawn
    /// rather than where it is stored.
    fn shape_targets(&self, moving: &[NodeId], view: KRect) -> Vec<KRect> {
        let (doc, res) = (&self.session.doc, &self.session.resolved);
        let posed = self.session.posed();
        if posed.is_empty() {
            return snap::targets(doc, res, self.session.page, moving, view, SNAP_TARGET_LIMIT);
        }
        let mut skip = moving.to_vec();
        skip.extend(posed.iter().copied());
        let mut out = snap::targets(doc, res, self.session.page, &skip, view, SNAP_TARGET_LIMIT);
        for id in mastik_core::build::subtree_nodes(doc, &posed) {
            if out.len() >= SNAP_TARGET_LIMIT {
                break;
            }
            if moving.contains(&id) || snap::is_inside_any(doc, id, moving) || !doc.shown(id) {
                continue;
            }
            if let Some(b) = self
                .session
                .playhead_bounds(id)
                .filter(|b| b.overlaps(view))
            {
                out.push(b);
            }
        }
        out
    }

    /// The visual centres of the selection's outermost layers, which a move snaps
    /// by while the Align card aligns by them ([`snap::Snapping::visual`]): weighed
    /// on the committed document once per revision and selection, and not at all
    /// past [`VISUAL_MARKS_MAX`] layers to weigh, as the canvas's marks.
    fn visual_snap_centres(&self) -> Vec<Point> {
        if !self.align_visual {
            return Vec::new();
        }
        let rev = self.session.revision();
        let ids = self.session.selection.ids();
        let mut cache = self.visual_snap.borrow_mut();
        if let Some(m) = cache.as_ref()
            && m.rev == rev
            && m.ids == ids
        {
            return m.marks.clone();
        }
        let (doc, res) = (&self.session.doc, &self.session.resolved);
        let members = mastik_core::build::outermost(doc, ids);
        let marks: Vec<Point> = match visual_marks_weight(doc, res, &members) > VISUAL_MARKS_MAX {
            true => Vec::new(),
            false => members
                .iter()
                .filter_map(|id| mastik_core::centroid::visual_centre(doc, res, *id))
                .map(|c| c.at())
                .collect(),
        };
        *cache = Some(VisualMarks {
            rev,
            ids: ids.to_vec(),
            key: None,
            marks: marks.clone(),
        });
        marks
    }

    /// [`Self::snapping`] for a dragged **point** near `near`, with the outlines it can
    /// land on ([`snap::Outlines`]): the anchors, centres and segments of the shapes in
    /// view outside `moving`, and of `own`'s path, the one being edited, its anchors
    /// but the moving ones and its segments but those touching them. Under *Snap to
    /// shapes*, as the boxes are.
    pub(crate) fn point_snapping(
        &self,
        moving: &[NodeId],
        own: Option<(NodeId, &[PointRef])>,
        near: Point,
    ) -> snap::Snapping {
        let mut s = self.snapping(moving);
        if !self.snap_shapes {
            return s;
        }
        // As far as a hint reaches, which is further than a snap.
        let reach = s.hint_px() / self.points_per_world();
        let reach = KRect::from_center_size(near, (2.0 * reach, 2.0 * reach));
        let out = &mut s.outlines;
        let keep = |seg: PathSeg, out: &mut snap::Outlines| {
            if snap::reaches(seg, reach) {
                out.segments.push(seg);
            }
        };
        let (doc, res) = (&self.session.doc, &self.session.resolved);
        let view = self.session.camera.viewport(self.canvas_px).view;
        let mut taken = 0;
        for id in mastik_core::nodes_in_view(res, self.session.page, view) {
            if moving.contains(&id) || snap::is_inside_any(doc, id, moving) || !doc.shown(id) {
                continue;
            }
            let Some(path) = res.local_path(doc, id) else {
                continue;
            };
            let Some(world) = res.world_transform(id) else {
                continue;
            };
            let path = world * path;
            for el in path.elements() {
                match el {
                    PathEl::MoveTo(p) | PathEl::LineTo(p) => out.anchors.push(*p),
                    PathEl::QuadTo(_, p) | PathEl::CurveTo(_, _, p) => out.anchors.push(*p),
                    PathEl::ClosePath => {}
                }
            }
            for seg in path.segments() {
                keep(seg, out);
            }
            out.centres.extend(res.world_bounds(id).map(|b| b.center()));
            taken += 1;
            if taken >= SNAP_TARGET_LIMIT {
                break;
            }
        }
        if let Some((id, points)) = own
            && let Some((_, subpaths)) = self.edited_subpaths(id)
        {
            for (s_i, sub) in subpaths.iter().enumerate() {
                for (a_i, a) in sub.anchors.iter().enumerate() {
                    if !points.contains(&(s_i, a_i)) {
                        out.anchors.push(a.at);
                    }
                    let Some((from, to)) = tools::segment_ends(&subpaths, (s_i, a_i)) else {
                        continue;
                    };
                    if points.contains(&from) || points.contains(&to) {
                        continue;
                    }
                    let (p, q) = (
                        &subpaths[from.0].anchors[from.1],
                        &subpaths[to.0].anchors[to.1],
                    );
                    let seg = match p.out == Vec2::ZERO && q.back == Vec2::ZERO {
                        true => PathSeg::Line(mastik_core::kurbo::Line::new(p.at, q.at)),
                        false => tools::segment_cubic(&subpaths, (s_i, a_i)).map_or(
                            PathSeg::Line(mastik_core::kurbo::Line::new(p.at, q.at)),
                            PathSeg::Cubic,
                        ),
                    };
                    keep(seg, out);
                }
            }
        }
        s
    }

    /// The edges of every visible layout-grid track, in world space, for
    /// [`snap::Snapping`]'s guide source: drawn lines, as ruler guides are, so a match
    /// needs no mark of its own. Empty while layout grids are hidden. A frame being
    /// carried is skipped, its grid moving with it, and so is one turned off the axes:
    /// snapping is axis-aligned.
    fn layout_grid_lines(&self, moving: &[NodeId]) -> snap::GuideLines {
        let mut out = snap::GuideLines::default();
        if !self.show_layout_grids {
            return out;
        }
        let doc = &self.session.doc;
        for id in self.artboards() {
            let Some(node) = doc.get(id) else { continue };
            if node.grids().is_empty()
                || !self.shown_visible(id)
                || moving.contains(&id)
                || snap::is_inside_any(doc, id, moving)
            {
                continue;
            }
            // The display node's kind, as `draw_layout_grids` reads: the used box,
            // where a hug, a stretch or a bound size draws the grid.
            let Some(NodeKind::Artboard { size, .. }) =
                self.session.display_node(id).map(|n| n.kind())
            else {
                continue;
            };
            let Some(world) = self.session.resolved.world_transform(id) else {
                continue;
            };
            // Axis-aligned: straight or mirrored, or a quarter turn that swaps the axes.
            let c = world.as_coeffs();
            let swapped = match (
                c[1].abs() < 1e-9 && c[2].abs() < 1e-9,
                c[0].abs() < 1e-9 && c[3].abs() < 1e-9,
            ) {
                (true, _) => false,
                (false, true) => true,
                (false, false) => continue,
            };
            let box_ = KRect::new(0.0, 0.0, size.width, size.height);
            for grid in node.grids().iter().filter(|g| g.visible) {
                for track in mastik_core::grid_tracks(grid, *size) {
                    let band = track.intersect(box_);
                    if band.width() <= 0.0 || band.height() <= 0.0 {
                        continue;
                    }
                    let (a, b) = (world * band.origin(), world * Point::new(band.x1, band.y1));
                    match (grid.axis == mastik_core::GridAxis::Columns) != swapped {
                        true => out.x.extend([a.x, b.x]),
                        false => out.y.extend([a.y, b.y]),
                    }
                }
            }
        }
        out
    }

    /// Every text baseline in view, in world space, for [`snap::Snapping`].
    ///
    /// Read off the cached `TextLayout::baselines`, never re-shaped every frame of
    /// a drag. Rotated or skewed text is excluded: snapping is axis-aligned.
    fn baseline_lines(&self, moving: &[NodeId], view: KRect) -> Vec<f64> {
        let mut out = Vec::new();
        for id in mastik_core::nodes_in_view(&self.session.resolved, self.session.page, view) {
            // As `snap::targets`: a group must not snap to its own text.
            if moving.contains(&id) || crate::snap::is_inside_any(&self.session.doc, id, moving) {
                continue;
            }
            if self.session.doc.get(id).is_some() && !self.session.doc.shown(id) {
                continue;
            }
            let (Some(layout), Some(world)) = (
                self.session.resolved.text_layout(id),
                self.session.resolved.world_transform(id),
            ) else {
                continue;
            };
            let m = world.as_coeffs();
            if m[1].abs() > 1e-9 || m[2].abs() > 1e-9 {
                continue;
            }
            for local in &layout.baselines {
                out.push((world * Point::new(0.0, *local)).y);
            }
            if out.len() >= SNAP_TARGET_LIMIT {
                break;
            }
        }
        out
    }

    /// The delta a move should actually apply, and the lines explaining it:
    /// `raw` constrained to one axis if Shift is held, then snapped along the
    /// axes left. The constraint is enforced inside the snap ([`snap::snap_rect`]'s
    /// `axes`), so no snap slides the layer off the locked line.
    fn snapped_move(&self, raw: Vec2, shift: bool) -> (Vec2, snap::Marks) {
        let axes = snap::move_axes(raw, shift);
        let delta = snap::constrain(raw, axes);
        if self.session.selection.is_empty() {
            return (delta, snap::Marks::default());
        }
        // Where the layers are drawn: in Motion mode, at the playhead.
        let Some(bounds) = self
            .session
            .selection
            .ids()
            .iter()
            .filter_map(|id| self.session.playhead_bounds(*id))
            .reduce(|a, b| a.union(b))
        else {
            return (delta, snap::Marks::default());
        };
        // An Alt-drag leaves the originals where they are, so they are targets like
        // any other layer: a copy dragged past its original takes the row's gap.
        let moving = match self.alt_clone {
            Some(_) => Vec::new(),
            None => self.session.selection.ids().to_vec(),
        };
        let mut snapping = self.snapping(&moving);
        snapping.visual = self
            .visual_snap_centres()
            .into_iter()
            .map(|c| c - bounds.center())
            .collect();
        if self.snap_shapes {
            // The rest of a row may be off-screen; a gap copied from it still counts.
            let view = self.session.camera.viewport(self.canvas_px).view;
            snapping.beyond = snap::beyond(
                &self.session.doc,
                &self.session.resolved,
                self.session.page,
                &moving,
                view,
                bounds + delta,
                SNAP_TARGET_LIMIT,
            );
        }
        let result = snap::snap_rect(bounds + delta, axes, &snapping);
        (delta + result.adjust, result.marks)
    }

    /// Selects by the band from `origin` to `end`, or by the `lasso` loop when the
    /// marquee is one, applied by `mode` to `base`, the selection the marquee
    /// started from. Leaves the selection untouched when the answer is what it
    /// already holds, and gives `base` back whole (key layer included) when the
    /// band changes nothing. A Shift or Alt band keeps `base`'s key while it is
    /// still selected.
    pub(crate) fn apply_marquee(
        &mut self,
        origin: Point,
        end: Point,
        mode: MarqueeMode,
        base: &crate::session::Selection,
        lasso: Option<&[Point]>,
    ) {
        let area = KRect::new(
            origin.x.min(end.x),
            origin.y.min(end.y),
            origin.x.max(end.x),
            origin.y.max(end.y),
        );
        // Half a screen pt: finer than the loop's own sampling.
        let flatness = 0.5 / self.points_per_world();
        // A marquee picks frame contents, not the frames, plus loose layers; a
        // plain band's page frame held whole is picked itself, in place of its
        // contents. A Shift or Alt band acts on the contents, so it can still
        // toggle or take off layers selected inside the frame, except on a
        // frame held whole that is selected itself: that frame is what it
        // toggles or takes off, never its layers beside it.
        let mut whole = self.frames_held_whole(area, lasso);
        if mode != MarqueeMode::Replace {
            whole.retain(|f| base.contains(*f));
        }
        let mut picked = whole.clone();
        let (doc, res) = (&self.session.doc, &self.session.resolved);
        for child in self.marquee_candidates() {
            if doc
                .get(child)
                .and_then(|n| n.parent())
                .is_some_and(|p| whole.contains(&p))
            {
                continue;
            }
            // What a clipping frame hides is not there to take: the layer's
            // bounds are cut to the clip first.
            let clip = mastik_core::clip_box(doc, res, child);
            let shown_bounds = res.world_bounds(child).and_then(|b| match clip {
                Some(c) if overlaps(b, c) => Some(b.intersect(c)),
                Some(_) => None,
                None => Some(b),
            });
            // A box takes a layer by its bounds, a lasso by its shape, which a
            // clip narrows only to its box's reach.
            let inside = match lasso {
                Some(trail) => {
                    let reach = trail.iter().fold(None::<KRect>, |r, &p| {
                        Some(r.map_or(KRect::from_points(p, p), |r| r.union_pt(p)))
                    });
                    shown_bounds.zip(reach).is_some_and(|(b, r)| overlaps(b, r))
                        && mastik_core::touches_loop(res, doc, child, trail, flatness)
                }
                None => shown_bounds.is_some_and(|b| overlaps(b, area)),
            };
            // Locks are filtered in `marquee_candidates`. Visibility is the node's
            // own flag only, so a layer in a hidden group stays selectable
            // (`context-menus.md` §5.9).
            let selectable = doc.shown(child);
            if inside && selectable {
                picked.push(child);
            }
        }
        let mut next = base.ids().to_vec();
        match mode {
            MarqueeMode::Replace => next = picked,
            MarqueeMode::Toggle => {
                for id in picked {
                    match next.iter().position(|&n| n == id) {
                        Some(i) => {
                            next.remove(i);
                        }
                        None => next.push(id),
                    }
                }
            }
            MarqueeMode::Subtract => next.retain(|n| !picked.contains(n)),
        }
        if next == base.ids() {
            self.session.selection = base.clone();
        } else if next != self.session.selection.ids() {
            self.session.selection.set(next);
            // `set` clears the key; a Shift or Alt band keeps it while it stays,
            // as Shift-click does (`set_key` ignores one no longer selected).
            if !matches!(mode, MarqueeMode::Replace)
                && let Some(key) = base.key()
            {
                self.session.selection.set_key(key);
            }
        }
    }

    /// The page frames a marquee holds whole: their own box inside the band
    /// `area`, or every corner of it inside the lasso. A chart is left out, as
    /// it is a marquee candidate already, and so is what a marquee may not
    /// select (locked, hidden).
    fn frames_held_whole(&self, area: KRect, lasso: Option<&[Point]>) -> Vec<NodeId> {
        let (doc, res) = (&self.session.doc, &self.session.resolved);
        self.root_artboards()
            .into_iter()
            .filter(|&f| {
                !crate::app::is_chart(doc, f) && doc.shown(f) && self.may_select_in_bulk(f)
            })
            .filter(|&f| {
                let (Some(w), Some(b)) =
                    (res.world_transform(f), mastik_core::local_box(doc, res, f))
                else {
                    return false;
                };
                let corners = [
                    Point::new(b.x0, b.y0),
                    Point::new(b.x1, b.y0),
                    Point::new(b.x1, b.y1),
                    Point::new(b.x0, b.y1),
                ]
                .map(|c| w * c);
                corners.iter().all(|&c| match lasso {
                    Some(trail) => mastik_core::inside_loop(trail, c),
                    None => c.x >= area.x0 && c.x <= area.x1 && c.y >= area.y0 && c.y <= area.y1,
                })
            })
            .collect()
    }

    // --- shape creation ---------------------------------------------------

    /// A world point rounded to the pixel grid, when the grid is on, so a shape is
    /// born on whole pixels. Only the grid, not alignment snapping.
    pub(crate) fn pixel_point(&self, world: Point) -> Point {
        if !self.snap_grid {
            return world;
        }
        Point::new(world.x.round(), world.y.round())
    }

    /// Where the far corner of what is being drawn sits: on the pixel grid, and
    /// with Shift, equal extents for boxes (text included) or a direction for a
    /// line, spiral or arc ([`Self::axial_corner`]). The pen arm is unreachable
    /// (`Tool::drags_a_box`) and kept so the fallthrough never squares a pen point.
    fn create_corner(&self, shape: Tool, start: Point, world: Point, shift: bool) -> Point {
        if !shift {
            return self.pixel_point(world);
        }
        match shape {
            Tool::Line | Tool::Spiral | Tool::Arc => self.axial_corner(start, world),
            Tool::Pen => self.pixel_point(world),
            // Rounded before squaring, or the "square" can be a pixel off.
            _ => squared_corner(start, self.pixel_point(world)),
        }
    }

    /// **Both** ends of what is being drawn — the pair every `tools::create_*`
    /// takes. With Alt the press point is the centre and the corner is mirrored
    /// through it, lines and arcs included; a spiral is drawn from its centre
    /// already. Constrain first, mirror second, so Alt+Shift stays square (or on
    /// its octant) and on the pixel grid.
    fn create_box(
        &self,
        shape: Tool,
        start: Point,
        world: Point,
        shift: bool,
        alt: bool,
    ) -> (Point, Point) {
        let corner = self.create_corner(shape, start, world, shift);
        match alt && shape != Tool::Spiral {
            true => centred_ends(start, corner),
            false => (start, corner),
        }
    }

    /// `world` pulled onto the nearest eighth of a turn from `start` — a
    /// Shift-drawn line. The direction is an integer step like `(±1, ±1)`, so a
    /// grid-rounded endpoint keeps the exact angle; the length is the pointer's
    /// projection onto it, as [`snap::constrain`] does for a move.
    pub(crate) fn axial_corner(&self, start: Point, world: Point) -> Point {
        const OCTANT: f64 = std::f64::consts::TAU / 8.0;
        let d = world - start;
        if d.hypot() < 1e-9 {
            return start;
        }
        let angle = (d.y.atan2(d.x) / OCTANT).round() * OCTANT;
        let step = Vec2::new(angle.cos().round(), angle.sin().round());
        let mut t = d.dot(step) / step.dot(step);
        if self.snap_grid {
            t = t.round();
        }
        start + step * t
    }

    /// Put one end of a line at `world`; the geometry is [`tools::move_line_end`]'s.
    ///
    /// Shift constrains to eighths about the other end ([`Self::axial_corner`]);
    /// otherwise the point snaps. Not both: a snapped point forced to 45° is on neither.
    fn line_end_tx(&self, id: NodeId, which: LineEnd, world: Point, shift: bool) -> Transaction {
        let (doc, res) = (&self.session.doc, &self.session.resolved);
        let Some((start_world, end_world)) = tools::line_ends_world(doc, res, id) else {
            return Transaction::default();
        };
        let anchor = match which {
            LineEnd::Start => end_world,
            LineEnd::End => start_world,
        };
        let target = if shift {
            self.axial_corner(anchor, world)
        } else {
            self.line_end_snap(id, anchor, world).at
        };
        tools::move_line_end(doc, res, id, which, target)
    }

    /// Where a dragged end of line `id` snaps, with `other` its other end: the
    /// tangent and perpendicular snaps are drawn from there.
    fn line_end_snap(&self, id: NodeId, other: Point, world: Point) -> snap::PointSnap {
        let mut s = self.point_snapping(&[id], None, world);
        if self.snap_shapes {
            s.outlines.from.push(other);
        }
        snap::snap_point(world, (true, true), &s)
    }

    /// [`Self::line_end_snap`] for the overlay: what the drag of `which` end of
    /// `id` to `world` landed on. Nothing while Shift constrains the angle.
    fn line_end_marks(&self, id: NodeId, which: LineEnd, world: Point, shift: bool) -> snap::Marks {
        let (doc, res) = (&self.session.doc, &self.session.resolved);
        let Some((start, end)) = tools::line_ends_world(doc, res, id) else {
            return snap::Marks::default();
        };
        let other = match which {
            LineEnd::Start => end,
            LineEnd::End => start,
        };
        match shift {
            true => snap::Marks::default(),
            false => self.line_end_snap(id, other, world).into(),
        }
    }

    /// The two keys a create drag reads in flight (`docs/shortcuts.md` §9):
    /// `Space` repositions the uncommitted shape, `↑`/`↓` step its count: sides,
    /// points, a spiral's half turns or an arc's sweep (`tools::drawn_count`).
    /// `dispatch` drops a `Nudge` while a create drag is up, so the arrows do not
    /// also move the selection.
    fn reshape_create(&mut self, ui: &egui::Ui, world: Point) {
        let space = space_down(ui);
        let (up, down) = ui.input(|i| {
            (
                i.key_pressed(egui::Key::ArrowUp),
                i.key_pressed(egui::Key::ArrowDown),
            )
        });
        let Drag::Create {
            start,
            sides,
            last,
            shape,
            ..
        } = &mut self.drag
        else {
            return;
        };
        // The far corner tracks the pointer, so moving `start` translates the box.
        if space {
            *start += world - *last;
        }
        *last = world;

        *sides = tools::step_drawn_count(*shape, *sides, up, down);
    }

    pub(crate) fn begin_create(&mut self, world: Point) {
        let shape = self.tool;
        // Everything goes where it was drawn, frames included (§5.3).
        let (parent, parent_world) = self.draw_target(world);
        let id = self.session.ids.mint();
        self.drag = Drag::Create {
            id,
            parent,
            parent_world,
            start: world,
            shape,
            sides: tools::drawn_count(shape),
            last: world,
        };
        // A chart cannot live inside a component, an instance or a mask: said at
        // the press, in the tool's words, rather than refused at the release.
        if shape == Tool::Chart && self.chart_barred_here(world) {
            self.drag = Drag::None;
            self.session
                .fail("A chart cannot go inside a component, an instance or a mask");
        }
    }

    /// Whether a chart drawn at `world` would be refused for where it lands:
    /// tried on a copy of the document, so the rule stays the core's alone.
    fn chart_barred_here(&self, world: Point) -> bool {
        let Some(tx) = self.create_tx(world, world + Vec2::new(1.0, 1.0)) else {
            return false;
        };
        let mut trial = self.session.doc.clone();
        matches!(
            trial.apply(&tx),
            Err(mastik_core::OpError::ChartPlacement(
                _,
                mastik_core::chart::PlacementRule::InComponent
            ))
        )
    }

    /// Turn the live `Drag::Create` into a committed layer spanning `from`–`to`:
    /// the one tail for the drag's release and [`Self::click_create`]. Clears
    /// `self.drag` on every path, or the next frame's overlay reads it again.
    pub(crate) fn commit_create(&mut self, id: NodeId, shape: Tool, from: Point, to: Point) {
        // A video still preparing is drawn as a spot it lands in once ready.
        if shape == Tool::Image
            && self.pending_images.is_empty()
            && let Drag::Create { start, .. } = self.drag
        {
            self.drag = Drag::None;
            let world = KRect::from_points(from, to);
            self.spot_pending_video(crate::import::Spot { at: start, world });
            return;
        }
        let tx = self.create_tx(from, to);
        self.drag = Drag::None;
        let label = match shape {
            Tool::Frame => "Add frame",
            Tool::Slice => "Add slice",
            Tool::Rect => "Add rectangle",
            Tool::Ellipse => "Add ellipse",
            Tool::Polygon => "Add polygon",
            Tool::Star => "Add star",
            Tool::Line => "Add line",
            Tool::Spiral => "Add spiral",
            Tool::Arc => "Add arc",
            Tool::Text => "Add text",
            Tool::Image => "Place image",
            Tool::Chart => "Insert chart",
            _ => "Add shape",
        };
        self.session
            .name_step(label, crate::menu::Item::Tool(shape).spec().glyph);
        if let Some(tx) = tx
            && self.session.commit(tx)
        {
            self.session.selection.set_one(id);
            if shape == Tool::Text {
                self.open_text_session(id);
            } else if shape == Tool::Image {
                self.placed_one_image();
            } else if shape == Tool::Slice {
                // Slices are cut in runs, so the tool stays on.
                self.session
                    .info("Slice cut; it exports PNG at 1× until you change it");
            } else {
                self.choose_tool(Tool::Select);
                self.session.info("Created shape");
            }
        }
    }

    /// A shape at [`tools::CLICK_CREATE_SIZE`] where the pointer clicked, for the
    /// tools whose click answers [`ClickCreate::DefaultBox`]. Synthesizes a
    /// short-lived `Drag::Create` for the release's tail, not a second creation
    /// path. The press is the top-left corner, or the centre with Alt.
    fn click_create(&mut self, world: Point, alt: bool) {
        self.begin_create(self.pixel_point(world));
        let Drag::Create {
            id, start, shape, ..
        } = self.drag
        else {
            return;
        };
        let (from, to) = click_box(start, alt, tools::click_size(shape));
        self.commit_create(id, shape, from, to);
    }

    /// Build the create transaction for the in-flight `Drag::Create`. Both ends
    /// are passed in: under Alt the near one is mirrored ([`Self::create_box`]).
    fn create_tx(&self, start: Point, corner: Point) -> Option<Transaction> {
        let Drag::Create {
            id,
            parent,
            parent_world,
            shape,
            sides,
            ..
        } = &self.drag
        else {
            return None;
        };
        let (id, parent, parent_world, shape, sides) =
            (*id, *parent, *parent_world, *shape, *sides);
        let index = self.child_count(parent);
        // Settings ▸ Canvas ▸ *New layers*. A chart keeps its own white ground.
        let (frame_fill, shape_fill) = (self.prefs.canvas.frame_fill, self.prefs.canvas.shape_fill);
        Some(match shape {
            Tool::Frame => {
                tools::create_artboard(id, parent, index, parent_world, start, corner, frame_fill)
            }
            Tool::Chart => tools::create_chart(
                id,
                parent,
                index,
                parent_world,
                start,
                corner,
                mastik_core::chart::starting_ground(&self.session.doc, parent),
                mastik_core::chart::Chart::sample(self.rail.chart),
            ),
            Tool::Slice => tools::create_slice(id, parent, index, parent_world, start, corner),
            Tool::Rect => {
                tools::create_rect(id, parent, index, parent_world, start, corner, shape_fill)
            }
            Tool::Ellipse => {
                tools::create_ellipse(id, parent, index, parent_world, start, corner, shape_fill)
            }
            Tool::Polygon => tools::create_polygon(
                id,
                parent,
                index,
                parent_world,
                start,
                corner,
                sides,
                shape_fill,
            ),
            Tool::Star => tools::create_star(
                id,
                parent,
                index,
                parent_world,
                start,
                corner,
                sides,
                shape_fill,
            ),
            Tool::Line => tools::create_line(
                id,
                parent,
                index,
                parent_world,
                start,
                corner,
                PEN_STROKE_COLOR,
                PEN_STROKE_WIDTH,
            ),
            Tool::Spiral => tools::create_spiral(
                id,
                parent,
                index,
                parent_world,
                start,
                corner,
                sides,
                tools::solid_stroke(PEN_STROKE_COLOR, PEN_STROKE_WIDTH),
            ),
            Tool::Arc => tools::create_arc(
                id,
                parent,
                index,
                parent_world,
                start,
                corner,
                tools::arc_sweep(sides),
                tools::solid_stroke(PEN_STROKE_COLOR, PEN_STROKE_WIDTH),
            ),
            Tool::Text => tools::create_text(
                id,
                parent,
                index,
                parent_world,
                start,
                corner,
                &self.new_text_parts(),
            ),
            // `None` when the cursor has nothing left to place.
            Tool::Image => {
                let pending = self.pending_images.first()?;
                let (pid, entry, given) = (
                    pending.id.clone(),
                    (!self.session.doc.has_image(&pending.id)).then(|| pending.entry.clone()),
                    pending.name.clone(),
                );
                tools::create_image_in_box(
                    id,
                    parent,
                    index,
                    parent_world,
                    start,
                    corner,
                    pid,
                    entry,
                    Some(self.image_layer_name(parent, given)),
                )
            }
            // Not box-dragging tools (`drags_a_box`).
            Tool::Pen
            | Tool::Pencil
            | Tool::Node
            | Tool::ImageEdit
            | Tool::Select
            | Tool::Scale
            | Tool::ShapeBuilder
            | Tool::Knife
            | Tool::Hand
            | Tool::Eyedropper => {
                return None;
            }
        })
    }

    /// The innermost frame **containing** the point, by its true rectangle as
    /// guides take it ([`Self::frame_at_world`]), so a rotated frame's corners
    /// outside it are open canvas. No fallback — see [`Self::draw_target`],
    /// which is what creation goes through.
    fn target_artboard(&self, world: Point) -> Option<(NodeId, Affine)> {
        let id = self.frame_at_world(world)?;
        Some((id, self.session.resolved.world_transform(id)?))
    }

    /// Where a layer drawn at `world` belongs: the frame under the point, or the
    /// current page; there is no fallback frame.
    pub(crate) fn draw_target(&self, world: Point) -> (NodeId, Affine) {
        self.target_artboard(world)
            .unwrap_or((self.session.page, Affine::IDENTITY))
    }

    /// `into` with its world transform where a caller chose the parent (a side
    /// panel drop, `drop_container_at`), else [`Self::draw_target`]'s answer.
    fn parent_or_target(&self, into: Option<NodeId>, world: Point) -> (NodeId, Affine) {
        match into {
            Some(p) => (
                p,
                self.session
                    .preview_world_transform(p)
                    .unwrap_or(Affine::IDENTITY),
            ),
            None => self.draw_target(world),
        }
    }

    // --- node tool ----------------------------------------------------------

    /// The path the node tool is editing: the selection, when it is a single
    /// `Path` and the tool is armed. Derived from the selection, not a second field.
    pub(crate) fn edited_path(&self) -> Option<NodeId> {
        if self.tool != Tool::Node {
            return None;
        }
        let [id] = *self.session.selection.ids() else {
            return None;
        };
        // The funnel every reader passes through: several doors arm the tool
        // without a lock check.
        if mastik_core::is_effectively_locked(&self.session.doc, id) {
            return None;
        }
        matches!(
            self.session.doc.get(id).map(|n| n.kind()),
            Some(NodeKind::Path { .. })
        )
        .then_some(id)
    }

    /// The edited path's subpaths in **world** space from the committed document —
    /// the fixed origin an edit is computed from, since the preview compounds.
    pub(crate) fn edited_subpaths(&self, id: NodeId) -> Option<(Affine, Vec<PenSubpath>)> {
        tools::path_subpaths(&self.session.doc, &self.session.resolved, id)
    }

    /// The same, read **through the preview** — where the points are right now.
    /// For anything that shows a point and for an incremental edit like a scrub
    /// ([`Self::nudge_points_tx`]).
    pub(crate) fn preview_subpaths(&self, id: NodeId) -> Option<(Affine, Vec<PenSubpath>)> {
        let NodeKind::Path {
            path, corner_radii, ..
        } = self.session.display_node(id)?.kind()
        else {
            return None;
        };
        let world = self.session.preview_world_transform(id)?;
        let mut subpaths = tools::pen_anchors(path, corner_radii);
        tools::map_subpaths(&mut subpaths, world);
        Some((world, subpaths))
    }

    /// Write a point edit of `id` made from [`Self::edited_subpaths`], kept
    /// symmetric on a mirrored path (`MastikApp::rewrite_points`).
    pub(crate) fn rewrite_edit(
        &self,
        id: NodeId,
        world: Affine,
        subpaths: Vec<PenSubpath>,
    ) -> Transaction {
        let base = self.edited_subpaths(id).map(|(_, b)| b).unwrap_or_default();
        self.rewrite_points(id, world, &base, subpaths)
    }

    /// [`Self::rewrite_edit`] for an edit made from [`Self::preview_subpaths`]: a
    /// scrub's increment, whose base is last frame's preview.
    fn rewrite_scrub(&self, id: NodeId, world: Affine, subpaths: Vec<PenSubpath>) -> Transaction {
        let base = self
            .preview_subpaths(id)
            .map(|(_, b)| b)
            .unwrap_or_default();
        self.rewrite_points(id, world, &base, subpaths)
    }

    fn node_input(&mut self, ui: &egui::Ui, resp: &egui::Response, rect: egui::Rect, ppp: f32) {
        let (pressed, released, shift, alt, ctrl) = ui.input(|i| {
            (
                i.pointer.primary_pressed(),
                i.pointer.primary_released(),
                i.modifiers.shift,
                i.modifiers.alt,
                i.modifiers.ctrl || i.modifiers.command,
            )
        });
        // With the edit's pen armed, Ctrl held is point editing instead, as the
        // standalone pen's Ctrl moves its run's points; Ctrl's own meanings here
        // (pull handles, bend) are then not on.
        let pen_points = self.pen_bias && ctrl;
        let ctrl = ctrl && !self.pen_bias;
        if pressed
            && resp.contains_pointer()
            && let Some(p) = ui.ctx().pointer_interact_pos()
        {
            self.node_press(self.to_world(p, rect, ppp), shift, alt, ctrl, !pen_points);
        }
        let Some(p) = resp.hover_pos().or_else(|| resp.interact_pointer_pos()) else {
            return;
        };
        let world = self.to_world(p, rect, ppp);
        // A double-click on a segment inserts an anchor, cancelling the drag the
        // second press armed.
        if crate::ui::double_clicked(ui, resp)
            && let Drag::Segment { id, at, t, .. } = self.drag
        {
            self.drag = Drag::None;
            self.insert_point(id, at, t);
            return;
        }
        match self.drag {
            Drag::Points { id, grab, anchor } => {
                let base = self.anchor_position(id, anchor);
                let (delta, _) = self.snapped_point(id, base, Some(anchor), world - grab, shift);
                let tx = self.points_tx(id, delta);
                self.session.set_preview(&tx);
                if released {
                    self.drag = Drag::None;
                    // Empty when the pointer never moved: a click leaves no undo step.
                    self.session.name_step("Edit path", icon::BEZIER_CURVE);
                    self.session.commit(tx);
                }
            }
            Drag::Handle { id, at, side } => {
                let tx = self.handle_tx(id, at, side, world, alt, shift);
                self.session.set_preview(&tx);
                if released {
                    self.drag = Drag::None;
                    self.session.name_step("Edit path", icon::BEZIER_CURVE);
                    self.session.commit(tx);
                }
            }
            // Plain moves; Ctrl (read live) shapes the curvature.
            Drag::Segment { id, at, t, grab } => {
                let raw = world - grab;
                // A bend moves control points and does not snap.
                let delta = match ctrl {
                    true => raw,
                    false => {
                        let base = self.segment_position(id, at, t);
                        self.snapped_point(id, base, None, raw, shift).0
                    }
                };
                let tx = self.segment_tx(id, at, t, delta, ctrl);
                self.session.set_preview(&tx);
                if released {
                    self.drag = Drag::None;
                    self.session.name_step("Edit path", icon::BEZIER_CURVE);
                    self.session.commit(tx);
                }
            }
            Drag::PointBox {
                id,
                handle,
                box_,
                grab,
            } => {
                let (at, _) = self.snapped_point_box(id, handle, grab, world);
                let tx = self.point_box_tx(id, handle, box_, at, shift, alt);
                self.session.set_preview(&tx);
                if released {
                    self.drag = Drag::None;
                    self.session.name_step("Edit path", icon::BEZIER_CURVE);
                    self.session.commit(tx);
                }
            }
            Drag::PointRotate { id, pivot, start } => {
                let tx = self.point_rotate_tx(id, pivot, start, world, shift);
                self.session.set_preview(&tx);
                if released {
                    self.drag = Drag::None;
                    self.session.name_step("Edit path", icon::BEZIER_CURVE);
                    self.session.commit(tx);
                }
            }
            Drag::Marquee { origin, mode, .. } => {
                self.extend_lasso(world);
                self.marquee_points(origin, world, mode);
                if released {
                    self.drag = Drag::None;
                }
            }
            _ => {}
        }
    }

    /// What the node tool would grab at `world`.
    ///
    /// Handles outrank anchors, but only a drawn one counts, matching
    /// `draw_points`: a subject anchor's ([`Self::subject_points`]) non-zero
    /// handle. A corner's zero-length handles would otherwise turn a second click
    /// into a curve; `Ctrl`+drag does that.
    fn node_grab(&self, world: Point) -> Option<NodeGrab> {
        let id = self.edited_path()?;
        let (_, subpaths) = self.edited_subpaths(id)?;
        let slop = f64::from(PEN_PICK_PX) / self.points_per_world();
        let anchors = || {
            subpaths.iter().enumerate().flat_map(|(s, sub)| {
                sub.anchors
                    .iter()
                    .enumerate()
                    .map(move |(a, an)| ((s, a), an))
            })
        };
        let nearest = |a: &(NodeGrab, Point), b: &(NodeGrab, Point)| {
            (a.1 - world).hypot().total_cmp(&(b.1 - world).hypot())
        };
        // A selected segment's ends draw their handles, so they offer them too.
        let subject = self.subject_points(id);
        let handle = anchors()
            .filter(|(at, _)| subject.contains(at))
            .flat_map(|(at, an)| {
                Side::BOTH.map(|side| (NodeGrab::Handle(at, side), an.handle(side), an.at))
            })
            .filter(|(_, p, at)| (*p - *at).hypot() > HANDLE_DRAWN)
            .map(|(grab, p, _)| (grab, p))
            .filter(|(_, p)| (*p - world).hypot() <= slop)
            .min_by(nearest);
        if let Some((grab, _)) = handle {
            return Some(grab);
        }
        let anchor = anchors()
            .map(|(at, an)| (NodeGrab::Anchor(at), an.at))
            .filter(|(_, p)| (*p - world).hypot() <= slop)
            .min_by(nearest);
        if let Some((grab, _)) = anchor {
            return Some(grab);
        }
        let zoom = self.points_per_world();
        if let Some(box_) = self.point_box(id) {
            let corner = Handle::CORNERS
                .into_iter()
                .map(|h| (NodeGrab::Box(h), box_handle_at(box_, h)))
                .filter(|(_, p)| (*p - world).hypot() <= f64::from(HANDLE_PICK_PX) / zoom)
                .min_by(nearest);
            if let Some((grab, _)) = corner {
                return Some(grab);
            }
            // Sides are invisible bands, after the corners (a corner lies in two).
            let side = Handle::EDGES
                .into_iter()
                .map(|h| (NodeGrab::Box(h), box_edge_distance(box_, h, world)))
                .filter(|(_, d)| *d <= f64::from(EDGE_PICK_PX) / zoom)
                .min_by(|a, b| a.1.total_cmp(&b.1));
            if let Some((grab, _)) = side {
                return Some(grab);
            }
            // `Handles::rotate_zone`'s rule in world space.
            let ring = (
                f64::from(HANDLE_PICK_PX) / zoom,
                f64::from(ROTATE_RING_PX) / zoom,
            );
            if !box_.contains(world)
                && Handle::CORNERS.into_iter().any(|h| {
                    let d = (box_handle_at(box_, h) - world).hypot();
                    d > ring.0 && d <= ring.0 + ring.1
                })
            {
                return Some(NodeGrab::BoxRotate);
            }
        }
        // Finally the ink, numbered by core's own walk (`geometry::nearest_segment`).
        // Rejected first against the control hull, which contains the ink, so the
        // per-frame `BezPath` build is skipped off the path. Not a revision-keyed
        // cache: a preview changes without moving `EditorSession::revision`.
        let hull = subpaths
            .iter()
            .flat_map(|s| s.anchors.iter())
            .flat_map(|a| [a.at, a.leaving(), a.arriving()])
            .fold(None::<KRect>, |acc, p| {
                Some(match acc {
                    Some(r) => r.union_pt(p),
                    None => KRect::from_points(p, p),
                })
            })?;
        if !hull.inflate(slop, slop).contains(world) {
            return None;
        }
        self.segment_walks.set(self.segment_walks.get() + 1);
        let hit = geometry::nearest_segment(&tools::pen_path(&subpaths), world)?;
        (hit.distance <= slop).then_some(NodeGrab::Segment((hit.subpath, hit.anchor), hit.t))
    }

    /// The box over the selected points, in world space — the frame a scale
    /// gesture is measured in. Two points at least, read from the preview so it
    /// tracks the drag; a single selected segment gets none (it has its own
    /// move and bend).
    fn point_box(&self, id: NodeId) -> Option<KRect> {
        if self.points.segment_count(id) == 1 {
            return None;
        }
        let points: Vec<PointRef> = self.subject_points(id);
        if points.len() < 2 {
            return None;
        }
        let (_, subpaths) = self.preview_subpaths(id)?;
        tools::points_box(&subpaths, &points)
    }

    /// `pen` lets an armed pen claim the press first ([`PenVerb`]).
    fn node_press(&mut self, world: Point, shift: bool, alt: bool, ctrl: bool, pen: bool) {
        let id = match self.edited_path() {
            Some(id) => id,
            None => {
                // Nothing under edit yet: this press picks a path (the leaf) only.
                match self.pick_leaf(world).filter(|id| self.is_path(*id)) {
                    Some(id) => self.session.selection.set_one(id),
                    None => self.session.selection.clear(),
                }
                self.points.clear();
                return;
            }
        };
        // The pen's verbs first, when armed; [`PenVerb`] declines targets it does not claim.
        if let Some(verb) = self.pen_verb(world).filter(|_| pen) {
            self.pen_verb_press(id, world, shift, verb);
            return;
        }
        match self.node_grab(world) {
            Some(NodeGrab::Handle(at, side)) => {
                self.drag = Drag::Handle { id, at, side };
            }
            // `Ctrl`+drag pulls handles out of the anchor, mirrored unless `Alt`.
            Some(NodeGrab::Anchor(at)) if ctrl => {
                self.points.set_one(id, at);
                self.drag = Drag::Handle {
                    id,
                    at,
                    side: Side::Out,
                };
            }
            // No `Alt`+click removal: a destructive click is one slipped modifier away.
            Some(NodeGrab::Anchor(at)) if shift => self.points.toggle(id, at),
            Some(NodeGrab::Anchor(at)) => {
                // An already-selected anchor keeps the set: a multi-point drag can
                // start from any member.
                if !self.points.contains(id, at) {
                    self.points.set_one(id, at);
                }
                self.drag = Drag::Points {
                    id,
                    grab: world,
                    anchor: at,
                };
            }
            // Captured at press: a per-frame read would be the box being moved.
            Some(NodeGrab::Box(handle)) => {
                if let Some(box_) = self.point_box(id) {
                    self.drag = Drag::PointBox {
                        id,
                        handle,
                        box_,
                        grab: world,
                    };
                }
            }
            Some(NodeGrab::BoxRotate) => {
                if let Some(box_) = self.point_box(id) {
                    let pivot = box_.center();
                    let v = world - pivot;
                    self.drag = Drag::PointRotate {
                        id,
                        pivot,
                        start: v.y.atan2(v.x),
                    };
                }
            }
            // Shift extends the segment selection without arming a drag.
            Some(NodeGrab::Segment(at, _)) if shift => self.points.toggle_segment(id, at),
            Some(NodeGrab::Segment(at, t)) => {
                if !self.points.contains_segment(id, at) {
                    self.points.set_segment(id, at);
                }
                self.drag = Drag::Segment {
                    id,
                    at,
                    t,
                    grab: world,
                };
            }
            // Nothing grabbed: another path under the pointer becomes the subject.
            None if self
                .pick_leaf(world)
                .is_some_and(|p| p != id && self.is_path(p)) =>
            {
                if let Some(other) = self.pick_leaf(world) {
                    self.session.selection.set_one(other);
                }
                self.points.clear();
            }
            // Otherwise a marquee over points (`node_input` interprets it).
            None => {
                self.drag = Drag::Marquee {
                    origin: world,
                    mode: MarqueeMode::from_modifiers(shift, alt),
                    base: Box::new(self.session.selection.clone()),
                    points: Some(Box::new(self.points.clone())),
                    lasso: self.lasso.then(|| vec![world]),
                };
            }
        }
    }

    /// Select the anchors inside the marquee's box or loop, live, by `mode` as the
    /// layer marquee does, applied afresh each frame to the points held at the
    /// press. Anchors only: a handle belongs to its point.
    fn marquee_points(&mut self, origin: Point, end: Point, mode: MarqueeMode) {
        let Some(id) = self.edited_path() else { return };
        let Some((_, subpaths)) = self.edited_subpaths(id) else {
            return;
        };
        let Drag::Marquee {
            points: Some(base),
            lasso,
            ..
        } = &self.drag
        else {
            return;
        };
        let mut next = (**base).clone();
        let area = KRect::new(
            origin.x.min(end.x),
            origin.y.min(end.y),
            origin.x.max(end.x),
            origin.y.max(end.y),
        );
        let inside = |p: Point| match lasso {
            Some(trail) => mastik_core::inside_loop(trail, p),
            None => area.contains(p),
        };
        if mode == MarqueeMode::Replace {
            next.clear();
        }
        for (s, sub) in subpaths.iter().enumerate() {
            for (a, an) in sub.anchors.iter().enumerate() {
                let on = next.contains(id, (s, a));
                let flip = match mode {
                    MarqueeMode::Replace => !on,
                    MarqueeMode::Toggle => true,
                    MarqueeMode::Subtract => on,
                };
                if inside(an.at) && flip {
                    next.toggle(id, (s, a));
                }
            }
        }
        self.points = next;
    }

    /// Whether `id` is a `Path` — the node tool's only subject.
    fn is_path(&self, id: NodeId) -> bool {
        matches!(
            self.session.doc.get(id).map(|n| n.kind()),
            Some(NodeKind::Path { .. })
        )
    }

    /// The anchors the node tool is acting on: the selected set, or for a selected
    /// segment the two anchors it runs between. Delete alone reads the segment
    /// itself: removing a segment leaves a gap, removing its points heals.
    pub(crate) fn subject_points(&self, id: NodeId) -> Vec<PointRef> {
        let segments: Vec<PointRef> = self.points.segments(id).collect();
        if segments.is_empty() {
            return self.points.on(id).collect();
        }
        let Some((_, subpaths)) = self.edited_subpaths(id) else {
            return Vec::new();
        };
        // Two selected segments that meet share an anchor, which must not move twice.
        let mut ends: Vec<PointRef> = segments
            .iter()
            .filter_map(|at| tools::segment_ends(&subpaths, *at))
            .flat_map(|(a, b)| [a, b])
            .collect();
        ends.sort_unstable();
        ends.dedup();
        ends
    }

    /// The selected anchors of `id`, in world space — what the inspector's X/Y
    /// reads and what align counts.
    pub(crate) fn selected_point_positions(&self, id: NodeId) -> Vec<Point> {
        let Some((_, subpaths)) = self.preview_subpaths(id) else {
            return Vec::new();
        };
        self.subject_points(id)
            .into_iter()
            .filter_map(|(s, a)| Some(subpaths.get(s)?.anchors.get(a)?.at))
            .collect()
    }

    /// The one selected anchor and its control point on `side`, in world space —
    /// what the inspector's handle fields read, from the preview. Exactly one
    /// anchor, or nothing (the fields dim).
    pub(crate) fn selected_handle(&self, id: NodeId, side: Side) -> Option<(PointRef, Point)> {
        let [at] = *self.subject_points(id) else {
            return None;
        };
        let (_, subpaths) = self.preview_subpaths(id)?;
        let an = subpaths.get(at.0)?.anchors.get(at.1)?;
        Some((at, an.handle(side)))
    }

    /// Move one control point by `delta` from where the **preview** has it — the
    /// handle counterpart of `nudge_points_tx`. The mirror is preserved per
    /// [`PenAnchor::is_smooth`], since a field has no `Alt`; no retract or tangent snap.
    pub(crate) fn nudge_handle_tx(
        &self,
        id: NodeId,
        at: PointRef,
        side: Side,
        delta: Vec2,
    ) -> Transaction {
        let Some((world, mut subpaths)) = self.preview_subpaths(id) else {
            return Transaction::default();
        };
        let Some(an) = subpaths.get(at.0).and_then(|s| s.anchors.get(at.1)) else {
            return Transaction::default();
        };
        let (to, break_pair) = (an.handle(side) + delta, !an.is_smooth());
        if let Some(an) = subpaths.get_mut(at.0).and_then(|s| s.anchors.get_mut(at.1)) {
            an.pull_side(side, to, break_pair);
        }
        self.rewrite_scrub(id, world, subpaths)
    }

    /// Align the selected points: the align row's verb, redirected from layers to
    /// points while the node tool is up. One commit.
    pub(crate) fn align_points(&mut self, axis: build::Axis, edge: build::Edge) {
        self.name_step_as(crate::menu::Item::Align(axis, edge));
        self.edit_points(Some("Aligned"), None, |subpaths, points| {
            tools::align_points(subpaths, points, axis, edge)
        });
    }

    /// Distribute the selected points along `axis`, as [`Self::align_points`] aligns them.
    pub(crate) fn distribute_points(&mut self, axis: build::Axis) {
        self.name_step_as(crate::menu::Item::Distribute(axis));
        self.edit_points(Some("Distributed"), None, |subpaths, points| {
            tools::distribute_points(subpaths, points, axis)
        });
    }

    /// *Make corner* / *Make smooth* over the point selection
    /// (`docs/context-menus.md` §6.5), as one commit; the rule is
    /// `tools::set_smoothness`.
    pub(crate) fn set_point_smoothness(&mut self, smooth: bool) {
        let verb = if smooth { "Smoothed" } else { "Cornered" };
        self.name_step_as(crate::menu::Item::SetSmooth(smooth));
        self.edit_points(Some(verb), None, |subpaths, points| {
            tools::set_smoothness(subpaths, points, smooth)
        });
    }

    /// Step the point selection one anchor along the path — `Tab` and
    /// `Shift`+`Tab` (`app::dispatch`): one flat wrapping order over the whole
    /// path, from the subject's last point. Silent; reveals where it lands.
    pub(crate) fn step_point(&mut self, forward: bool) {
        let Some(id) = self.edited_path() else { return };
        let Some((_, subpaths)) = self.edited_subpaths(id) else {
            return;
        };
        let order: Vec<PointRef> = subpaths
            .iter()
            .enumerate()
            .flat_map(|(s, sub)| (0..sub.anchors.len()).map(move |a| (s, a)))
            .collect();
        if order.is_empty() {
            return;
        }
        let from = self
            .subject_points(id)
            .last()
            .and_then(|at| order.iter().position(|o| o == at));
        let next = match (from, forward) {
            (Some(i), true) => (i + 1) % order.len(),
            (Some(i), false) => (i + order.len() - 1) % order.len(),
            (None, true) => 0,
            (None, false) => order.len() - 1,
        };
        self.points.set_one(id, order[next]);
        self.reveal_selection();
    }

    /// Arrow-key nudge of the selected points (`app::dispatch`). Silent, so a held
    /// key writes no status line per repeat; the camera stays put, as a layer
    /// nudge's does.
    pub(crate) fn nudge_points(&mut self, delta: Vec2) {
        self.edit_points(None, Some("nudge-points"), |subpaths, points| {
            tools::move_points(subpaths, points, delta)
        });
    }

    /// Run `edit` over the edited path's world-space subpaths and commit the
    /// result, saying `done` if anything changed.
    ///
    /// `run` names the verb when consecutive calls should undo as one step (an
    /// arrow-key nudge; `EditorSession::commit_run`).
    fn edit_points(
        &mut self,
        done: Option<&str>,
        run: Option<&'static str>,
        edit: impl FnOnce(&mut [PenSubpath], &[PointRef]),
    ) {
        let Some(id) = self.edited_path() else { return };
        let Some((world, mut subpaths)) = self.edited_subpaths(id) else {
            return;
        };
        let points: Vec<PointRef> = self.subject_points(id);
        edit(&mut subpaths, &points);
        let tx = self.rewrite_edit(id, world, subpaths);
        if tx.0.is_empty() {
            return;
        }
        let applied = match run {
            Some(verb) => self.session.commit_run(tx, verb),
            None => self.session.commit(tx),
        };
        if applied && let Some(done) = done {
            self.session.info(done);
        }
    }

    /// The transaction one numeric-spacing edit produces for the point subject;
    /// absolute, so it reads the committed subpaths.
    pub(crate) fn point_spacing_tx(&self, axis: build::Axis, gap: f64) -> Transaction {
        let Some(id) = self.edited_path() else {
            return Transaction::default();
        };
        let Some((world, mut subpaths)) = self.edited_subpaths(id) else {
            return Transaction::default();
        };
        let points: Vec<_> = self.subject_points(id);
        tools::space_points(&mut subpaths, &points, axis, gap);
        self.rewrite_edit(id, world, subpaths)
    }

    /// The gaps the spacing field shows, from [`Self::preview_subpaths`], or a
    /// field's own drag could not move it.
    pub(crate) fn point_spacings(&self, axis: build::Axis) -> Vec<f64> {
        let Some(id) = self.edited_path() else {
            return Vec::new();
        };
        let Some((_, subpaths)) = self.preview_subpaths(id) else {
            return Vec::new();
        };
        tools::point_spacings(&subpaths, &self.subject_points(id), axis)
    }

    /// Move every selected point of `id` by a drag's total `delta`, from the
    /// committed path. Empty when nothing changed, which keeps a click off the
    /// undo stack.
    pub(crate) fn points_tx(&self, id: NodeId, delta: Vec2) -> Transaction {
        let Some((world, mut subpaths)) = self.edited_subpaths(id) else {
            return Transaction::default();
        };
        let points: Vec<_> = self.subject_points(id);
        tools::move_points(&mut subpaths, &points, delta);
        self.rewrite_edit(id, world, subpaths)
    }

    /// The corner radius the radius field should show for `id`, and whether any
    /// anchor it would write to is a corner at all (`None` dims the field). The
    /// largest, so adding a corner never makes the field jump down.
    pub(crate) fn corner_radius_of(&self, id: NodeId, points: Option<&[PointRef]>) -> Option<f64> {
        let (_, subpaths) = self.preview_subpaths(id)?;
        let mut any = false;
        let mut most: f64 = 0.0;
        for (s, sub) in subpaths.iter().enumerate() {
            for (a, an) in sub.anchors.iter().enumerate() {
                if points.is_some_and(|p| !p.contains(&(s, a))) || !an.is_corner() {
                    continue;
                }
                any = true;
                most = most.max(an.radius);
            }
        }
        any.then_some(most)
    }

    /// Set the corner radius on `id` — the selected points, or every corner when
    /// `points` is `None`. Corner anchors only: one with live handles has no
    /// corner to cut. Measured from the preview, because a field scrubs against it.
    pub(crate) fn corner_radius_tx(
        &self,
        id: NodeId,
        points: Option<&[PointRef]>,
        radius: f64,
    ) -> Transaction {
        let Some((world, mut subpaths)) = self.preview_subpaths(id) else {
            return Transaction::default();
        };
        for (s, sub) in subpaths.iter_mut().enumerate() {
            for (a, an) in sub.anchors.iter_mut().enumerate() {
                if points.is_some_and(|p| !p.contains(&(s, a))) || !an.is_corner() {
                    continue;
                }
                an.radius = radius.max(0.0);
            }
        }
        self.rewrite_scrub(id, world, subpaths)
    }

    /// Move the selected points by `delta` from where the preview has them. The
    /// counterpart to `points_tx`: a drag hands over its total since the press
    /// (applied to the committed path), a scrubbed field one frame's increment
    /// (applied to the preview, or it never accumulates).
    pub(crate) fn nudge_points_tx(&self, id: NodeId, delta: Vec2) -> Transaction {
        let Some((world, mut subpaths)) = self.preview_subpaths(id) else {
            return Transaction::default();
        };
        let points: Vec<_> = self.subject_points(id);
        tools::move_points(&mut subpaths, &points, delta);
        self.rewrite_scrub(id, world, subpaths)
    }

    /// The delta a node-tool drag should apply, and the marks explaining it. The
    /// aimed point `base` snaps, not the box round the set; Shift constrains as in
    /// [`Self::snapped_move`]. The path's box is left out of the targets since it
    /// moves with the points, but its anchors and segments that stay put are in
    /// ([`Self::point_snapping`]). When `grabbed` is the anchor at `base`, its
    /// neighbours that stay put are what tangent and perpendicular snaps are drawn
    /// from.
    fn snapped_point(
        &self,
        id: NodeId,
        base: Option<Point>,
        grabbed: Option<PointRef>,
        raw: Vec2,
        shift: bool,
    ) -> (Vec2, snap::Marks) {
        if !self.gesture_travelled(raw) {
            return (raw, snap::Marks::default());
        }
        let axes = snap::move_axes(raw, shift);
        let delta = snap::constrain(raw, axes);
        let Some(base) = base else {
            return (delta, snap::Marks::default());
        };
        let want = base + delta;
        // A mirrored path's images move too.
        let moving = self.with_mirrored_points(id, &self.subject_points(id));
        let mut s = self.point_snapping(&[id], Some((id, &moving)), want);
        if self.snap_shapes
            && let Some(at) = grabbed
            && let Some((_, subpaths)) = self.edited_subpaths(id)
        {
            s.outlines.from = joined_anchors(&subpaths, at, &moving);
        }
        let result = snap::snap_point(want, axes, &s);
        (delta + (result.at - want), result.into())
    }

    /// Whether a gesture has travelled far enough to be one — the gate on every
    /// snap in the node tool, since a snap on an unmoved click would edit the
    /// document and `rewrite_path` cannot catch it. The threshold is [`MIN_CREATE_PX`].
    fn gesture_travelled(&self, raw: Vec2) -> bool {
        raw.hypot() * self.points_per_world() >= MIN_CREATE_PX
    }

    /// Where the anchor `at` of `id` sits in the **committed** document — the
    /// origin a canvas drag's total delta is measured from.
    fn anchor_position(&self, id: NodeId, at: PointRef) -> Option<Point> {
        let (_, subpaths) = self.edited_subpaths(id)?;
        Some(subpaths.get(at.0)?.anchors.get(at.1)?.at)
    }

    /// The pointer a point-box scale should use, and the lines explaining it. Only
    /// the handle's own axes ([`Self::resize_axes`]) snap — a side band must not
    /// draw a guide for the axis it cannot move — behind [`Self::snapped_point`]'s
    /// travel guard.
    fn snapped_point_box(
        &self,
        id: NodeId,
        handle: Handle,
        grab: Point,
        world: Point,
    ) -> (Point, Vec<snap::Guide>) {
        if !self.gesture_travelled(world - grab) {
            return (world, Vec::new());
        }
        let axes = self.resize_axes(Target::Layer(id), handle);
        let snapped = snap::snap_point(world, axes, &self.snapping(&[id]));
        (snapped.at, snapped.guides)
    }

    /// The point on a segment the press grabbed, committed-side.
    fn segment_position(&self, id: NodeId, at: PointRef, t: f64) -> Option<Point> {
        let (_, subpaths) = self.edited_subpaths(id)?;
        tools::segment_point(&subpaths, at, t)
    }

    /// Move or bend the segment leaving `at`; `delta` is the total travel since
    /// the press. One function because `Ctrl` switches verbs mid-drag.
    fn segment_tx(&self, id: NodeId, at: PointRef, t: f64, delta: Vec2, bend: bool) -> Transaction {
        let Some((world, mut subpaths)) = self.edited_subpaths(id) else {
            return Transaction::default();
        };
        if bend {
            tools::bend_segment(&mut subpaths, at, t, delta);
        } else {
            tools::move_points(&mut subpaths, &self.subject_points(id), delta);
        }
        self.rewrite_edit(id, world, subpaths)
    }

    /// Scale the selected points about the box the press captured: Shift holds the
    /// ratio, Alt the centre; always geometry scaling.
    fn point_box_tx(
        &self,
        id: NodeId,
        handle: Handle,
        box_: KRect,
        world: Point,
        shift: bool,
        alt: bool,
    ) -> Transaction {
        let Some((wt, mut subpaths)) = self.edited_subpaths(id) else {
            return Transaction::default();
        };
        let points: Vec<PointRef> = self.subject_points(id);
        tools::resize_points(
            &mut subpaths,
            &points,
            box_,
            handle,
            world,
            tools::Resize::geometry(shift, alt),
        );
        self.rewrite_edit(id, wt, subpaths)
    }

    /// Turn the selected points about the box's centre. Shift snaps to
    /// `ROTATE_SNAP` steps; otherwise unsnapped.
    fn point_rotate_tx(
        &self,
        id: NodeId,
        pivot: Point,
        start: f64,
        world: Point,
        shift: bool,
    ) -> Transaction {
        let Some((wt, mut subpaths)) = self.edited_subpaths(id) else {
            return Transaction::default();
        };
        let v = world - pivot;
        let mut angle = v.y.atan2(v.x) - start;
        if shift {
            angle = (angle / ROTATE_SNAP).round() * ROTATE_SNAP;
        }
        tools::rotate_points(&mut subpaths, &self.subject_points(id), pivot, angle);
        self.rewrite_edit(id, wt, subpaths)
    }

    /// Insert an anchor into the segment leaving `at`, at parameter `t`, and select
    /// it — the insert renumbers the subpath, so the old set would be stale.
    fn insert_point(&mut self, id: NodeId, at: PointRef, t: f64) {
        let Some((world, mut subpaths)) = self.edited_subpaths(id) else {
            return;
        };
        // A mirrored path takes the point's images too (`mirrored_inserts`); the
        // one asked for is found again by where it landed.
        let inserts = self.mirrored_inserts(id, at, t);
        let wanted = tools::segment_point(&subpaths, at, t);
        let many = inserts.len() > 1;
        let mut new = None;
        for (seg, u) in inserts {
            new = tools::insert_point(&mut subpaths, seg, u).or(new);
        }
        let Some(mut new) = new else {
            return;
        };
        if let Some(p) = wanted.filter(|_| many) {
            let refs = subpaths.iter().enumerate().flat_map(|(s, sub)| {
                sub.anchors
                    .iter()
                    .enumerate()
                    .map(move |(i, a)| ((s, i), a.at))
            });
            if let Some((r, _)) =
                refs.min_by(|x, y| (x.1 - p).hypot().total_cmp(&(y.1 - p).hypot()))
            {
                new = r;
            }
        }
        let tx = self.rewrite_edit(id, world, subpaths);
        if !self.session.has_step_name() {
            self.session.name_step("Add point", icon::PLUS);
        }
        if self.session.commit(tx) {
            self.points.set_one(id, new);
            self.session.info("Point added");
        }
    }

    /// The segment under `world` and the parameter along it, or `None` when the
    /// pointer is on a point, the box over them, or nothing of this path. The one
    /// query behind *Add point here* (`context-menus.md` §6.5), wrapping
    /// [`Self::node_grab`] so the row means what a click there would do.
    pub(crate) fn segment_at(&self, world: Point) -> Option<(PointRef, f64)> {
        match self.node_grab(world)? {
            NodeGrab::Segment(at, t) => Some((at, t)),
            _ => None,
        }
    }

    /// Insert an anchor at `world` on the edited path, for the menu row that has a
    /// position where the keyboard has none.
    pub(crate) fn add_point_at(&mut self, world: Point) {
        let Some(id) = self.edited_path() else { return };
        let Some((at, t)) = self.segment_at(world) else {
            return;
        };
        self.insert_point(id, at, t);
    }

    /// The path and the two open ends *Join* would fuse — the row's gate and the
    /// verb's own subject, asked once (`tools::joinable_ends`).
    pub(crate) fn join_subject(&self) -> Option<(NodeId, PointRef, PointRef)> {
        let id = self.edited_path()?;
        let (_, subpaths) = self.edited_subpaths(id)?;
        let points: Vec<PointRef> = self.points.on(id).collect();
        let (a, b) = tools::joinable_ends(&subpaths, &points)?;
        Some((id, a, b))
    }

    /// The path and the selected anchors *Split at point* cuts at
    /// (`edit::splittable`), or the sentence its row and button dim with
    /// (`edit::split_refusal`).
    pub(crate) fn split_subject(&self) -> Result<(NodeId, Vec<PointRef>), &'static str> {
        const NO_POINT: &str = "Select a point to split at";
        let id = self.edited_path().ok_or(NO_POINT)?;
        let (_, subpaths) = self.edited_subpaths(id).ok_or(NO_POINT)?;
        let points: Vec<PointRef> = self.points.on(id).collect();
        if points.is_empty() {
            return Err(NO_POINT);
        }
        let points = self.with_mirrored_points(id, &points);
        match tools::split_refusal(&subpaths, &points) {
            None => Ok((id, points)),
            Some(why) => Err(why),
        }
    }

    /// Cut the edited path at its selected anchors (`tools::split_at_points`). Of
    /// the two ends each split leaves, the one whose run leaves toward `pointer`
    /// stays selected, so the next drag pulls the ends apart; with no pointer, the
    /// starting end. One undo step.
    pub(crate) fn split_points(&mut self, pointer: Option<Point>) {
        let Ok((id, points)) = self.split_subject() else {
            return;
        };
        let Some((world, subpaths)) = self.edited_subpaths(id) else {
            return;
        };
        let (list, pairs) = tools::split_at_points(&subpaths, &points);
        let tx = tools::rewrite_path(id, world, &list, self.drawn_path(id));
        self.name_step_as(crate::menu::Item::SplitAtPoint);
        if tx.0.is_empty() || !self.session.commit(tx) {
            return;
        }
        // The neighbour each end's run leads to.
        let toward = |(s, a): PointRef, step: isize| -> Option<Point> {
            Some(list.get(s)?.anchors.get(a.checked_add_signed(step)?)?.at)
        };
        let kept: Vec<PointRef> = pairs
            .iter()
            .map(|&(finishing, starting)| {
                let near = |end, step| {
                    pointer
                        .zip(toward(end, step))
                        .map_or(f64::INFINITY, |(p, n)| p.distance(n))
                };
                match near(finishing, -1) < near(starting, 1) {
                    true => finishing,
                    false => starting,
                }
            })
            .collect();
        self.points.clear();
        for at in kept {
            self.points.toggle(id, at);
        }
        self.session.info(match pairs.len() {
            1 => "Split the path at the point".to_owned(),
            n => format!("Split the path at {n} points"),
        });
    }

    /// What *Join paths* would fuse: two selected, unlocked path layers, the one kept
    /// (the key layer, else the first selected) and the one folded into it, with the
    /// nearest pair of open ends between them in world space. Else the sentence the
    /// menu row dims with.
    pub(crate) fn join_layers_subject(
        &self,
    ) -> Result<(NodeId, NodeId, PointRef, PointRef), &'static str> {
        let sel = &self.session.selection;
        let [a, b] = sel.ids() else {
            return Err("Needs two path layers");
        };
        let keep = sel.key().filter(|k| k == a || k == b).unwrap_or(*a);
        let other = if keep == *a { *b } else { *a };
        let doc = &self.session.doc;
        if [keep, other]
            .iter()
            .any(|id| mastik_core::is_effectively_locked(doc, *id))
        {
            return Err("One of these paths is locked");
        }
        let (ra, rb) =
            tools::path_join_ends(&self.session.doc, &self.session.resolved, keep, other)?;
        Ok((keep, other, ra, rb))
    }

    /// *Join paths*: the second path layer's subpaths move into the first, and the
    /// nearest pair of open ends between them splice into one run
    /// ([`Self::join_layers_subject`], `tools::join_paths`). The kept layer keeps its
    /// paint and name; the other goes. One undo step.
    pub(crate) fn join_layers(&mut self) {
        let Ok((keep, other, _, _)) = self.join_layers_subject() else {
            return;
        };
        let Ok(tx) = tools::join_paths(&self.session.doc, &self.session.resolved, keep, other)
        else {
            return;
        };
        if self.session.commit(tx) {
            self.session.selection.set_one(keep);
            self.session.info("Joined two paths");
        }
    }

    /// Join the two selected open ends — `context-menus.md` §6.5's last row, the
    /// selection-driven twin of the pen's join. The new segment becomes the
    /// selection, since the edit renumbers the run.
    pub(crate) fn join_points(&mut self) {
        let Some((id, a, b)) = self.join_subject() else {
            return;
        };
        let Some((world, subpaths)) = self.edited_subpaths(id) else {
            return;
        };
        let Some((list, seam)) = tools::join_ends(&subpaths, a, b) else {
            return;
        };
        let tx = tools::rewrite_path(id, world, &list, self.drawn_path(id));
        self.name_step_as(crate::menu::Item::Join);
        if !tx.0.is_empty() && self.session.commit(tx) {
            self.points.set_segment(id, seam);
            self.session.info(match a.0 == b.0 {
                true => "Closed this subpath",
                false => "Joined two subpaths of this path",
            });
        }
    }

    /// Remove the selected segments, and with them the runs' closure or, on an
    /// open path, their continuity — the counterpart to Delete's healing removal
    /// of a *point* (`delete_points`).
    fn remove_segments(&mut self, id: NodeId, cuts: &[PointRef]) {
        let Some((world, subpaths)) = self.edited_subpaths(id) else {
            return;
        };
        let left = tools::remove_segments(&subpaths, cuts);
        // Nothing left to draw: delete the node rather than keep an empty layer.
        if left.is_empty() {
            self.points.clear();
            self.delete_selection();
            return;
        }
        let tx = tools::rewrite_path(id, world, &left, self.drawn_path(id));
        if !tx.0.is_empty() && self.session.commit(tx) {
            // The cut renumbers, so the set is dropped rather than remapped.
            self.points.clear();
            self.session.info("Segment removed");
        }
    }

    /// Pull the handle `side` of the anchor `at` to `to`; Alt breaks the pair. With
    /// Shift the handle steps to an eighth of a turn on the canvas
    /// ([`Self::handle_step`]), and the soft pull onto the axes and the partner
    /// handle is off, since the step already decides the angle.
    fn handle_tx(
        &self,
        id: NodeId,
        at: PointRef,
        side: Side,
        to: Point,
        alt: bool,
        shift: bool,
    ) -> Transaction {
        let Some((world, mut subpaths)) = self.edited_subpaths(id) else {
            return Transaction::default();
        };
        let zoom = self.points_per_world();
        let snap = f64::from(PEN_PICK_PX) / zoom;
        let (to, tangent) = match shift.then(|| self.handle_step(id, at, to)).flatten() {
            Some(stepped) => (stepped, 0.0),
            None => (to, f64::from(TANGENT_SNAP_PX) / zoom),
        };
        tools::pull_handle(&mut subpaths, at, side, to, alt, snap, tangent);
        self.rewrite_edit(id, world, subpaths)
    }

    /// Where a Shift-dragged handle of the anchor `at` lands for the pointer at `to`:
    /// on the nearest eighth of a turn from the anchor, measured on the canvas so 0°,
    /// 45° and 90° are across, diagonal and up, its length the pointer's projection.
    /// `None` when the anchor is gone.
    fn handle_step(&self, id: NodeId, at: PointRef, to: Point) -> Option<Point> {
        let (_, subpaths) = self.edited_subpaths(id)?;
        let anchor = subpaths.get(at.0)?.anchors.get(at.1)?.at;
        Some(self.axial_corner(anchor, to))
    }

    /// The angle a Shift-dragged handle stepped to: a dashed line through its anchor
    /// along it, both ways, in the snaps' red, and the angle on a pill beside the
    /// anchor, counted as the pen's segment readout counts it.
    fn draw_handle_step(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        ppp: f32,
        id: NodeId,
        at: PointRef,
        pointer: Point,
    ) {
        let (Some(end), Some(anchor)) = (
            self.handle_step(id, at, pointer),
            self.anchor_position(id, at),
        ) else {
            return;
        };
        let (a, e) = (
            self.to_screen(anchor, rect, ppp),
            self.to_screen(end, rect, ppp),
        );
        let along = e - a;
        if along.length() < 1.0 {
            return;
        }
        let reach = along.normalized() * (along.length() + HANDLE_STEP_OVERHANG_PX);
        let ink = egui::Stroke::new(1.0, color::MEASURE);
        ui::dashed_poly(painter, &[a - reach, a + reach], ink, ui::Dash::Trace);
        // As [`segment_readout`] and the Rotation field count: clockwise from
        // the right, since y grows down, −180…180. `+ 0.0` turns a `-0` into `0`.
        let degrees = f64::from(along.y)
            .atan2(f64::from(along.x))
            .to_degrees()
            .round()
            + 0.0;
        crate::ui::canvas_pill(
            painter,
            a + egui::vec2(SNAP_CHIP_GAP, -SNAP_CHIP_GAP),
            egui::Align2::LEFT_BOTTOM,
            &format!("{degrees}°"),
            color::MEASURE,
        );
    }

    /// The **committed** outline and radii of `id` as drawn, for `rewrite_path`'s
    /// no-op comparison — both, so a radius scrubbed away and back is no undo step.
    /// Drawn, as `edited_subpaths` reads it, so a click on a stretched path writes
    /// nothing.
    pub(crate) fn drawn_path(&self, id: NodeId) -> Option<(&mastik_core::kurbo::BezPath, &[f64])> {
        match self.session.resolved.used_kind(&self.session.doc, id)? {
            NodeKind::Path {
                path, corner_radii, ..
            } => Some((path, corner_radii)),
            _ => None,
        }
    }

    /// Remove the selected points, healing each subpath — the node tool's Delete,
    /// intercepted in `app::dispatch` or `Action::Delete` would delete the layer.
    pub(crate) fn delete_points(&mut self) {
        let Some(id) = self.edited_path() else { return };
        // `PointSet` holds points or segments, never both.
        let cuts: Vec<PointRef> = self.points.segments(id).collect();
        if !cuts.is_empty() {
            self.remove_segments(id, &cuts);
            return;
        }
        let Some((world, subpaths)) = self.edited_subpaths(id) else {
            return;
        };
        let points: Vec<_> = self.points.on(id).collect();
        if points.is_empty() {
            return;
        }
        // A mirrored path loses each point's image with it, and stays mirrored.
        let points = self.with_mirrored_points(id, &points);
        let left = tools::remove_points(&subpaths, &points);
        // Nothing left to draw: delete the node rather than keep an empty layer.
        if left.is_empty() {
            self.points.clear();
            self.delete_selection();
            return;
        }
        let tx = tools::rewrite_path(id, world, &left, None);
        if self.session.commit(tx) {
            // Every later index has shifted; a partial set carried across would be wrong.
            self.points.clear();
        }
    }

    /// Turn a path's subpaths round — `Shift+D`, the node tool's direction verb.
    /// The subject is each run with a selected point, or every run when none is,
    /// and a selected path works outside point editing too. The point selection is
    /// remapped (`PointSet::reverse_within`), since reversing is a permutation.
    pub(crate) fn reverse_subpaths(&mut self) {
        let Some(id) = self.edited_path().or_else(|| {
            let [id] = *self.session.selection.ids() else {
                return None;
            };
            // The lock check `edited_path` carries; `is_path` is a kind predicate.
            if mastik_core::is_effectively_locked(&self.session.doc, id) {
                return None;
            }
            self.is_path(id).then_some(id)
        }) else {
            return;
        };
        let Some((world, mut subpaths)) = self.edited_subpaths(id) else {
            return;
        };
        let picked = tools::subpaths_touched(&self.subject_points(id));
        let which: Vec<usize> = match picked.is_empty() {
            true => (0..subpaths.len()).collect(),
            false => picked,
        };
        tools::reverse_subpaths(&mut subpaths, &which);
        let mut tx = tools::rewrite_path(id, world, &subpaths, self.drawn_path(id));
        // A whole one-run path's ends trade places, so its markers, caps and
        // width profile go with them and the stroke draws as it did.
        if subpaths.len() == 1
            && !tx.0.is_empty()
            && let Some(node) = self.session.doc.get(id)
            && node
                .paint()
                .strokes
                .iter()
                .any(|s| !s.ends_alike() || s.profile.is_some())
        {
            let mut strokes = node.paint().strokes.clone();
            for s in &mut strokes {
                s.value = s.value.swapped_ends();
                s.value.profile = s.value.profile.as_ref().map(|p| p.reversed());
            }
            tx.0.push(mastik_core::Operation::SetStrokes { id, strokes });
        }
        self.name_step_as(crate::menu::Item::ReverseSubpaths);
        if tx.0.is_empty() || !self.session.commit(tx) {
            return;
        }
        for s in &which {
            if let Some(sub) = subpaths.get(*s) {
                self.points
                    .reverse_within(id, *s, sub.anchors.len(), sub.closed);
            }
        }
        self.session.info(match which.len() {
            1 => "Subpath reversed",
            _ => "Path direction reversed",
        });
    }

    /// Take back the last anchor placed, and cancel the path when the first one
    /// goes — the pen's Backspace (`app::dispatch`). Undo cannot: nothing is
    /// committed until the path is finished.
    pub(crate) fn pen_backspace(&mut self) {
        let Some(pen) = self.pen.as_mut() else { return };
        pen.anchors.pop();
        pen.shaping = false;
        if pen.anchors.is_empty() {
            self.pen = None;
            self.session.info("Pen cancelled");
        }
    }

    pub(crate) fn finish_pen(&mut self, close: bool) {
        // Read while the run still names the parent its first press fixed, which
        // a Ctrl-moved first anchor does not change.
        let frame = self.mirror_frame(
            self.pen
                .as_ref()
                .and_then(|p| p.anchors.first())
                .map(|a| a.at),
        );
        let Some(pen) = self.pen.take() else { return };
        let resumed = pen.editing.is_some();
        let mut saved_plain = false;
        let (id, tx, done) = match pen.editing {
            Some(mut edit) => {
                let mut sub = crate::preview::PenSubpath {
                    anchors: pen.anchors,
                    closed: close,
                };
                // Back into the direction it was read in (`PenEdit::subpaths`).
                if edit.from_start {
                    sub.reverse();
                }
                // A minted run left too short goes, not a lone `MoveTo` (`PenEdit::minted`).
                if edit.minted && sub.anchors.len() < 2 {
                    edit.subpaths.remove(edit.active);
                } else if edit.minted {
                    // A new run inside the path mirrors as a new path does: across
                    // the path's own axes when it is mirrored (`mirror_frame`),
                    // about the frame read before the run was taken.
                    let run = self.mirror_run_in(frame, sub);
                    edit.subpaths.splice(edit.active..=edit.active, run);
                } else {
                    edit.subpaths[edit.active] = sub;
                }
                let current = self.drawn_path(edit.id);
                let tx = tools::rewrite_path(edit.id, edit.world, &edit.subpaths, current);
                (edit.id, tx, "Extended path")
            }
            None => {
                let id = self.session.ids.mint();
                let index = self.child_count(pen.parent);
                // The mirror draws the other half, joined where the run meets the axis.
                let run = self.mirror_run_in(
                    frame,
                    crate::preview::PenSubpath {
                        anchors: pen.anchors,
                        closed: close,
                    },
                );
                let mut tx = tools::create_paths(
                    id,
                    pen.parent,
                    index,
                    pen.parent_world,
                    &run,
                    tools::solid_stroke(PEN_STROKE_COLOR, PEN_STROKE_WIDTH),
                );
                // Saved mirrored, so point editing keeps it so, as the parent's own
                // axes; a frame turned off a quarter turn has none to keep it by.
                if let Some(frame) = frame {
                    let (mirror, dropped) = crate::mirror::local_mirror(&frame, pen.parent_world);
                    crate::mirror::mark_mirrored(&mut tx, mirror);
                    saved_plain = dropped;
                }
                (id, tx, "Created path")
            }
        };
        if tx.0.is_empty() {
            // A too-short new path leaves the pen armed; a resumed one ends its gesture.
            if resumed {
                self.end_pen_gesture(id);
            }
            return;
        }
        let label = if resumed { "Edit path" } else { "Add path" };
        if self.session.commit_aside(tx, label, icon::PEN_NIB) {
            self.end_pen_gesture(id);
            match saved_plain {
                true => self.session.info(crate::mirror::SAVED_PLAIN),
                false => self.session.info(done),
            }
        }
    }

    /// Where a finished pen gesture leaves you: holding `id`; the node tool stays
    /// in its edit, the standalone pen drops to Select. The point set goes either
    /// way, since the run was renumbered.
    fn end_pen_gesture(&mut self, id: NodeId) {
        self.session.selection.set_one(id);
        if self.tool == Tool::Node {
            self.points.clear();
            return;
        }
        self.choose_tool(Tool::Select);
    }

    // --- text -------------------------------------------------------------

    /// Open the editor on a text node that has **just been created** — the Text
    /// tool's committed drag, and [`Self::begin_text`]'s second half. The original
    /// is empty, or closing would commit a second undo step; the parts come off
    /// the node, so the drag's `Fixed` sizing is measured.
    fn open_text_session(&mut self, id: NodeId) {
        let Some(parts) = self
            .session
            .doc
            .get(id)
            .map(|n| n.kind())
            .and_then(TextParts::of)
        else {
            return;
        };
        self.text = Some(TextSession {
            id,
            editor: TextEdit::new("", parts),
            original: (String::new(), CharSpans::default(), ParaSpans::default()),
            created: true,
            blink: Default::default(),
        });
        self.mode = Mode::TextInsert;
        self.session.info("Type to edit · Esc to finish");
    }

    /// Create an empty **auto-width** text node and enter insert mode — the Text
    /// tool's *click*. Node creation is its own undo step (§9.3). The drag goes
    /// through `create_text` + [`Self::open_text_session`] with `Fixed` sizing.
    fn begin_text(&mut self, world: Point) {
        let (parent, parent_world) = self.draw_target(world);
        let local = parent_world.inverse() * world;
        let id = self.session.ids.mint();
        let index = self.child_count(parent);
        let parts = self.new_text_parts();
        let tx = Transaction(vec![Operation::CreateNode {
            id,
            parent,
            index,
            kind: NodeKind::Text {
                content: String::new(),
                style: Box::new(parts.style.clone()),
                spans: parts.spans.clone(),
                para_spans: parts.para_spans.clone(),
                paragraph: parts.paragraph.clone(),
                block: parts.block,
                sizing: parts.sizing,
                on_path: None,
                on_path_flip: false,
                on_path_offset: 0.0,
            },
            transform: Some(Affine::translate(local.to_vec2())),
            name: None,
        }]);
        self.session.name_step("Add text", icon::TEXT_T);
        if self.session.commit(tx) {
            self.session.selection.set_one(id);
            self.open_text_session(id);
        }
    }

    /// Turn the shape under the pointer into a rail and start typing along it —
    /// the Text tool's click on an outline. It consumes the layer, so the status
    /// line says so; one transaction, one undo step.
    fn begin_text_on_path(&mut self, path: NodeId, world: Point) {
        let parts = self.new_text_parts();
        match build::text_on_new_path(
            &self.session.doc,
            &self.session.resolved,
            &mut self.session.ids,
            path,
            &parts,
            world,
        ) {
            Ok((tx, id)) => {
                self.session.name_step("Add text", icon::TEXT_T);
                if self.session.commit(tx) {
                    self.session.selection.set_one(id);
                    self.open_text_session(id);
                    self.session
                        .info("Type along the path; the shape became the rail — Ctrl+Z to undo");
                }
            }
            Err(e) => self.session.fail(format!("Cannot set on path: {e}")),
        }
    }

    /// Place the front image of the loaded cursor, centred on `world`, fitted to
    /// the frame under the point or else the viewport.
    pub(crate) fn place_image_at(&mut self, world: Point) {
        let Some(image) = self.pending_images.first().cloned() else {
            // A video still preparing lands there, at the size a click gives it.
            if let Some(size) = self.pending_video_size() {
                let world = KRect::from_center_size(world, self.fitted_at(world, size));
                self.spot_pending_video(crate::import::Spot {
                    at: world.center(),
                    world,
                });
            }
            return;
        };
        if self.create_image_at(&image, world) {
            self.placed_one_image();
        }
    }

    /// Make a layer for each image spanning its spot, parented as a layer
    /// drawn from `spot.at` is: videos drawn while they prepared, landing in
    /// one undo step. Returns the layers made.
    pub(crate) fn place_images_in(
        &mut self,
        placed: &[(LoadedImage, crate::import::Spot)],
    ) -> Vec<NodeId> {
        // The document is advanced per picture: index, free name and
        // embedded-blob checks read the tree.
        let mut advanced = self.session.doc.clone();
        let (mut ops, mut made) = (Vec::new(), Vec::new());
        for (image, spot) in placed {
            let (parent, parent_world) = self.draw_target(spot.at);
            let id = self.session.ids.mint();
            let index = advanced.get(parent).map_or(0, |n| n.children().len());
            let entry = (!advanced.has_image(&image.id)).then(|| image.entry.clone());
            let name = image_layer_name(&advanced, parent, image.name.clone());
            let tx = tools::create_image_in_box(
                id,
                parent,
                index,
                parent_world,
                Point::new(spot.world.x0, spot.world.y0),
                Point::new(spot.world.x1, spot.world.y1),
                image.id.clone(),
                entry,
                Some(name),
            );
            if advanced.apply(&tx).is_ok() {
                ops.extend(tx.0);
                made.push(id);
            }
        }
        let step = match placed {
            [(one, _)] => place_step(one),
            _ => "Place video",
        };
        self.session.name_step(step, icon::IMAGE);
        if made.is_empty() || !self.session.commit(Transaction(ops)) {
            return Vec::new();
        }
        made
    }
}

/// The undo step that places `image`: *Place video* for a video, else *Place
/// image*.
pub(crate) fn place_step(image: &LoadedImage) -> &'static str {
    match image.entry.format.is_video() {
        true => "Place video",
        false => "Place image",
    }
}

/// The undo step that puts `image` in place of a picture: *Replace video* for
/// a video, else *Replace image*.
pub(crate) fn replace_step(image: &LoadedImage) -> &'static str {
    match image.entry.format.is_video() {
        true => "Replace video",
        false => "Replace image",
    }
}

impl MastikApp {
    /// Where the visible world is centred — what a **paste** places at.
    pub(crate) fn viewport_centre(&self) -> Point {
        self.session.camera.viewport(self.canvas_px).view.center()
    }

    /// Where a drop — or a drag still hovering — is aimed, in world units.
    ///
    /// On Windows winit's drop handler carries no position, so
    /// [`os_cursor_screen_pos`] asks the OS — first, because inside a file drag
    /// egui's own pointer is absent or stale.
    pub(crate) fn drop_point(&self, ctx: &egui::Context) -> Option<Point> {
        // `latest_pos` too: a drop's release is not an egui interaction.
        os_cursor_screen_pos(ctx)
            .or_else(|| ctx.pointer_interact_pos())
            .or_else(|| ctx.pointer_latest_pos())
            .filter(|p| self.canvas_rect.contains(*p))
            .map(|p| self.to_world(p, self.canvas_rect, ctx.pixels_per_point()))
    }

    /// The fill a drop or a paste would replace, or `None` to make a new layer.
    ///
    /// A *selected* shape under the point (§5.5a), so replacing is opt-in. `None`
    /// is the paste's arm; `drop_images_at` passes `Some(p)` or declines, else a
    /// second drop would replace the first picture. The index is the first visible
    /// image fill, else the last fill.
    pub(crate) fn image_drop_target(&self, world: Option<Point>) -> Option<(NodeId, usize)> {
        let [id] = *self.session.selection.ids() else {
            return None;
        };
        // `edited_image`'s lock guard never runs for a drop or paste.
        if mastik_core::is_effectively_locked(&self.session.doc, id) {
            return None;
        }
        if let Some(p) = world {
            let bounds = self.session.resolved.world_bounds(id)?;
            if !bounds.contains(p) {
                return None;
            }
        }
        let paint = self.session.doc.get(id)?.paint();
        let index = tools::croppable_fill(paint).or_else(|| paint.fills.len().checked_sub(1))?;
        Some((id, index))
    }

    /// The layer name a picture takes among `parent`'s children: a given name (a
    /// filename) is kept, else "Image n". Not `CreateNode { name: None }`, which
    /// would say "Rectangle n" since an image is a fill on a Rect (§5.5a).
    fn image_layer_name(&self, parent: NodeId, given: Option<String>) -> String {
        image_layer_name(&self.session.doc, parent, given)
    }

    /// Make a layer for `image` at `world`. Returns whether it landed. Takes the
    /// image, not `pending_images`, so a drop never touches the Image tool's queue
    /// (that stays with [`Self::place_image_at`]).
    pub(crate) fn create_image_at(&mut self, image: &LoadedImage, world: Point) -> bool {
        let (tx, node) = self.image_tx(None, image, world, None);
        if !self.session.has_step_name() {
            self.session.name_step(place_step(image), icon::IMAGE);
        }
        if !self.session.commit(tx) {
            return false;
        }
        self.session.selection.set_one(node);
        true
    }

    /// The transaction half of [`Self::create_image_at`]: one picture's
    /// `CreateNode`, and its id. Split out so a multi-file drop is one undo step
    /// (`commit_run` cannot merge `CreateNode`s). `over` is the document to read
    /// structure from: a batch passes one advanced by the placements built so far.
    /// `into` names the parent a drop chose; `None` takes the frame under `world`.
    pub(crate) fn image_tx(
        &mut self,
        over: Option<&Document>,
        image: &LoadedImage,
        world: Point,
        into: Option<NodeId>,
    ) -> (Transaction, NodeId) {
        let (id, entry, intrinsic, name) = (
            image.id.clone(),
            image.entry.clone(),
            image.intrinsic,
            image.name.clone(),
        );
        let (parent, parent_world) = self.parent_or_target(into, world);
        let frame = self.placing_frame(parent);
        let over = over.unwrap_or(&self.session.doc);
        let index = over.get(parent).map_or(0, |n| n.children().len());
        let name = image_layer_name(over, parent, name);
        let known = over.has_image(&id);
        let node = self.session.ids.mint();
        let tx = tools::create_image(
            node,
            parent,
            index,
            parent_world,
            world,
            frame,
            id.clone(),
            (!known).then_some(entry),
            intrinsic,
            Some(name),
        );
        (tx, node)
    }

    /// The box a picture placed under `parent` is fitted into: the frame's
    /// size, or the view's on the page.
    fn placing_frame(&self, parent: NodeId) -> mastik_core::kurbo::Size {
        match self.session.resolved.used_kind(&self.session.doc, parent) {
            Some(NodeKind::Artboard { size, .. }) => *size,
            _ => {
                let view = self.session.camera.viewport(self.canvas_px).view;
                mastik_core::kurbo::Size::new(view.width(), view.height())
            }
        }
    }

    /// The size a picture of `pixels` placed at `world` lands at, as
    /// [`Self::image_tx`] fits it.
    pub(crate) fn fitted_at(&self, world: Point, pixels: (u32, u32)) -> mastik_core::kurbo::Size {
        let intrinsic = mastik_core::kurbo::Size::new(f64::from(pixels.0), f64::from(pixels.1));
        let frame = self.placing_frame(self.draw_target(world).0);
        mastik_core::edit::fitted_image_size(intrinsic, frame)
    }

    /// Make a text layer holding the clipboard's text and select it (not open it
    /// for editing) — `Ctrl+V` when the app's own clipboard has nothing. Returns
    /// whether there was any text, so [`MastikApp::paste`] can treat this as its
    /// last arm. Placement is [`Self::paste_placement`]'s.
    pub(crate) fn paste_text_as_layer(&mut self, at: Option<Point>) -> bool {
        let Some(text) = crate::app::system_clipboard_text() else {
            return false;
        };
        self.paste_text(&text, at)
    }

    /// [`Self::paste_text_as_layer`] with the text in hand: also where pasted markup
    /// that would not read as SVG lands (`crate::import`).
    pub(crate) fn paste_text(&mut self, text: &str, at: Option<Point>) -> bool {
        let (centre, parent, parent_world) = self.paste_placement(at);
        // Wrapped to the frame's used width, or the view's.
        let available = match self.session.resolved.used_kind(&self.session.doc, parent) {
            Some(NodeKind::Artboard { size, .. }) => size.width,
            _ => self.session.camera.viewport(self.canvas_px).view.width(),
        };
        let (kind, size, offset) =
            tools::text_layer_kind(text, self.new_text_parts(), Some(available));
        let local = centred_paste_origin(parent_world.inverse() * centre, size, offset);
        let id = self.session.ids.mint();
        let index = self.child_count(parent);
        let tx = Transaction(vec![Operation::CreateNode {
            id,
            parent,
            index,
            kind,
            transform: Some(Affine::translate(local)),
            name: None,
        }]);
        if !self.session.commit(tx) {
            return false;
        }
        self.session.selection.set_one(id);
        self.session.info("Pasted text");
        true
    }

    /// Paste SVG markup as layers, the arm between the app's clipboard and the text
    /// fallback: taken once the markup sniffs as SVG, then read off the frame
    /// (`crate::import`). Markup that will not parse lands as the text layer the
    /// fallback would have made, except one nested too deeply, refused out loud
    /// rather than pasted as a huge text layer.
    pub(crate) fn paste_svg(&mut self, at: Option<Point>) -> bool {
        let Some(text) = crate::app::system_clipboard_text() else {
            return false;
        };
        if !mastik_core::svg_in::looks_like_svg(&text) {
            return false;
        }
        let ctx = self.egui_ctx.clone();
        self.start_paste_svg(&ctx, text, at);
        true
    }

    /// Hand pictures an import decoded to the decode cache.
    pub(crate) fn adopt_decoded(&mut self, images: Decoded) {
        for (id, data, motion) in images.0 {
            match motion {
                Some(m) => self.canvas.images_mut().adopt_motion(&id, m),
                None => self.canvas.images_mut().adopt(&id, data),
            }
        }
    }

    /// Commit layers [`crate::import::vector::read_svg`] built as one undo step, under `into` or else the
    /// parent [`Self::paste_placement`] picks for `at`, centred where it puts it,
    /// and select them. Placed by laying the import out alone, on a scratch page that
    /// stands in for the parent, and correcting the root's transform by its bounds'
    /// centre. The status is the caller's to write.
    pub(crate) fn place_svg(
        &mut self,
        mut out: mastik_core::svg_in::Import,
        at: Option<Point>,
        into: Option<NodeId>,
    ) -> SvgImport {
        let (centre, mut parent, mut parent_world) = self.paste_placement(at);
        if into.is_some() {
            (parent, parent_world) = self.parent_or_target(into, centre);
        }
        let index = self.child_count(parent);

        // The import alone, not a copy of the whole document: its box in the
        // parent's space is the same, and a large document is not cloned per file.
        let mut probe = mastik_core::Document::new(mastik_core::IdSource::new(1).mint());
        let page = probe.first_page();
        let mut alone = out.tx.clone();
        if let Some(Operation::CreateNode {
            parent: under,
            index: at_index,
            ..
        }) = root_op(&mut alone, out.root)
        {
            (*under, *at_index) = (page, 0);
        }
        if probe.apply(&alone).is_err() {
            return SvgImport::Unreadable;
        }
        if let Some(Operation::CreateNode {
            parent: under,
            index: at_index,
            ..
        }) = root_op(&mut out.tx, out.root)
        {
            (*under, *at_index) = (parent, index);
        }
        if let Some(bounds) = mastik_core::Resolved::rebuild(&probe).world_bounds(out.root) {
            let inv = parent_world.inverse();
            let delta = (inv * centre) - bounds.center();
            if let Some(Operation::CreateNode { transform, .. }) = root_op(&mut out.tx, out.root) {
                *transform = Some(Affine::translate(delta) * transform.unwrap_or(Affine::IDENTITY));
            }
        }

        if !self.session.has_step_name() {
            self.session.name_step("Import SVG", icon::IMPORT);
        }
        if !self.session.commit(out.tx) {
            return SvgImport::Unreadable;
        }
        self.session.selection.set_one(out.root);
        let n = out.shapes;
        let plural = if n == 1 { "layer" } else { "layers" };
        // Skipped is missing; approximated is there and slightly wrong.
        out.skipped.sort();
        out.approximated.sort();
        let mut msg = format!("{n} {plural}");
        if !out.skipped.is_empty() {
            msg.push_str(&format!(", skipped {}", out.skipped.join(", ")));
        }
        if !out.approximated.is_empty() {
            msg.push_str(&format!(", approximated {}", out.approximated.join(", ")));
        }
        SvgImport::Placed(msg)
    }

    /// Commit the frames [`crate::import::vector::read_pdf`] built as one undo step, on the page in a row
    /// centred where a paste would land, and select them.
    pub(crate) fn place_pdf(&mut self, read: PdfRead, at: Option<Point>) -> SvgImport {
        let PdfRead {
            mut ops,
            frames,
            size,
            left_out,
            shapes,
            mut skipped,
            mut approximated,
        } = read;
        if !self.session.has_step_name() {
            self.session.name_step("Import PDF", icon::IMPORT);
        }
        let (centre, _, _) = self.paste_placement(at);
        let corner = Vec2::new(centre.x - size.width / 2.0, centre.y - size.height / 2.0);
        let parent = self.session.page;
        let first = self.child_count(parent);
        for op in &mut ops {
            if let Operation::CreateNode {
                id,
                parent: under,
                index,
                transform,
                ..
            } = op
                && let Some(i) = frames.iter().position(|f| f == id)
            {
                (*under, *index) = (parent, first + i);
                *transform =
                    Some(Affine::translate(corner) * transform.unwrap_or(Affine::IDENTITY));
            }
        }
        if !self.session.commit(Transaction(ops)) {
            return SvgImport::Unreadable;
        }
        let pages = frames.len();
        self.session.selection.set(frames);
        for list in [&mut skipped, &mut approximated] {
            list.sort();
            list.dedup();
        }
        let plural = if shapes == 1 { "layer" } else { "layers" };
        let mut msg = match pages {
            1 => format!("{shapes} {plural}"),
            n => format!("{shapes} {plural} on {n} pages"),
        };
        if left_out > 0 {
            msg.push_str(&format!(", the first {pages} of {}", pages + left_out));
        }
        if !skipped.is_empty() {
            msg.push_str(&format!(", skipped {}", skipped.join(", ")));
        }
        if !approximated.is_empty() {
            msg.push_str(&format!(", approximated {}", approximated.join(", ")));
        }
        SvgImport::Placed(msg)
    }

    /// The frame a paste is aimed at — the enclosing frame of the first selected
    /// node, so a frame and anything inside it agree — or `None` for a selection
    /// on the bare canvas or none.
    fn paste_frame(&self) -> Option<NodeId> {
        let id = *self.session.selection.ids().first()?;
        enclosing_artboard(&self.session.doc, id)
    }

    /// Where a text or SVG paste lands and whose child it is:
    /// `(centre, parent, parent_world)`: the pointer `at` where there is one; else
    /// the centre of [the selected frame](Self::paste_frame), parented to that
    /// frame rather than `draw_target`'s (possibly nested) answer; else the middle
    /// of the view. `app::paste_image` has no selected-frame arm.
    fn paste_placement(&self, at: Option<Point>) -> (Point, NodeId, Affine) {
        let frame = self.paste_frame();
        let centre = match (
            at,
            frame.and_then(|id| self.session.preview_world_bounds(id)),
        ) {
            (Some(p), _) => p,
            (None, Some(bounds)) => bounds.center(),
            (None, None) => self.viewport_centre(),
        };
        let (parent, parent_world) = match frame.filter(|_| at.is_none()) {
            Some(id) => (
                id,
                self.session
                    .preview_world_transform(id)
                    .unwrap_or(Affine::IDENTITY),
            ),
            None => self.draw_target(centre),
        };
        (centre, parent, parent_world)
    }

    /// One image of the loaded cursor is spent; **the tool disarms itself when the
    /// last one is** (§5.5a, §9.4).
    fn placed_one_image(&mut self) {
        if !self.pending_images.is_empty() {
            self.pending_images.remove(0);
        }
        match self.pending_images.len() {
            0 => {
                self.choose_tool(Tool::Select);
                self.session.info("Placed image");
            }
            1 => self.session.info("1 image left to place"),
            n => self.session.info(format!("{n} images left to place")),
        }
    }

    /// Enter insert mode for an existing text node, placing the caret at the
    /// clicked point, or selecting the whole string when there was no click
    /// (`Enter` means "retype this").
    pub(crate) fn begin_edit_text(&mut self, id: Option<NodeId>, world: Option<Point>) {
        let Some(id) = id else {
            self.session.selection.clear();
            return;
        };
        // A lock refuses, its group's included; the menu row and `Enter` both arrive here.
        if mastik_core::is_effectively_locked(&self.session.doc, id) {
            self.session
                .info("This layer is locked — unlock it to edit the text");
            return;
        }
        let doc = &self.session.doc;
        let text = mastik_core::variant::PropKind::Text;
        if let Some(why) = crate::panels::variants::filled_layer(doc, id, text) {
            self.session.selection.set_one(id);
            self.session.info(why);
            return;
        }
        // The text as drawn, bound values resolved (`keep_text_bindings`).
        let Some(kind) = self.session.doc.resolved_kind(id) else {
            return;
        };
        let kind = &*kind;
        let Some(parts) = TextParts::of(kind) else {
            return;
        };
        let Some(content) = TextRef::of(kind).map(|r| r.content.to_owned()) else {
            return;
        };
        let original = (
            content.clone(),
            parts.spans.clone(),
            parts.para_spans.clone(),
        );
        let defaults = self.span_defaults(id, &parts);
        let mut editor = TextEdit::new(content, parts);
        if let Some((style, paragraph)) = defaults {
            editor.keep_spans_against(style, paragraph);
        }
        match world.and_then(|w| self.text_local(id, w)) {
            Some(local) => editor.click(local),
            None => editor.select_all(),
        }
        self.session.selection.set_one(id);
        self.text = Some(TextSession {
            id,
            editor,
            original,
            created: false,
            blink: Default::default(),
        });
        self.mode = Mode::TextInsert;
        // The text takes the keys the bar held: a double-click under the open bar
        // hands the keyboard to the canvas, so the bar closes.
        if self.command_bar.take().is_some() {
            self.end_bar_session();
        }
        self.session.info("Editing text · Esc to finish");
    }

    /// What `id`'s span lists are kept against while it is edited, when a binding
    /// makes that differ from the drawn `parts` (`variable::span_defaults`).
    fn span_defaults(
        &self,
        id: NodeId,
        parts: &TextParts,
    ) -> Option<(mastik_core::TextStyle, mastik_core::ParagraphStyle)> {
        let vars = self.session.doc.get(id)?.text_vars();
        vars.iter()
            .any(Option::is_some)
            .then(|| mastik_core::variable::span_defaults(vars, &parts.style, &parts.paragraph))
    }

    /// Map a world point into a text node's local space.
    fn text_local(&self, id: NodeId, world: Point) -> Option<Point> {
        Some(self.session.preview_world_transform(id)?.inverse() * world)
    }

    /// The text layer under `world`, for the Text tool's click and hover outline.
    /// `pick_leaf` filtered to text: a text node behind a rectangle is covered.
    fn text_layer_at(&self, world: Point) -> Option<NodeId> {
        let id = self.pick_leaf(world)?;
        matches!(
            self.session.display_node(id).map(|n| n.kind()),
            Some(NodeKind::Text { .. })
        )
        .then_some(id)
    }

    /// The layer whose **outline** is under `world`, for the Text tool's *type
    /// along this path* affordance and *Blend shapes*' path pick. Unlike
    /// [`Self::pick_leaf`] it measures distance to the outline, so an unfilled
    /// circle counts; nearest wins. Which
    /// kinds qualify is `mastik_core::query::outline_at`'s rule; the tolerance is
    /// `PEN_PICK_PX`.
    pub(crate) fn rail_at(&self, world: Point) -> Option<NodeId> {
        mastik_core::query::outline_at(
            &self.session.resolved,
            &self.session.doc,
            self.session.page,
            world,
            f64::from(PEN_PICK_PX) / self.points_per_world(),
        )
    }

    /// Whether `screen` is inside the box of the text node being edited — the
    /// I-beam's question and `text_mode_input`'s test for whether a click ends the
    /// session. Against the local box, so a rotated layer answers for its own rectangle.
    fn over_edited_text(&self, screen: egui::Pos2, rect: egui::Rect, ppp: f32) -> bool {
        let Some(id) = self.text.as_ref().map(|s| s.id) else {
            return false;
        };
        let world = self.to_world(screen, rect, ppp);
        let Some(local) = self.text_local(id, world) else {
            return false;
        };
        self.session
            .preview_local_box(id)
            .is_some_and(|b| b.contains(local))
    }

    /// Whether this is a right-button drag that pans, under Settings' *Right-click
    /// to pan*. A right-click that does not move is no drag, so it still opens the
    /// context menu; a right press during another gesture cancels that gesture and
    /// sits out to its release (`gesture_cancelled`, asked here as well because a
    /// text session's input does not), so it never pans.
    pub(crate) fn right_pan(&self, resp: &egui::Response) -> bool {
        self.prefs.canvas.right_pan
            && !self.gesture_cancelled
            && resp.dragged_by(egui::PointerButton::Secondary)
    }

    /// Move the camera by a pan drag's delta, shared by `update_drag` and
    /// [`Self::text_mode_input`].
    pub(crate) fn pan_by_drag(&mut self, ui: &egui::Ui, resp: &egui::Response) {
        let ppp = ui.ctx().pixels_per_point();
        let d = resp.drag_delta();
        self.session
            .camera
            .pan_pixels(Vec2::new((d.x * ppp) as f64, (d.y * ppp) as f64));
    }

    fn text_mode_input(
        &mut self,
        ui: &mut egui::Ui,
        resp: &egui::Response,
        rect: egui::Rect,
        ppp: f32,
    ) {
        let Some(id) = self.text.as_ref().map(|s| s.id) else {
            self.mode = Mode::Normal;
            return;
        };

        // A click inside the node moves the caret; outside, the session ends.
        if resp.clicked()
            && let Some(p) = resp.interact_pointer_pos()
        {
            let world = self.to_world(p, rect, ppp);
            if !self.over_edited_text(p, rect, ppp) {
                self.finish_text_edit();
                return;
            }
            if let Some(local) = self.text_local(id, world)
                && let Some(s) = self.text.as_mut()
            {
                if crate::ui::double_clicked(ui, resp) {
                    s.editor.select_word_at(local);
                } else {
                    s.editor.click(local);
                }
            }
        }

        // The middle button pans and only the primary selects; not Space, a character here.
        if resp.drag_started_by(egui::PointerButton::Middle) || self.right_pan(resp) {
            self.drag = Drag::Pan;
        } else if resp.drag_started_by(egui::PointerButton::Primary)
            && let Some(p) = resp.interact_pointer_pos()
        {
            let world = self.to_world(p, rect, ppp);
            if let Some(local) = self.text_local(id, world)
                && let Some(s) = self.text.as_mut()
            {
                s.editor.click(local);
            }
            self.drag = Drag::TextSelect;
        }
        if resp.dragged() {
            match self.drag {
                Drag::Pan => self.pan_by_drag(ui, resp),
                Drag::TextSelect => {
                    if let Some(p) = resp.interact_pointer_pos() {
                        let world = self.to_world(p, rect, ppp);
                        if let Some(local) = self.text_local(id, world)
                            && let Some(s) = self.text.as_mut()
                        {
                            s.editor.drag_to(local);
                        }
                    }
                }
                _ => {}
            }
        }
        if resp.drag_stopped() {
            self.drag = Drag::None;
        }

        // Nothing typed into a panel or under a modal reaches the text.
        // `egui_wants_keyboard_input` over-approximates (any focus), as
        // `input::resolve` does; a modal holds the keyboard even when a click on
        // its body has taken the focus away.
        let events = if ui.ctx().egui_wants_keyboard_input() || self.modal_is_up() {
            Vec::new()
        } else {
            ui.input(|i| i.events.clone())
        };
        // Clipboard events carry no modifiers, so the frame's are read: `!alt`
        // because `AltGr+C` arrives as `Event::Copy` (`docs/shortcuts.md` §L2),
        // `!shift` because `Ctrl+Shift+C` (centre paragraph) does too.
        let (alt, shift) = ui.input(|i| (i.modifiers.alt, i.modifiers.shift));
        let mut changed = false;
        let mut finish = false;
        // A cut or copy's text and toast; the clipboard write is deferred past the
        // loop, the removal is not.
        let mut copied: Option<(String, &'static str)> = None;
        for ev in events {
            let Some(s) = self.text.as_mut() else { break };
            match ev {
                egui::Event::Text(t) => {
                    s.editor.insert(&t);
                    changed = true;
                }
                egui::Event::Paste(t) if !alt => {
                    s.editor.insert(&t);
                    changed = true;
                }
                egui::Event::Copy if !alt && !shift => {
                    copied = non_empty(s.editor.selected_text()).map(|t| (t, "Copied text"))
                }
                egui::Event::Cut if !alt && !shift => {
                    if let Some(text) = s.editor.cut() {
                        copied = Some((text, "Cut"));
                        changed = true;
                    }
                }
                egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => {
                    let by_word = modifiers.ctrl || modifiers.mac_cmd;
                    match key {
                        egui::Key::Escape => finish = true,
                        egui::Key::Enter => {
                            s.editor.insert("\n");
                            changed = true;
                        }
                        egui::Key::Backspace => {
                            if by_word {
                                s.editor.delete_word_back();
                            } else {
                                s.editor.backspace();
                            }
                            changed = true;
                        }
                        egui::Key::Delete => {
                            s.editor.delete_forward();
                            changed = true;
                        }
                        // All four yield to `Alt` — see [`arrow_moves_caret`].
                        egui::Key::ArrowLeft if arrow_moves_caret(modifiers) => {
                            s.editor.move_left(modifiers.shift, by_word);
                        }
                        egui::Key::ArrowRight if arrow_moves_caret(modifiers) => {
                            s.editor.move_right(modifiers.shift, by_word);
                        }
                        egui::Key::ArrowUp if arrow_moves_caret(modifiers) => {
                            s.editor.move_up(modifiers.shift);
                        }
                        egui::Key::ArrowDown if arrow_moves_caret(modifiers) => {
                            s.editor.move_down(modifiers.shift);
                        }
                        egui::Key::Home => s.editor.move_line_start(modifiers.shift),
                        egui::Key::End => s.editor.move_line_end(modifiers.shift),
                        egui::Key::A if modifiers.command => s.editor.select_all(),
                        // `Tab`/`Shift`+`Tab` nest and un-nest list items, claimed even
                        // when nothing moves: `took_tab` in the app's `ui` hands focus
                        // back so egui's focus ring cannot deafen the session.
                        egui::Key::Tab if !modifiers.command && !modifiers.alt => {
                            let delta = if modifiers.shift { -1 } else { 1 };
                            changed |= s.editor.step_list_level(delta);
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }

        if let Some((text, said)) = copied {
            self.put_text_on_clipboard(ui.ctx(), text, said);
        }
        if finish {
            self.finish_text_edit();
            return;
        }
        if changed {
            self.preview_session();
        }
        ui.ctx().request_repaint();
    }

    /// Copy the text session's selection — the menu's *Copy* row (§6.4).
    pub(crate) fn copy_text_selection(&mut self, ctx: &egui::Context) {
        let Some(text) = self
            .text
            .as_ref()
            .and_then(|s| non_empty(s.editor.selected_text()))
        else {
            return;
        };
        self.put_text_on_clipboard(ctx, text, "Copied text");
    }

    /// Cut the text session's selection — the menu's *Cut* row (§6.4).
    pub(crate) fn cut_text_selection(&mut self, ctx: &egui::Context) {
        let Some(text) = self.text.as_mut().and_then(|s| s.editor.cut()) else {
            return;
        };
        self.put_text_on_clipboard(ctx, text, "Cut");
        self.preview_session();
    }

    /// Insert the system clipboard's text at the caret — the menu's *Paste* row
    /// (§6.4). Reads the clipboard directly, since a menu row gets no
    /// `Event::Paste`.
    pub(crate) fn paste_text_selection(&mut self) {
        let Some(text) = crate::app::system_clipboard_text() else {
            return;
        };
        let Some(s) = self.text.as_mut() else { return };
        s.editor.insert(&text);
        self.preview_session();
    }

    /// Select the whole buffer — the menu's *Select all* row (§6.4).
    pub(crate) fn select_all_text(&mut self) {
        if let Some(s) = self.text.as_mut() {
            s.editor.select_all();
        }
    }

    /// The misspelled word at world point `p` in the text session, with its
    /// suggestions — what the text menu opens with. `None` with spelling off.
    pub(crate) fn misspelling_at(&self, p: Point) -> Option<crate::spell::Misspelling> {
        if !self.prefs.spell_check {
            return None;
        }
        let s = self.text.as_ref()?;
        let world = self.session.preview_world_transform(s.id)?;
        let at = s.editor.index_at(world.inverse() * p);
        self.spell
            .misspelling_at(s.editor.content(), &s.editor.locale_runs(), at)
    }

    /// A spelling row of the text menu (§6.4): put suggestion `n` in place of the
    /// word `m` names, or add that word to the user's dictionary.
    pub(crate) fn spelling_row(&mut self, item: crate::menu::Item, m: crate::spell::Misspelling) {
        match item {
            crate::menu::Item::Suggestion(n) => {
                let Some(with) = m.suggestions.get(usize::from(n)) else {
                    return;
                };
                let Some(s) = self.text.as_mut() else { return };
                if s.editor.content().get(m.range.clone()) != Some(m.word.as_str()) {
                    return;
                }
                s.editor.select_range(m.range);
                s.editor.insert(with);
                self.preview_session();
            }
            crate::menu::Item::AddToDictionary => {
                self.spell.add(m.tag, &m.word);
                self.session
                    .info(format!("Added “{}” to the dictionary", m.word));
            }
            _ => {}
        }
    }

    /// Put copied or cut text on the **system** clipboard, and drop both in-app
    /// payloads, or a later `Ctrl+V` would paste layers the OS clipboard no
    /// longer describes.
    fn put_text_on_clipboard(&mut self, ctx: &egui::Context, text: String, said: &str) {
        ctx.copy_text(text);
        self.clipboard = None;
        self.guide_clipboard = None;
        self.session.info(said);
    }

    /// Close the editing session: one `SetText` for the whole session (§9.3),
    /// or remove the node if it was created and left empty.
    pub(crate) fn finish_text_edit(&mut self) {
        let Some(session) = self.text.take() else {
            return;
        };
        self.mode = Mode::Normal;
        self.session.clear_preview();

        if session.editor.content().is_empty() && session.created {
            // `created`, not an empty `original`: a pre-existing node can be empty.
            self.session.commit_aside(
                Transaction(vec![Operation::DeleteNode { id: session.id }]),
                "Delete",
                icon::TRASH,
            );
            self.session.selection.clear();
            self.session.info("Removed empty text");
            return;
        }
        // Only on success, so a refused commit keeps its own message.
        if session.changed()
            && self.session.commit_aside(
                Transaction(vec![Operation::SetText {
                    id: session.id,
                    content: session.editor.content().to_string(),
                    spans: session.editor.spans().clone(),
                    para_spans: session.editor.para_spans().clone(),
                }]),
                "Edit text",
                icon::TEXT_T,
            )
        {
            self.session.info("Text updated");
        }
    }

    /// Re-open the live editor against a changed style, so restyling from the
    /// inspector mid-session does not strand the caret. The editor's own spans win
    /// (they may hold uncommitted styling); for a write that clears spans use
    /// [`Self::text_session_restyled_after`].
    pub(crate) fn text_session_restyled(&mut self) {
        self.restyle_session(None, None);
    }

    /// [`Self::text_session_restyled`] for a commit that carries span lists. Per
    /// scope, a `SetTextSpans` in the transaction installs that op's list (keyed
    /// to the editor's bytes); a scope it does not mention keeps the editor's.
    pub(crate) fn text_session_restyled_after(&mut self, tx: &Transaction) {
        let Some(id) = self.text.as_ref().map(|s| s.id) else {
            return;
        };
        let (spans, para_spans) = stated_spans(tx, id);
        self.restyle_session(spans, para_spans);
        // The commit cleared the gesture preview; safe only after a commit.
        self.preview_session();
    }

    /// [`Self::text_session_restyled`] with the two span lists **given** — how a
    /// cancelled field scrub gets its old values back, since a scrub over a
    /// session writes into the editor, not a preview (§9.3).
    pub(crate) fn restyle_session_with(&mut self, spans: CharSpans, para_spans: ParaSpans) {
        self.restyle_session(Some(spans), Some(para_spans));
        self.preview_session();
    }

    /// Re-open the live editor against the document's style, each span list from
    /// the argument where given, else from the editor: the body behind the three
    /// entry points above. The canvas refresh is the caller's: `valve_paragraph`
    /// reaches this mid-drag, where re-previewing would overwrite the preview.
    fn restyle_session(&mut self, spans: Option<CharSpans>, para_spans: Option<ParaSpans>) {
        let Some(id) = self.text.as_ref().map(|s| s.id) else {
            return;
        };
        // As drawn, bound values resolved, as `begin_edit_text` opened it.
        let Some(kind) = self.session.doc.resolved_kind(id) else {
            return;
        };
        let kind = &*kind;
        let Some(parts) = TextParts::of(kind) else {
            return;
        };
        let stored = match kind {
            NodeKind::Text {
                content,
                spans,
                para_spans,
                ..
            } => (content.clone(), spans.clone(), para_spans.clone()),
            _ => return,
        };
        let defaults = self.span_defaults(id, &parts);
        if let Some(s) = self.text.as_mut() {
            let spans = spans.unwrap_or_else(|| s.editor.spans().clone());
            let para_spans = para_spans.unwrap_or_else(|| s.editor.para_spans().clone());
            s.editor.restyle(TextParts {
                spans,
                para_spans,
                ..parts
            });
            if let Some((style, paragraph)) = defaults {
                s.editor.keep_spans_against(style, paragraph);
            }
            // The base moves with the document's content, not the editor's (which
            // may hold uncommitted text), or `changed()` answers yes after any
            // outside write.
            s.original = stored;
        }
    }

    /// Put the live session's own state on the canvas — the `SetText` every
    /// session-scoped write ends with.
    pub(crate) fn preview_session(&mut self) {
        let Some(s) = self.text.as_ref() else {
            return;
        };
        let tx = Transaction(vec![Operation::SetText {
            id: s.id,
            content: s.editor.content().to_string(),
            spans: s.editor.spans().clone(),
            para_spans: s.editor.para_spans().clone(),
        }]);
        // The session's own layout: no second shaping per keystroke.
        let shaped = Some((s.id, s.editor.text_layout()));
        self.session.set_session_preview(&tx, shaped);
    }

    // --- overlays ---------------------------------------------------------

    /// Whether the **selection's** chrome is suppressed this frame — outline,
    /// handles, size badge, pivot marker and key layer's trace: a path, image or
    /// pen gesture edited in place ([`Self::editing_in_place`]), or a value being
    /// edited in the inspector (`ChromeHold`). Never hides the pen's own overlay.
    /// [`Self::draw_grid_tracks`] asks the two halves separately.
    pub(crate) fn chrome_hidden(&self) -> bool {
        self.editing_in_place() || self.chrome_hold.holding()
    }

    /// Whether the canvas marks the visual centres: the toggle is on, and nothing is
    /// moving the selection. A drag or a field's scrub previews new geometry the
    /// marks, weighed on the committed document, would lag behind.
    pub(crate) fn visual_marks_shown(&self) -> bool {
        self.align_visual
            && self.mode == Mode::Normal
            && self.drag.is_none()
            && !self.session.has_gesture_preview()
    }

    /// The visual centres of the layers the Align card's centre buttons would move
    /// by weight: the outermost selected, less the key layer, whose centre is the
    /// target. Weighed again only when the document, the selection or its key
    /// changes, and not at all past [`VISUAL_MARKS_MAX`] layers to weigh.
    pub(crate) fn visual_centre_marks(&mut self) -> Vec<Point> {
        let rev = self.session.revision();
        let ids = self.session.selection.ids().to_vec();
        let key = self.session.selection.key();
        if let Some(m) = &self.visual_marks
            && m.rev == rev
            && m.ids == ids
            && m.key == key
        {
            return m.marks.clone();
        }
        let (doc, res) = (&self.session.doc, &self.session.resolved);
        let members = mastik_core::build::outermost(doc, &ids);
        let target = key.filter(|_| members.len() > 1);
        let marks: Vec<Point> = match visual_marks_weight(doc, res, &members) > VISUAL_MARKS_MAX {
            true => Vec::new(),
            false => members
                .iter()
                .filter(|id| Some(**id) != target)
                .filter_map(|id| mastik_core::centroid::visual_centre(doc, res, *id))
                .map(|c| c.at())
                .collect(),
        };
        self.visual_marks = Some(VisualMarks {
            rev,
            ids,
            key,
            marks: marks.clone(),
        });
        marks
    }

    /// The first two of [`Self::chrome_hidden`]'s reasons: a path, an image or a
    /// gradient being edited on the canvas, the pen's included, or a warp's
    /// envelope open over the selection.
    pub(crate) fn editing_in_place(&self) -> bool {
        self.pen.is_some()
            || self.edited_path().is_some()
            || self.edited_image().is_some()
            || self.gradient_handles_up()
            || self.warp.is_some()
    }

    /// Outline whatever the pointer is over but has not selected: the exact shape,
    /// so it says what a click will pick; a frame or a group by its box.
    fn draw_hover_outline(
        &self,
        ui: &egui::Ui,
        painter: &egui::Painter,
        rect: egui::Rect,
        ppp: f32,
        resp: &egui::Response,
    ) {
        // Waiting for a path or a brush, only what the click would take rings
        // (`draw_blend_spine`, `draw_brush_path`).
        if !self.hover_chrome_live()
            || self.blend_picking()
            || self.brush_picking()
            || self.pattern_picking()
        {
            return;
        }
        if self.tool == Tool::Text {
            let Some(p) = resp.hover_pos() else { return };
            let Some(id) = self.text_layer_at(self.to_world(p, rect, ppp)) else {
                return;
            };
            let stroke = egui::Stroke::new(HOVER_RING_PX, color::SELECT);
            self.stroke_outlines(painter, id, rect, ppp, stroke, self.outline_view(stroke));
            return;
        }
        // A layer wearing link dots stays ringed while the pointer is on a dot
        // outside it.
        let Some(target) = self
            .link_hover()
            .or_else(|| self.hover_target(ui, rect, ppp, resp))
        else {
            return;
        };

        // 3px, readable over any artwork; a component's in its own hue.
        let stroke = egui::Stroke::new(HOVER_RING_PX, chrome_hue(&self.session.doc, target));
        self.stroke_outlines(
            painter,
            target,
            rect,
            ppp,
            stroke,
            self.outline_view(stroke),
        );
    }

    /// The path the open *Blend shapes* card follows, dashed in the accent, and
    /// while it waits for one, the path under the pointer it would take, ringed
    /// in the accent as the hover outline rings a layer.
    fn draw_blend_spine(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        ppp: f32,
        resp: &egui::Response,
    ) {
        if let Some(id) = self.blend.shown_spine()
            && let Some(path) = self.session.resolved.local_path(&self.session.doc, id)
            && let Some(world) = self.session.preview_world_transform(id)
        {
            let stroke = egui::Stroke::new(1.5, color::SELECT);
            for sub in self.flatten_to_screen(&(world * path), rect, ppp) {
                painter.extend(sub.dashed(stroke, 6.0, 4.0));
            }
        }
        if self.blend_picking()
            && let Some(p) = resp.hover_pos()
            && let Some(id) = self.blend_spine_at(self.to_world(p, rect, ppp))
        {
            let stroke = egui::Stroke::new(HOVER_RING_PX, color::SELECT);
            self.stroke_outlines(painter, id, rect, ppp, stroke, self.outline_view(stroke));
        }
    }

    /// Onion skin's copies for this frame and their stamp, in Motion mode
    /// while it is on (`motion::onion_ghosts`); none, under stamp 0, otherwise.
    /// Built again only when the document, the scope, the playhead or the
    /// selection moved.
    pub(crate) fn onion_now(&mut self) -> (u64, std::sync::Arc<[mastik_render::Ghost]>) {
        let motion = &self.session.motion;
        let Some(at) = motion.at().filter(|_| motion.onion) else {
            self.onion = None;
            return (0, std::sync::Arc::from([]));
        };
        let onion = crate::motion::Onion::of(
            self.onion.take(),
            &self.session.doc,
            &self.session.resolved,
            self.session.revision(),
            at,
            self.session.selection.ids(),
        );
        let out = (onion.stamp, onion.ghosts.clone());
        self.onion = Some(onion);
        out
    }

    /// In Motion mode on a timeline that follows the scroll, the view at the
    /// playhead's offset, dashed in the playhead's accent on the scroller with
    /// its offset on a pill: the canvas never scrolls the frame itself.
    fn draw_scroll_view(&self, painter: &egui::Painter, rect: egui::Rect, ppp: f32) {
        let Some((scope, at)) = self.session.motion.at() else {
            return;
        };
        let doc = &self.session.doc;
        let Some((scroller, view)) = crate::motion::scroll_view(doc, scope, f64::from(at)) else {
            return;
        };
        let Some(world) = self.session.preview_world_transform(scroller) else {
            return;
        };
        let stroke = egui::Stroke::new(1.5, color::accent());
        let path = world * mastik_core::kurbo::Shape::to_path(&view, 0.1);
        for sub in self.flatten_to_screen(&path, rect, ppp) {
            painter.extend(sub.dashed(stroke, 6.0, 4.0));
        }
        let offset = match view.y0 {
            0.0 => view.x0,
            y => y,
        };
        let corner = self.to_screen(
            world * mastik_core::kurbo::Point::new(view.x1, view.y0),
            rect,
            ppp,
        );
        crate::ui::canvas_pill(
            painter,
            corner + egui::vec2(-4.0, 4.0),
            egui::Align2::RIGHT_TOP,
            &format!("View at {} px", offset.round()),
            color::accent(),
        );
    }

    /// While a pattern waits for its source, the layer under the pointer it would
    /// tile, ringed in the accent; a layer it cannot tile stays unringed and the
    /// status line says why.
    fn draw_pattern_pick(
        &mut self,
        painter: &egui::Painter,
        rect: egui::Rect,
        ppp: f32,
        resp: &egui::Response,
    ) {
        if !self.pattern_picking() {
            return;
        }
        self.keep_pattern_pick_status();
        let Some(p) = resp.hover_pos() else { return };
        match self.pattern_source_at(self.to_world(p, rect, ppp)) {
            Some(Ok(id)) => {
                let stroke = egui::Stroke::new(HOVER_RING_PX, color::SELECT);
                self.stroke_outlines(painter, id, rect, ppp, stroke, self.outline_view(stroke));
            }
            Some(Err(why)) if self.session.status().text != why.message() => {
                self.session.info(why.message());
            }
            _ => {}
        }
    }

    /// The path the open *Apply brush* card runs along, dashed in the selection
    /// blue, and while it waits for a shape, the shape under the pointer it would
    /// take, ringed as the hover outline rings a layer.
    fn draw_brush_path(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        ppp: f32,
        resp: &egui::Response,
    ) {
        if let Some(id) = self.brush.shown_path()
            && let Some(path) = self.session.resolved.local_path(&self.session.doc, id)
            && let Some(world) = self.session.preview_world_transform(id)
        {
            let stroke = egui::Stroke::new(1.5, color::SELECT);
            for sub in self.flatten_to_screen(&(world * path), rect, ppp) {
                painter.extend(sub.dashed(stroke, 6.0, 4.0));
            }
        }
        if self.brush_picking()
            && let Some(p) = resp.hover_pos()
            && let Some(id) = self.brush_shape_at(self.to_world(p, rect, ppp))
        {
            let stroke = egui::Stroke::new(HOVER_RING_PX, color::SELECT);
            self.stroke_outlines(painter, id, rect, ppp, stroke, self.outline_view(stroke));
        }
    }

    /// Whether the chrome that answers a *resting* pointer is live this frame —
    /// the hover outline, the key layer's trace, the measure overlay. Not during
    /// a gesture, a text session, or while [`Self::chrome_hidden`] holds.
    pub(crate) fn hover_chrome_live(&self) -> bool {
        self.mode == Mode::Normal && self.drag.is_none() && !self.chrome_hidden()
    }

    /// Outline the layer under the pointer in the Layers panel, those the hovered
    /// History row's step touched, the one the command bar's lit completion
    /// names, and those the Clean up or Fill with content box's hovered row
    /// names, in the canvas hover's stroke (a hairline for a whole group of
    /// rows); the selection keeps its own frame.
    fn draw_panel_hover(&self, painter: &egui::Painter, rect: egui::Rect, ppp: f32) {
        let boxed = (self.clean_up.as_ref().map(|b| b.ringed()))
            .or_else(|| self.fill_content.as_ref().map(|b| b.ringed()));
        let (box_ids, soft) = boxed.unwrap_or((&[], false));
        let bind_list = self.var_browser.as_ref().and_then(|b| b.bind_hover);
        let bar_lit = self.command_bar.as_ref().and_then(|b| b.lit_layer());
        let script_lit = self
            .scripts
            .open
            .then_some(self.scripts.help.lit_layer)
            .flatten();
        let panels = self
            .layers_hover
            .iter()
            .chain(&self.history_pane.hover)
            .chain(&bind_list)
            .chain(&bar_lit)
            .chain(&script_lit);
        for (&id, width) in panels
            .map(|id| (id, HOVER_RING_PX))
            .chain(box_ids.iter().map(|id| (id, if soft { 1.0 } else { 3.0 })))
        {
            let stroke = egui::Stroke::new(width, chrome_hue(&self.session.doc, id));
            self.stroke_outlines(painter, id, rect, ppp, stroke, self.outline_view(stroke));
        }
    }

    /// The layer a resting pointer points *at* — what a click would take and a
    /// measure would measure to. `None` when the tool does not select, the pointer
    /// is off the canvas or over the selection's handles, or the target is selected.
    pub(crate) fn hover_target(
        &self,
        ui: &egui::Ui,
        rect: egui::Rect,
        ppp: f32,
        resp: &egui::Response,
    ) -> Option<NodeId> {
        self.pointed_at(ui, rect, ppp, resp)
            .filter(|target| !self.session.selection.contains(*target))
    }

    /// While the command bar types, an `Alt`-press on a layer writes its leap
    /// label into the line at the caret, the selection untouched: a line's
    /// argument by pointing. The press then sits out to its release, so it
    /// neither selects nor starts the `Alt` duplicate-drag.
    fn bar_alt_click(&mut self, ui: &egui::Ui, resp: &egui::Response, rect: egui::Rect, ppp: f32) {
        if self.command_bar.is_none()
            || self.picking()
            || self.mode != Mode::Normal
            || self.gesture_cancelled
        {
            return;
        }
        let (pressed, alt) = ui.input(|i| (i.pointer.primary_pressed(), i.modifiers.alt));
        if !pressed || !alt {
            return;
        }
        let Some(p) = resp.hover_pos() else { return };
        // Only where the canvas is the layer on top, as `pointed_at` reads it.
        if ui.ctx().layer_id_at(p).is_some_and(|l| l != ui.layer_id()) {
            return;
        }
        let world = self.to_world(p, rect, ppp);
        let Some(leaf) = self.pick_at_pointer(ui, p, world, rect, ppp) else {
            return;
        };
        let id = self.pick_preview(leaf, ui);
        self.gesture_cancelled = true;
        if let Some(label) = self.label_for(id)
            && let Some(bar) = self.command_bar.as_mut()
        {
            bar.write_at_caret(label);
        }
    }

    /// [`Self::hover_target`] selected or not: the layer whose leap label the bar
    /// rings or shows.
    pub(crate) fn pointed_at(
        &self,
        ui: &egui::Ui,
        rect: egui::Rect,
        ppp: f32,
        resp: &egui::Response,
    ) -> Option<NodeId> {
        if !self.selecting() {
            return None;
        }
        let p = resp.hover_pos()?;
        // egui hovers through an area within its interaction radius of the area's
        // edge, so beside a menu's border the canvas reads as hovered under it. A
        // layer is pointed at only where the canvas's own layer is the one on top.
        if ui.ctx().layer_id_at(p).is_some_and(|l| l != ui.layer_id()) {
            return None;
        }
        // A placed overlay's ghost covers what is under it.
        if self.ghost_at(p) {
            return None;
        }
        if let Some(h) = self.selection_handles(rect, ppp)
            && h.armed(p, false).is_some()
        {
            return None;
        }
        let world = self.to_world(p, rect, ppp);
        let leaf = self.pick_at_pointer(ui, p, world, rect, ppp)?;
        Some(self.pick_preview(leaf, ui))
    }

    /// The node tool's chrome: every anchor of the edited path, and the handles
    /// of the selected ones, replacing the selection box. A square marks a corner,
    /// a circle a smooth point; handles only for selected anchors, as
    /// [`Self::node_grab`] offers.
    fn draw_points(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        ppp: f32,
        resp: &egui::Response,
    ) {
        let Some(id) = self.edited_path() else { return };
        let Some((_, subpaths)) = self.preview_subpaths(id) else {
            return;
        };
        // A live brush draws in place of the path's strokes, so the path being
        // edited would show nowhere: it is outlined while its points are edited.
        if mastik_core::live_brush::hides_strokes(&self.session.doc, id) {
            let path = mastik_core::edit::pen_path(&subpaths);
            let stroke = egui::Stroke::new(1.0, color::SELECT);
            for sub in self.flatten_to_screen(&path, rect, ppp) {
                painter.add(sub.stroked(stroke));
            }
        }
        // A pen gesture in flight owns the run it holds: overlaid, its circles and
        // these squares would contradict each other. The path's other runs keep
        // their plain markers, so a new run is drawn against the points around it.
        if let Some(pen) = &self.pen {
            let Some(held) = pen.editing.as_ref().filter(|e| e.id == id) else {
                return;
            };
            for (s, sub) in subpaths.iter().enumerate() {
                if s == held.active {
                    continue;
                }
                for an in &sub.anchors {
                    let at = self.to_screen(an.at, rect, ppp);
                    paint_point(painter, at, an.is_corner(), color::POINT, POINT_STROKE_PX);
                }
            }
            return;
        }

        // Segments first, under the points; `node_grab` decides the trace and the
        // anchor's hover fill, so the chrome offers what the press takes.
        let grab = (self.drag.is_none() && !self.gesture_cancelled)
            .then(|| resp.hover_pos())
            .flatten()
            .and_then(|p| self.node_grab(self.to_world(p, rect, ppp)));
        let hovered = match grab {
            Some(NodeGrab::Segment(at, t)) => Some((at, t)),
            _ => None,
        };
        let hovered_anchor = match grab {
            Some(NodeGrab::Anchor(at)) => Some(at),
            _ => None,
        };
        // A dragged segment stays marked after the pointer leaves it.
        let dragging = match self.drag {
            Drag::Segment { at, .. } => Some(at),
            _ => None,
        };
        let traced = hovered
            .map(|(at, _)| (at, egui::Stroke::new(2.0, color::SELECT_DIM)))
            .into_iter()
            .chain(
                self.points
                    .segments(id)
                    .chain(dragging)
                    .map(|at| (at, egui::Stroke::new(2.5, color::SELECT))),
            );
        for (at, stroke) in traced {
            let Some(seg) = tools::segment_cubic(&subpaths, at) else {
                continue;
            };
            let mut path = mastik_core::kurbo::BezPath::new();
            path.move_to(seg.p0);
            path.curve_to(seg.p1, seg.p2, seg.p3);
            for sub in self.flatten_to_screen(&path, rect, ppp) {
                painter.add(sub.stroked(stroke));
            }
        }

        // Under the markers, since an anchor wins the press.
        self.draw_point_box(painter, rect, ppp);

        // A selected segment lights its two ends too (`subject_points`).
        let subject = self.subject_points(id);
        for (s, sub) in subpaths.iter().enumerate() {
            for (a, an) in sub.anchors.iter().enumerate() {
                let at = self.to_screen(an.at, rect, ppp);
                let selected = subject.contains(&(s, a));
                // Handles first, so a marker is never drawn over by its stalk.
                if selected {
                    for side in Side::BOTH {
                        let h = an.handle(side);
                        if (h - an.at).hypot() <= HANDLE_DRAWN {
                            continue;
                        }
                        let to = self.to_screen(h, rect, ppp);
                        painter.line_segment([at, to], egui::Stroke::new(1.0, color::SELECT_DIM));
                        painter.circle_filled(to, HANDLE_DOT_PX, color::SELECT);
                    }
                }
                let fill = if selected {
                    color::SELECT
                } else {
                    color::POINT
                };
                let weight = match hovered_anchor == Some((s, a)) {
                    true => POINT_STROKE_HOVER_PX,
                    false => POINT_STROKE_PX,
                };
                paint_point(painter, at, an.is_corner(), fill, weight);
            }
        }

        // The point a double-click would add, where `insert_point` would split: a
        // split line gives a corner, a split curve a smooth point.
        if let Some((seg, t)) = hovered
            && let Some(p) = tools::segment_point(&subpaths, seg, t)
        {
            let at = self.to_screen(p, rect, ppp);
            let ghost = color::SELECT.gamma_multiply(0.5);
            if tools::segment_is_straight(&subpaths, seg) {
                painter.rect_filled(
                    egui::Rect::from_center_size(at, egui::Vec2::splat(POINT_PX)),
                    egui::CornerRadius::ZERO,
                    ghost,
                );
            } else {
                painter.circle_filled(at, POINT_PX * 0.5, ghost);
            }
        }
    }

    /// The box over the selected points, with the four corner squares that scale
    /// them; the side bands and rotate ring are grabbed but not drawn
    /// ([`Self::node_grab`]). Read live, while the gesture uses the press's box.
    fn draw_point_box(&self, painter: &egui::Painter, rect: egui::Rect, ppp: f32) {
        let Some(id) = self.edited_path() else { return };
        let Some(box_) = self.point_box(id) else {
            return;
        };
        let quad: Vec<egui::Pos2> = Handle::CORNERS
            .into_iter()
            .map(|h| self.to_screen(box_handle_at(box_, h), rect, ppp))
            .collect();
        painter.add(egui::Shape::closed_line(
            quad.clone(),
            egui::Stroke::new(1.0, color::SELECT_DIM),
        ));
        for at in quad {
            painter.rect_stroke(
                egui::Rect::from_center_size(at, egui::Vec2::splat(HANDLE_PX)),
                egui::CornerRadius::ZERO,
                egui::Stroke::new(HANDLE_STROKE_PX, color::SELECT),
                egui::StrokeKind::Middle,
            );
        }
    }

    /// A warp's envelope (`crate::warp`): its outline, the corners or the bend's
    /// round handle, and, while a handle is in the hand or the pointer is inside,
    /// the mesh lines at thirds that show how the inside follows. A bend in the hand
    /// carries its value in a pill.
    fn draw_warp(&self, painter: &egui::Painter, rect: egui::Rect, ppp: f32) {
        use mastik_core::kurbo::{BezPath, Shape};
        let Some(s) = &self.warp else { return };
        let w = s.warp();
        let outline = w.outline();
        let pointer = painter
            .ctx()
            .input(|i| i.pointer.latest_pos())
            .map(|p| self.to_world(p, rect, ppp));
        if s.grab.is_some() || pointer.is_some_and(|p| outline.contains(p)) {
            let b = w.bounds;
            let mut mesh = BezPath::new();
            for k in [1.0 / 3.0, 2.0 / 3.0] {
                let x = b.x0 + b.width() * k;
                let y = b.y0 + b.height() * k;
                mesh.move_to((x, b.y0));
                mesh.line_to((x, b.y1));
                mesh.move_to((b.x0, y));
                mesh.line_to((b.x1, y));
            }
            for sub in self.flatten_to_screen(&w.path(&mesh), rect, ppp) {
                painter.add(sub.stroked(egui::Stroke::new(1.0, color::SELECT_DIM)));
            }
        }
        for sub in self.flatten_to_screen(&outline, rect, ppp) {
            painter.add(sub.stroked(egui::Stroke::new(1.0, color::SELECT)));
        }
        // The shape dots' look, corners and bend alike: the envelope's handles are
        // points it is pulled by, not the selection's resize squares. The one in
        // the hand inverts, as a dragged shape dot does.
        let held = match s.grab {
            Some(crate::warp::Grab::Corner { i, .. }) => Some(i),
            Some(crate::warp::Grab::Bend) => Some(0),
            None => None,
        };
        for (k, h) in s.handles().into_iter().enumerate() {
            let at = self.to_screen(h, rect, ppp);
            crate::overlays::paint::paint_dot_handle(
                painter,
                at,
                crate::shape_handles::DOT_R,
                held == Some(k),
            );
        }
        // The value beside the pointer, as a shape dot's drag says it.
        if matches!(s.grab, Some(crate::warp::Grab::Bend))
            && let Some(at) = painter.ctx().input(|i| i.pointer.latest_pos())
        {
            let label = format!("Bend {:.0}%", s.bend * 100.0);
            crate::overlays::paint::paint_label(painter, at, &label, None, color::BADGE);
        }
    }

    /// Trace the key layer, in the hover outline's treatment but `color::KEY`:
    /// "key" is a distinction within a selection, so not a shade of `color::SELECT`.
    fn draw_key_outline(&self, painter: &egui::Painter, rect: egui::Rect, ppp: f32) {
        if !self.hover_chrome_live() {
            return;
        }
        let Some(key) = self.session.selection.key() else {
            return;
        };
        // The visibility chain, which `stroke_outlines` does not walk.
        if !self.shown_visible(key) {
            return;
        }
        let stroke = egui::Stroke::new(HOVER_RING_PX, color::KEY);
        self.stroke_outlines(painter, key, rect, ppp, stroke, self.outline_view(stroke));
    }

    /// A selected text node's **line box**, dashed in `SELECT_DIM` outside the
    /// trimmed box that carries the handles. Nothing when trim changed nothing
    /// ([`mastik_core::text::TextLayout::untrimmed_bounds`] by equality), which
    /// covers every `Fixed` node.
    fn draw_text_line_boxes(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        ppp: f32,
        offset: egui::Vec2,
    ) {
        let stroke = egui::Stroke::new(1.0, color::SELECT_DIM);
        for id in self.session.selection.ids() {
            let Some(layout) = self.session.preview_text_layout(*id) else {
                continue;
            };
            let line_box = layout.untrimmed_bounds();
            if line_box == layout.bounds() {
                continue;
            }
            let Some(world) = self.session.preview_world_transform(*id) else {
                continue;
            };
            let quad = self.local_quad(line_box, world, rect, ppp);
            // `Shape::dashed_line` takes a polyline, so repeat the first corner.
            let mut closed: Vec<egui::Pos2> = quad.iter().map(|p| *p + offset).collect();
            closed.push(closed[0]);
            ui::dashed_poly(painter, &closed, stroke, ui::Dash::Trace);
        }
    }

    /// A railed text node's rail, drawn while the node is selected or edited —
    /// otherwise the curve is invisible once its layer is consumed. Outline only
    /// (the rail has no in-place edit; *Detach from path* is the way back), solid
    /// `SELECT_DIM` since a rail is authored geometry.
    fn draw_text_rails(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        ppp: f32,
        offset: egui::Vec2,
    ) {
        let stroke = egui::Stroke::new(1.0, color::SELECT_DIM);
        // Plus a live session's node when unselected; filtered, or the usual case
        // draws a translucent rail twice.
        let live = self.text.as_ref().map(|s| s.id);
        let live = live.filter(|id| !self.session.selection.contains(*id));
        for id in self.session.selection.ids().iter().copied().chain(live) {
            let Some(NodeKind::Text {
                on_path: Some(rail),
                ..
            }) = self.session.display_node(id).map(|n| n.kind())
            else {
                continue;
            };
            let Some(world) = self.session.preview_world_transform(id) else {
                continue;
            };
            let mut in_world = rail.as_ref().clone();
            in_world.apply_affine(world);
            for sub in self.flatten_to_screen(&in_world, rect, ppp) {
                let mut shape = sub.stroked(stroke);
                shape.translate(offset);
                painter.add(shape);
            }
        }
    }

    /// A selected text node's baselines, solid `SELECT_DIM`, gated on *Snap to
    /// baselines*. Drawn for a rotated node too, though `baseline_lines` will not
    /// snap to a slanted one.
    fn draw_text_baselines(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        ppp: f32,
        offset: egui::Vec2,
    ) {
        if !self.snap_baselines {
            return;
        }
        let stroke = egui::Stroke::new(1.0, color::SELECT_DIM);
        for id in self.session.selection.ids() {
            let (Some(layout), Some(world)) = (
                self.session.preview_text_layout(*id),
                self.session.preview_world_transform(*id),
            ) else {
                continue;
            };
            let box_ = layout.bounds();
            for local in &layout.baselines {
                let ends = [box_.min_x(), box_.max_x()]
                    .map(|x| self.to_screen(world * Point::new(x, *local), rect, ppp) + offset);
                painter.line_segment(ends, stroke);
            }
        }
    }

    /// The **measure overlay**: while `Alt` is held, the distances between what is
    /// selected and what the pointer is over, a layer or a ruler guide either way
    /// round; a hovered guide wins over the layer beneath. `Alt` is unambiguous
    /// since gestures own every other `Alt` meaning ([`Self::hover_chrome_live`]).
    /// World bounding boxes, so a rotated layer is measured by its upright box.
    fn draw_measures(
        &self,
        ui: &egui::Ui,
        painter: &egui::Painter,
        rect: egui::Rect,
        ppp: f32,
        resp: &egui::Response,
    ) {
        if !ui.input(|i| i.modifiers.alt) || !self.hover_chrome_live() {
            return;
        }
        let Some(p) = resp.hover_pos() else { return };
        let selected_box = self
            .session
            .selection
            .ids()
            .iter()
            .filter_map(|id| self.session.preview_world_bounds(*id))
            .reduce(|a, b| a.union(b));

        // `Selection` never holds layers and guides at once.
        let measures = match selected_box {
            Some(from) => match self.measure_guide(p, rect, ppp) {
                Some((axis, at)) => measure::to_guide(from, axis, at),
                None => {
                    let to = self
                        .hover_target(ui, rect, ppp, resp)
                        .and_then(|id| self.session.preview_world_bounds(id));
                    match to {
                        Some(to) => measure::between(from, to),
                        None => return,
                    }
                }
            },
            None => {
                let guides = self.session.selection.guides();
                if guides.is_empty() {
                    return;
                }
                let selected = || guides.iter().filter_map(|g| self.measurable_guide(*g));

                match self.measure_guide(p, rect, ppp) {
                    Some(hovered) => {
                        // Two parallel guides share no band, so the line sits at
                        // the middle of `canvas_inner` (`measure::between_guides`).
                        let middle = self.to_world(self.canvas_inner(rect).center(), rect, ppp);
                        let at = match hovered.0 {
                            Axis::Vertical => middle.y,
                            Axis::Horizontal => middle.x,
                        };
                        selected()
                            .filter_map(|sel| measure::between_guides(sel, hovered, at))
                            .collect()
                    }
                    None => {
                        let Some(to) = self
                            .hover_target(ui, rect, ppp, resp)
                            .and_then(|id| self.session.preview_world_bounds(id))
                        else {
                            return;
                        };
                        selected()
                            .flat_map(|(axis, at)| measure::to_guide(to, axis, at))
                            .collect()
                    }
                }
            }
        };
        for m in measures {
            self.draw_measure(painter, rect, ppp, m);
        }
    }

    /// One measure: the line, a tick across each end (so a short measure shows
    /// where it stops once the pill covers its middle), and the number on a pill.
    /// Shared by [`Self::draw_measures`] and the equal-gap snap overlay.
    fn draw_measure(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        ppp: f32,
        m: measure::Measure,
    ) {
        /// Half the length of the tick across each end.
        const TICK_PX: f32 = 3.0;

        let (a, b) = match m.axis {
            Axis::Horizontal => (Point::new(m.from, m.at), Point::new(m.to, m.at)),
            Axis::Vertical => (Point::new(m.at, m.from), Point::new(m.at, m.to)),
        };
        let (a, b) = (self.to_screen(a, rect, ppp), self.to_screen(b, rect, ppp));
        let stroke = egui::Stroke::new(1.0, color::MEASURE);
        painter.line_segment([a, b], stroke);
        let across = match m.axis {
            Axis::Horizontal => egui::vec2(0.0, TICK_PX),
            Axis::Vertical => egui::vec2(TICK_PX, 0.0),
        };
        for end in [a, b] {
            painter.line_segment([end - across, end + across], stroke);
        }

        crate::ui::canvas_pill_padded(
            painter,
            a + (b - a) * 0.5,
            egui::Align2::CENTER_CENTER,
            &measure::label(m.distance()),
            color::MEASURE,
            crate::overlays::paint::PILL_PAD,
        );
    }

    /// The world rectangle a chrome outline of `stroke` can put ink into: the
    /// viewport inflated by the ring's whole width, deliberate slack (as is
    /// dividing points by `Camera::zoom`'s device pixels).
    fn outline_view(&self, stroke: egui::Stroke) -> KRect {
        let view = self.session.camera.viewport(self.canvas_px).view;
        let pad = f64::from(stroke.width) / self.session.camera.zoom;
        view.inflate(pad, pad)
    }

    /// Stroke the exact outline of `id`, recursing into containers; `view` (from
    /// [`Self::outline_view`]) rejects off-screen subtrees. `bounds_cover_subtree`
    /// is `scene`'s predicate, but with `preview_world_bounds`, not `ink_bounds`,
    /// since a ring traces the outline only. Hidden nodes (via `display_node`)
    /// skip with their subtree; a hidden ancestor of `id` is the caller's check.
    fn stroke_outlines(
        &self,
        painter: &egui::Painter,
        id: NodeId,
        rect: egui::Rect,
        ppp: f32,
        stroke: egui::Stroke,
        view: KRect,
    ) {
        let Some(node) = self.session.doc.get(id) else {
            return;
        };
        if !self.session.display_node(id).is_some_and(|n| n.visible()) {
            return;
        }
        let bounds_cover_subtree = node.children().is_empty()
            || node.clip()
            || matches!(
                node.kind(),
                NodeKind::Group | NodeKind::Root | NodeKind::Boolean { .. }
            );
        if bounds_cover_subtree
            && let Some(b) = self.session.preview_world_bounds(id)
            && !(b.min_x() <= view.max_x()
                && b.max_x() >= view.min_x()
                && b.min_y() <= view.max_y()
                && b.max_y() >= view.min_y())
        {
            return;
        }
        // `Resolved::local_path`, not `geometry::local_path`, so a boolean traces
        // its result. Committed geometry, previewed transform.
        if !matches!(node.kind(), NodeKind::Artboard { .. })
            && let Some(path) = self.session.resolved.local_path(&self.session.doc, id)
            && let Some(world) = self.session.preview_world_transform(id)
        {
            let mut in_world = path;
            in_world.apply_affine(world);
            for sub in self.flatten_to_screen(&in_world, rect, ppp) {
                painter.add(sub.stroked(stroke));
            }
            return;
        }
        // Text, frames and groups have a box but no outline; a boolean with no
        // derived outline is traced by its box, never its operands. A group's
        // leaves each traced made a busy ring of a large one.
        match node.kind() {
            NodeKind::Text { .. }
            | NodeKind::Artboard { .. }
            | NodeKind::Group
            | NodeKind::Boolean { .. } => {
                if let Some(quad) = self.selection_quad(id, rect, ppp) {
                    painter.add(egui::Shape::closed_line(quad.to_vec(), stroke));
                }
            }
            _ => {
                for child in node.children() {
                    self.stroke_outlines(painter, *child, rect, ppp, stroke, view);
                }
            }
        }
    }

    /// The wheel: scroll pans, `Shift`+scroll pans sideways, `Ctrl`+scroll zooms
    /// at the cursor, and so does a trackpad or touch pinch ([`pinch_zoom`]), which
    /// on a touchscreen also pans with the fingers; *Zoom with the
    /// scroll wheel* swaps a mouse's plain and `Ctrl` meanings ([`wheel_travel`]). Read from raw
    /// `MouseWheel` events, so a zoom notch is a step, and gated on hover since
    /// `Context::input` is global.
    fn wheel_input(&mut self, ui: &egui::Ui, resp: &egui::Response, rect: egui::Rect, ppp: f32) {
        // A touch pinch pans with its fingers and zooms around their centre, asked
        // of where the fingers are rather than of hover, which egui withholds
        // while the first finger's cancelled press is held.
        // The canvas's own overlay areas (origin fields, *Done* pill, the ask
        // buttons) must not swallow the wheel; every other overlay keeps it.
        let own_overlay = |under: Option<egui::LayerId>| {
            let Some(under) = under else {
                return false;
            };
            let ids = self.session.selection.ids();
            let crop = match *ids {
                [id] => under == crop_exit_layer(id),
                _ => false,
            };
            (!ids.is_empty() && under == origin_fields_layer(ids))
                || crop
                || self.is_ask_layer(ui.ctx(), under)
        };
        let touch = ui.input(|i| i.multi_touch()).filter(|t| {
            let under = ui.ctx().layer_id_at(t.center_pos);
            rect.contains(t.center_pos) && (under == Some(resp.layer_id) || own_overlay(under))
        });
        let Some(hover) = touch
            .map(|t| t.center_pos)
            .or_else(|| resp.hover_pos())
            .or_else(|| {
                let p = ui.ctx().pointer_hover_pos()?;
                (rect.contains(p) && own_overlay(ui.ctx().layer_id_at(p))).then_some(p)
            })
        else {
            return;
        };
        let (mut pan, zoom) = wheel_travel(ui.ctx(), rect.height(), (&self.prefs.canvas).into());
        let factor = wheel_zoom_factor(zoom) * pinch_zoom(ui.ctx());
        if let Some(t) = touch {
            pan += t.translation_delta;
        }

        if pan != egui::Vec2::ZERO {
            self.session
                .camera
                .pan_pixels(Vec2::new((pan.x * ppp) as f64, (pan.y * ppp) as f64));
        }
        if factor != 1.0 {
            let local = Vec2::new(
                ((hover.x - rect.min.x) * ppp) as f64,
                ((hover.y - rect.min.y) * ppp) as f64,
            );
            self.session.camera.zoom_by(factor, local, self.canvas_px);
        }
    }

    // --- frames: their name tag, and what a click on one may select ---------

    /// The node a click at `world` resolves to, before group policy.
    ///
    /// [`hit_test`] minus occupied page frames, whose background passes presses to
    /// the marquee; an empty frame and the name tag ([`Self::frame_label_at`]) stay
    /// clickable. A frame inside another frame, a group or an instance is not
    /// skipped.
    pub(crate) fn pick_leaf(&self, world: Point) -> Option<NodeId> {
        self.leaf_of(&self.hits_at(world))
    }

    /// The whole layer a click at `world` names, as a click selects it: the
    /// leaf lifted to its outermost group or instance, else the innermost
    /// occupied frame whose empty part or edge is under `world`.
    pub(crate) fn pick_whole(&self, world: Point) -> Option<NodeId> {
        let hits = self.hits_at(world);
        match self.leaf_of(&hits) {
            Some(leaf) => {
                let chain = mastik_core::group_chain(&self.session.doc, leaf, None);
                Some(pick_from_chain(false, false, &chain, leaf))
            }
            None => hits
                .iter()
                .copied()
                .find(|id| self.is_occupied_frame(*id))
                .or_else(|| self.frame_edge_at(world)),
        }
    }

    /// Every layer under `world`, topmost first ([`hit_test`]).
    fn hits_at(&self, world: Point) -> Vec<NodeId> {
        let (doc, res) = (&self.session.doc, &self.session.resolved);
        // In Motion mode a layer is hit where the playhead draws it: each layer,
        // and each frame clipping it and mask cutting it, is tested with the
        // pointer carried back by the pose of its nearest moved ancestor (or
        // itself), and shown as the playhead shows it, so `hit_test`'s rules
        // hold on the drawn page.
        let carried: Vec<(NodeId, Point)> = self
            .session
            .posed()
            .into_iter()
            .filter_map(|p| {
                let committed = res.world_transform(p)?;
                let drawn = self.session.preview_world_transform(p)?;
                Some((p, committed * drawn.inverse() * world))
            })
            .collect();
        let at = |id: NodeId| {
            doc.self_and_ancestors(id)
                .find_map(|a| carried.iter().find(|(p, _)| *p == a).map(|(_, at)| *at))
                .unwrap_or(world)
        };
        let points: Vec<Point> = std::iter::once(world)
            .chain(carried.iter().map(|(_, p)| *p))
            .collect();
        mastik_core::query::hit_test_posed(
            res,
            doc,
            self.session.page,
            &points,
            self.pick_slop(),
            &at,
            &|id| self.session.shown_at_playhead(id),
        )
    }

    /// [`Self::pick_leaf`] over hits already taken.
    fn leaf_of(&self, hits: &[NodeId]) -> Option<NodeId> {
        let doc = &self.session.doc;
        hits.iter().copied().find(|id| {
            // A chart picks whole, its parts never: the frame is the leaf. A
            // list frame is what `hit_test` answers for a copy, so a list
            // standing on the page is kept too.
            !self.is_occupied_frame(*id)
                || group_fence(doc, *id).is_some()
                || mastik_core::component::instance_root(doc, *id).is_some()
                || crate::app::is_chart(doc, *id)
                || doc.get(*id).is_some_and(|n| n.list().is_some())
        })
    }

    /// The picking allowance a hit test gets, in **world** units: [`PICK_SLOP_PX`]
    /// at the current zoom.
    fn pick_slop(&self) -> f64 {
        f64::from(PICK_SLOP_PX) / self.points_per_world()
    }

    /// Logical points per world unit — what every pointer allowance is divided by.
    /// Points, not `camera.zoom`'s device pixels, so a target does not shrink as
    /// the display scale grows. Framing (`reveal_selection`'s margin) stays in
    /// device pixels.
    pub(crate) fn points_per_world(&self) -> f64 {
        self.session.camera.zoom.max(1e-6) / f64::from(self.canvas_ppp.max(1e-3))
    }

    /// A page frame with at least one layer in it — the case `pick_leaf` skips. A
    /// frame inside another frame or a group is picked as a group is.
    fn is_occupied_frame(&self, id: NodeId) -> bool {
        let doc = &self.session.doc;
        mastik_core::query::is_page_frame(doc, id)
            && doc.get(id).is_some_and(|n| !n.children().is_empty())
    }

    /// A selected frame whose own box `world` falls in: dragging from inside it
    /// moves it, over its layers as over its empty parts, rather than grabbing a
    /// layer or starting a marquee. Not over a layer of another painted above
    /// it, which the pointer rings and the press grabs, nor in the corners a
    /// rotated frame's world bounds hold beyond its box. A layer painted
    /// *under* the frame (another frame's child it overlaps) never wins.
    fn selected_frame_at(&self, world: Point) -> Option<NodeId> {
        let (doc, res) = (&self.session.doc, &self.session.resolved);
        let hits = self.hits_at(world);
        let leaf = self.leaf_of(&hits);
        let at = |id: NodeId| hits.iter().position(|h| *h == id);
        // Topmost first: a leaf hit after the frame is painted beneath it.
        let above = |l: NodeId, id: NodeId| match (at(l), at(id)) {
            (Some(l), Some(f)) => l < f,
            _ => true,
        };
        self.session.selection.ids().iter().copied().find(|id| {
            self.is_occupied_frame(*id)
                && leaf.is_none_or(|l| mastik_core::query::is_within(doc, l, *id) || !above(l, *id))
                && res
                    .world_transform(*id)
                    .zip(mastik_core::query::local_box(doc, res, *id))
                    .is_some_and(|(at, b)| b.contains(at.inverse() * world))
        })
    }

    /// An **occupied** frame whose border passes within [`FRAME_EDGE_PICK_PX`] of
    /// `world` — `context-menus.md` §2's C5. The edge, so the interior stays the
    /// marquee's. The band is the world box, so a rotated frame's is its
    /// axis-aligned bounds. `.rev()`: `artboards` is paint order, so the last of
    /// two nested matches is the inner one.
    fn frame_edge_at(&self, world: Point) -> Option<NodeId> {
        let slop = f64::from(FRAME_EDGE_PICK_PX) / self.points_per_world();
        self.artboards().into_iter().rev().find(|id| {
            // `Selection::set_one` filters nothing; only the name tag takes a locked frame.
            self.is_occupied_frame(*id)
                && self.shown_visible(*id)
                && !mastik_core::is_effectively_locked(&self.session.doc, *id)
                && self.session.resolved.world_bounds(*id).is_some_and(|b| {
                    b.inflate(slop, slop).contains(world)
                        && !b.inflate(-slop, -slop).contains(world)
                })
        })
    }

    /// Whether `id` is on screen: it and every ancestor switched on, read through
    /// [`crate::session::EditorSession::display_node`] so the eye previews.
    /// Visibility only, not `locked`.
    pub(crate) fn shown_visible(&self, id: NodeId) -> bool {
        self.session
            .doc
            .self_and_ancestors(id)
            .all(|c| self.session.display_node(c).is_some_and(|n| n.visible()))
    }

    /// What a click at `screen` picks — the **one** chain every door uses
    /// (`context-menus.md` §2 C1, C5): the name tag (an occupied frame's handle,
    /// which [`Self::pick_leaf`] skips), then the leaf, then [`Self::frame_edge_at`]
    /// so a layer near a border wins. [`Self::begin_select_drag`] adds
    /// [`Self::selected_frame_at`], which this chain must not.
    fn pick_at_pointer(
        &self,
        ui: &egui::Ui,
        screen: egui::Pos2,
        world: Point,
        rect: egui::Rect,
        ppp: f32,
    ) -> Option<NodeId> {
        self.frame_label_at(ui, screen, rect, ppp)
            .or_else(|| self.pick_leaf(world))
            .or_else(|| self.frame_edge_at(world))
    }

    /// The layout columns and rows drawn over every frame that carries them.
    /// Chrome only — not in the scene, any export or the snapshot. Each track is
    /// clipped to the frame's box here, in local space so bands turn with a
    /// rotated frame.
    fn draw_layout_grids(&self, painter: &egui::Painter, rect: egui::Rect, ppp: f32) {
        // Focus mode does not hide the grids, as `rulers::guides_on` for guides.

        // An outer gate, never a write to each `LayoutGrid::visible`, so turning
        // it back on restores every eye.
        if !self.show_layout_grids {
            return;
        }
        for id in self.artboards() {
            let Some(node) = self.session.doc.get(id) else {
                continue;
            };
            if node.grids().is_empty() || !self.shown_visible(id) {
                continue;
            }
            // The display node's kind, so the grid follows a previewed resize.
            let Some(NodeKind::Artboard { size, .. }) =
                self.session.display_node(id).map(|n| n.kind())
            else {
                continue;
            };
            let mut grids = node.grids().to_vec();
            // The in-flight scrub value (`MastikApp::grid_scrub`).
            if let Some((scrubbed, index, held)) = &self.in_flight.grid_scrub
                && scrubbed.contains(&id)
                && let Some(slot) = grids.get_mut(*index)
            {
                slot.value = *held;
            }
            // The colour a picker is dragging (`MastikApp::grid_paint`), after the
            // scrub so its stale colour does not win.
            if let Some((painted, index, color)) = &self.in_flight.grid_paint
                && painted.contains(&id)
                && let Some(slot) = grids.get_mut(*index)
            {
                slot.color = *color;
            }
            let size = *size;
            // Previewed, or a moved frame slides out from under its grid.
            let Some(world) = self.session.preview_world_transform(id) else {
                continue;
            };
            let box_ = KRect::new(0.0, 0.0, size.width, size.height);
            for grid in grids.iter().filter(|g| g.visible) {
                let ink = crate::ui::color_to_egui(grid.color);
                for track in mastik_core::grid_tracks(grid, size) {
                    let band = track.intersect(box_);
                    if band.width() <= 0.0 || band.height() <= 0.0 {
                        continue;
                    }
                    painter.add(egui::Shape::convex_polygon(
                        self.local_quad(band, world, rect, ppp).to_vec(),
                        ink,
                        egui::Stroke::NONE,
                    ));
                }
            }
        }
    }

    /// How far the chrome moves to sit on the Alt-drag copy (which will be
    /// selected on release), in screen points. Zero when no copy is in flight.
    fn alt_clone_offset(&self, rect: egui::Rect, ppp: f32) -> egui::Vec2 {
        let Some(clone) = &self.alt_clone else {
            return egui::Vec2::ZERO;
        };
        let origin = self.to_screen(Point::ZERO, rect, ppp);
        self.to_screen(Point::ZERO + clone.delta, rect, ppp) - origin
    }

    /// Outline the frame a live move would drop the selection into (membership
    /// follows the artwork, [`Self::move_tx`]). Frames only: the root has no box.
    fn draw_frame_drop_outline(
        &self,
        ui: &egui::Ui,
        painter: &egui::Painter,
        rect: egui::Rect,
        ppp: f32,
        resp: &egui::Response,
    ) {
        let Drag::Move { anchor } = self.drag else {
            return;
        };
        // The release's delta, snapping included.
        let Some(pointer) = resp.interact_pointer_pos() else {
            return;
        };
        let world = self.to_world(pointer, rect, ppp);
        let shift = ui.input(|i| i.modifiers.shift);
        let (delta, _) = self.snapped_move(world - anchor, shift);

        let root = self.session.page;
        let mut seen: Vec<NodeId> = Vec::new();
        for id in build::outermost(&self.session.doc, self.session.selection.ids()) {
            match self.move_destination(id, delta) {
                Some(to) if to != root && !seen.contains(&to) => seen.push(to),
                _ => {}
            }
        }
        let stroke = egui::Stroke::new(HOVER_RING_PX, color::SELECT);
        for frame in seen {
            // Committed, or a selected frame's outline would ride the drag.
            if let Some(quad) = self.committed_quad(frame, rect, ppp) {
                painter.add(egui::Shape::closed_line(quad.to_vec(), stroke));
            }
        }
    }

    /// Where a dragged flex item will drop, dashed — the slot read off the preview
    /// ([`mastik_render::RenderOverrides::landings`]) so outline and release agree.
    fn draw_flex_landing(
        &self,
        ui: &egui::Ui,
        painter: &egui::Painter,
        rect: egui::Rect,
        ppp: f32,
        resp: &egui::Response,
    ) {
        let Drag::Move { anchor } = self.drag else {
            return;
        };
        // Only for the item the release will reorder: an item leaving its frame
        // still has a slot in the preview.
        let Some(pointer) = resp.interact_pointer_pos() else {
            return;
        };
        let shift = ui.input(|i| i.modifiers.shift);
        let (delta, _) = self.snapped_move(self.to_world(pointer, rect, ppp) - anchor, shift);
        let Some((reordered, _)) = self.flex_reorder_of(delta) else {
            return;
        };
        let (_, _, ov) = self.session.render_inputs();
        for (_, world, bx) in ov.landings().iter().filter(|(id, _, _)| *id == reordered) {
            let corners = [
                Point::new(bx.x0, bx.y0),
                Point::new(bx.x1, bx.y0),
                Point::new(bx.x1, bx.y1),
                Point::new(bx.x0, bx.y1),
                Point::new(bx.x0, bx.y0),
            ]
            .map(|c| self.to_screen(*world * c, rect, ppp));
            let stroke = egui::Stroke::new(1.5, color::SELECT);
            ui::dashed_poly(painter, &corners, stroke, ui::Dash::Outline);
        }
    }

    /// Each named area of the selected grid `id`, its name written in its top-left
    /// corner in `SELECT_DIM` at the caption size, inset 4. An area too small on
    /// screen to hold its name goes unlabelled rather than overflowing.
    #[allow(clippy::too_many_arguments)]
    fn draw_area_names(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        ppp: f32,
        id: NodeId,
        grid: &mastik_core::container::LaidGrid,
        world: Affine,
        offset: egui::Vec2,
    ) {
        const INSET: f32 = 4.0;
        let (doc, ..) = self.session.render_inputs();
        let Some(mastik_core::container::Display::Grid(g)) = doc.get(id).and_then(|n| n.display())
        else {
            return;
        };
        for area in &g.areas {
            let (Some((x0, x1)), Some((y0, y1))) = (
                grid.columns.lines_span(area.columns),
                grid.rows.lines_span(area.rows),
            ) else {
                continue;
            };
            let [a, b] = [Point::new(x0, y0), Point::new(x1, y1)]
                .map(|p| self.to_screen(world * p, rect, ppp) + offset);
            let galley = painter.layout_no_wrap(
                area.name.to_string(),
                egui::FontId::proportional(crate::ui::CAPTION_PT),
                color::SELECT_DIM,
            );
            let room = egui::Rect::from_two_pos(a, b);
            if galley.size().x + INSET * 2.0 > room.width()
                || galley.size().y + INSET * 2.0 > room.height()
            {
                continue;
            }
            painter.galley(
                room.min + egui::vec2(INSET, INSET),
                galley,
                color::SELECT_DIM,
            );
        }
    }

    /// A grid container's tracks, read-only: each edge a 1px `SELECT_DIM` line
    /// (dashed for an explicit track, dotted for implicit), each gap a
    /// [`color::GRID_GAP`] band. Not the layout grids of [`Self::draw_layout_grids`].
    ///
    /// For every selected container (from the preview,
    /// [`mastik_render::RenderOverrides::laid_grid`]) and a moved layer's container
    /// ([`mastik_core::build::drop_grid`], the grid the drop reads). Hidden with
    /// [`Self::chrome_hidden`] except under an edit hold of its own layout.
    /// Uncached, since the preview does not move the revision.
    fn draw_grid_tracks(&self, painter: &egui::Painter, rect: egui::Rect, ppp: f32) {
        if self.editing_in_place() {
            return;
        }
        let held = self.chrome_hold.holding();
        let (doc, res, ov) = self.session.render_inputs();
        let mut subjects: Vec<NodeId> = self.session.selection.ids().to_vec();
        if matches!(self.drag, Drag::Move { .. }) {
            for id in self.session.selection.ids() {
                if let Some(parent) = doc.get(*id).and_then(|n| n.parent())
                    && !subjects.contains(&parent)
                {
                    subjects.push(parent);
                }
            }
        }
        // A selected container's lines ride an Alt-drag's copy.
        let copied = self.alt_clone_offset(rect, ppp);
        for id in subjects {
            if !self.shown_visible(id) {
                continue;
            }
            // Under an edit hold, hidden only while the preview restyles this
            // container but not its layout; the hold outlives the preview.
            if held && ov.get(id).is_some_and(|o| o.display.is_none()) {
                continue;
            }
            let selected = self.session.selection.ids().contains(&id);
            let offset = match selected {
                true => copied,
                false => egui::Vec2::ZERO,
            };
            // A moved item's container is placed as committed, as the drop reads it.
            let placed = match selected {
                true => self
                    .session
                    .preview_local_box(id)
                    .zip(self.session.preview_world_transform(id)),
                false => mastik_core::local_box(doc, res, id).zip(res.world_transform(id)),
            };
            let Some((bx, world)) = placed else {
                continue;
            };
            // Culled before the layout pass, which is then saved.
            let seen = |quad: [egui::Pos2; 4]| egui::Rect::from_points(&quad).intersects(rect);
            if !seen(self.local_quad(bx, world, rect, ppp).map(|p| p + offset)) {
                continue;
            }
            let grid = match selected {
                true => ov.laid_grid(doc, res, id),
                false => mastik_core::build::drop_grid(doc, res, id),
            };
            let Some(grid) = grid else {
                continue;
            };
            #[cfg(test)]
            GRIDS_LAID.with(|n| n.set(n.get() + 1));
            let lines = Self::track_lines(&grid, bx);
            for band in lines.gaps {
                let quad = self.local_quad(band, world, rect, ppp).map(|p| p + offset);
                if !seen(quad) {
                    continue;
                }
                painter.add(egui::Shape::convex_polygon(
                    quad.to_vec(),
                    color::GRID_GAP,
                    egui::Stroke::NONE,
                ));
            }
            let stroke = egui::Stroke::new(1.0, color::SELECT_DIM);
            for (a, b, explicit) in lines.lines {
                let [a, b] = [a, b].map(|p| self.to_screen(world * p, rect, ppp) + offset);
                // An implicit track's line is dotted, finer than any dash, so it
                // reads as less than the lines the person wrote.
                let (dash, gap) = match explicit {
                    true => ui::Dash::Outline.on_off(),
                    false => (1.5, 2.5),
                };
                if let Some(ends) = Self::dashed_in_view(a, b, rect, dash + gap) {
                    painter.extend(egui::Shape::dashed_line(&ends, stroke, dash, gap));
                }
            }
            if selected {
                self.draw_area_names(painter, rect, ppp, id, &grid, world, offset);
            }
        }
    }

    /// A laid grid's lines and gaps in the container's own space: every track edge
    /// once, across the other axis's run of tracks (`bx` where that axis has none),
    /// marked `true` where an **explicit** track has it; and every space between
    /// neighbouring tracks as a band. Coinciding edges merge.
    fn track_lines(grid: &mastik_core::container::LaidGrid, bx: KRect) -> TrackLines {
        use mastik_core::container::LaidTracks;
        let run = |t: &LaidTracks, lo: f64, hi: f64| match (t.spans.first(), t.spans.last()) {
            (Some(first), Some(last)) => (first.0, last.1),
            _ => (lo, hi),
        };
        // The spans are in order, so an edge can only coincide with the last one.
        let edges = |t: &LaidTracks| {
            let first = usize::from(t.before);
            let explicit = first..first + usize::from(t.explicit);
            let mut out: Vec<(f64, bool)> = Vec::new();
            for (i, (a, b)) in t.spans.iter().enumerate() {
                for v in [*a, *b] {
                    match out.last_mut().filter(|(w, _)| (w - v).abs() < 1e-6) {
                        Some(edge) => edge.1 |= explicit.contains(&i),
                        None => out.push((v, explicit.contains(&i))),
                    }
                }
            }
            out
        };
        let gaps = |t: &LaidTracks| -> Vec<(f64, f64)> {
            t.spans
                .windows(2)
                .filter(|w| w[1].0 > w[0].1 + 1e-6)
                .map(|w| (w[0].1, w[1].0))
                .collect()
        };
        let (y0, y1) = run(&grid.rows, bx.y0, bx.y1);
        let (x0, x1) = run(&grid.columns, bx.x0, bx.x1);
        let mut out = TrackLines::default();
        for (x, explicit) in edges(&grid.columns) {
            out.lines
                .push((Point::new(x, y0), Point::new(x, y1), explicit));
        }
        for (y, explicit) in edges(&grid.rows) {
            out.lines
                .push((Point::new(x0, y), Point::new(x1, y), explicit));
        }
        out.gaps.extend(
            gaps(&grid.columns)
                .into_iter()
                .map(|(a, b)| KRect::new(a, y0, b, y1)),
        );
        out.gaps.extend(
            gaps(&grid.rows)
                .into_iter()
                .map(|(a, b)| KRect::new(x0, a, x1, b)),
        );
        out
    }

    /// The part of the screen segment `a`→`b` worth dashing in `view`: cut to the
    /// view grown by one dash `period`, its start pulled back to a whole number of
    /// periods from `a` so the pattern holds still under a pan. `None` where the
    /// segment misses. `dashed_line` emits a segment per dash, so an uncut line
    /// costs its screen length.
    fn dashed_in_view(
        a: egui::Pos2,
        b: egui::Pos2,
        view: egui::Rect,
        period: f32,
    ) -> Option<[egui::Pos2; 2]> {
        let (t0, t1) = Self::clip_segment(a, b, view.expand(period))?;
        let d = b - a;
        let length = d.length();
        if length <= 0.0 {
            return Some([a, b]);
        }
        let start = (t0 * length / period).floor() * period / length;
        Some([a + d * start, a + d * t1])
    }

    /// [`Self::dashed_in_view`] for a polyline: the runs of `pts` worth dashing or
    /// dotting in `view`, each cut to the view grown by one `period` and starting a
    /// whole number of periods along the line from its first point. `dashed_line`
    /// and `dotted_line` start their pattern at a run's start, so the runs draw what
    /// the whole line would, and it holds still under a pan.
    pub(crate) fn polyline_in_view(
        pts: &[egui::Pos2],
        view: egui::Rect,
        period: f32,
    ) -> Vec<Vec<egui::Pos2>> {
        let view = view.expand(period);
        // The length along the line at each point.
        let mut along = Vec::with_capacity(pts.len());
        let mut sum = 0.0_f32;
        for (i, p) in pts.iter().enumerate() {
            if i > 0 {
                sum += (*p - pts[i - 1]).length();
            }
            along.push(sum);
        }
        // The point `s` along the line, on or before segment `i`.
        let at = |s: f32, i: usize| {
            let k = (0..=i).rev().find(|k| along[*k] <= s).unwrap_or(0);
            let len = along[k + 1] - along[k];
            let f = if len > 0.0 { (s - along[k]) / len } else { 0.0 };
            (k, pts[k] + (pts[k + 1] - pts[k]) * f)
        };
        let mut runs = Vec::new();
        let mut run: Vec<egui::Pos2> = Vec::new();
        for i in 0..pts.len().saturating_sub(1) {
            let (a, b) = (pts[i], pts[i + 1]);
            let Some((t0, t1)) = Self::clip_segment(a, b, view) else {
                if !run.is_empty() {
                    runs.push(std::mem::take(&mut run));
                }
                continue;
            };
            if run.is_empty() {
                let s = along[i] + t0 * (along[i + 1] - along[i]);
                let (k, start) = at((s / period).floor() * period, i);
                run.push(start);
                run.extend_from_slice(&pts[k + 1..=i]);
            }
            if t1 < 1.0 {
                run.push(a + (b - a) * t1);
                runs.push(std::mem::take(&mut run));
            } else {
                run.push(b);
            }
        }
        if !run.is_empty() {
            runs.push(run);
        }
        runs
    }

    /// Liang–Barsky: the parameters along `a`→`b` at which it enters and leaves
    /// `view`, `None` where it misses.
    fn clip_segment(a: egui::Pos2, b: egui::Pos2, view: egui::Rect) -> Option<(f32, f32)> {
        let d = b - a;
        let (mut t0, mut t1) = (0.0_f32, 1.0_f32);
        for (p, q) in [
            (-d.x, a.x - view.min.x),
            (d.x, view.max.x - a.x),
            (-d.y, a.y - view.min.y),
            (d.y, view.max.y - a.y),
        ] {
            if p == 0.0 {
                if q < 0.0 {
                    return None;
                }
            } else if p < 0.0 {
                t0 = t0.max(q / p);
            } else {
                t1 = t1.min(q / p);
            }
        }
        (t0 <= t1).then_some((t0, t1))
    }

    /// The selection outline for `id`, from the **preview** layer so it tracks a
    /// gesture.
    pub(crate) fn selection_quad(
        &self,
        id: NodeId,
        rect: egui::Rect,
        ppp: f32,
    ) -> Option<[egui::Pos2; 4]> {
        self.quad_of(id, rect, ppp, true)
    }

    /// The same outline from the **committed** document, ignoring any gesture in
    /// flight.
    fn committed_quad(&self, id: NodeId, rect: egui::Rect, ppp: f32) -> Option<[egui::Pos2; 4]> {
        self.quad_of(id, rect, ppp, false)
    }

    /// A node's own box as four screen points, clockwise from its local
    /// top-left. Works for any node, selected or not, and for containers.
    fn quad_of(
        &self,
        id: NodeId,
        rect: egui::Rect,
        ppp: f32,
        preview: bool,
    ) -> Option<[egui::Pos2; 4]> {
        let local = match preview {
            true => self.session.preview_local_box(id)?,
            false => mastik_core::local_box(&self.session.doc, &self.session.resolved, id)?,
        };
        let world = match preview {
            true => self.session.preview_world_transform(id)?,
            false => self.session.resolved.world_transform(id)?,
        };
        Some(self.local_quad(local, world, rect, ppp))
    }

    /// A local-space rectangle through its world transform as four screen points,
    /// clockwise from the top-left; a rotated one stays a rotated quad.
    pub(crate) fn local_quad(
        &self,
        local: KRect,
        world: Affine,
        rect: egui::Rect,
        ppp: f32,
    ) -> [egui::Pos2; 4] {
        [
            (local.min_x(), local.min_y()),
            (local.max_x(), local.min_y()),
            (local.max_x(), local.max_y()),
            (local.min_x(), local.max_y()),
        ]
        .map(|(x, y)| self.to_screen(world * Point::new(x, y), rect, ppp))
    }

    /// The two ends of the selected line, in screen space — the chrome and the grab
    /// targets that replace a box for this one kind ([`lone_line`] says which).
    fn line_ends(&self, rect: egui::Rect, ppp: f32) -> Option<(NodeId, egui::Pos2, egui::Pos2)> {
        // The gradient's handles stand in for the line's, as for the box's.
        if self.gradient_handles_up() {
            return None;
        }
        let (id, end) = lone_line(&self.session)?;
        let world = self.session.preview_world_transform(id)?;
        Some((
            id,
            self.to_screen(world * Point::ZERO, rect, ppp),
            self.to_screen(world * end, rect, ppp),
        ))
    }

    /// The selected railed text node and the screen point its type starts at,
    /// where the *slide along the rail* handle sits. Read from the preview layout;
    /// the gesture's arithmetic reads the committed one ([`Drag::RailOffset`]).
    fn rail_handle(&self, rect: egui::Rect, ppp: f32) -> Option<(NodeId, egui::Pos2)> {
        let id = self.session.selection.single()?;
        let layout = self.session.preview_text_layout(id)?;
        let at = layout.warp.as_ref()?.start_point()?;
        let world = self.session.preview_world_transform(id)?;
        Some((id, self.to_screen(world * at, rect, ppp)))
    }

    /// Whether `screen` is grabbing that handle.
    fn grab_rail_handle(&self, screen: egui::Pos2, rect: egui::Rect, ppp: f32) -> Option<NodeId> {
        // Refused on a locked selection, as the box handles are, and under the
        // gradient's handles.
        if self.selection_locked() || self.gradient_handles_up() {
            return None;
        }
        let (id, at) = self.rail_handle(rect, ppp)?;
        (at.distance(screen) <= HANDLE_PICK_PX).then_some(id)
    }

    /// The transaction sliding `id`'s type along its rail so its start follows
    /// `world`: `committed + nearest / len`. Read from `Resolved`, which a preview
    /// does not touch, or the gesture would be fed its own output. On a closed rail
    /// one drag goes at most half way round.
    fn rail_offset_tx(&self, id: NodeId, world: Point) -> Transaction {
        let Some(NodeKind::Text { on_path_offset, .. }) =
            self.session.doc.get(id).map(|n| n.kind())
        else {
            return Transaction(vec![]);
        };
        let Some(layout) = self.session.resolved.text_layout(id) else {
            return Transaction(vec![]);
        };
        let (Some(warp), Some(node_world)) = (
            layout.warp.as_ref(),
            self.session.resolved.world_transform(id),
        ) else {
            return Transaction(vec![]);
        };
        let len = warp.length();
        if len <= 0.0 {
            return Transaction(vec![]);
        }
        let along = warp.nearest(node_world.inverse() * world).0;
        let offset = on_path_offset + along / len;
        // One lap on a closed rail, since `startOffset` need not wrap a negative.
        let offset = match warp.is_closed() {
            true => offset.rem_euclid(1.0),
            false => offset,
        };
        Transaction(vec![Operation::SetGeometry {
            id,
            geometry: mastik_core::GeometryPatch::TextPathOffset(offset),
        }])
    }

    /// Which end of the selected line `screen` is grabbing, if either; the nearer
    /// wins on a short line.
    fn grab_line_end(&self, screen: egui::Pos2, rect: egui::Rect, ppp: f32) -> Option<LineEnd> {
        // A line's endpoints are its handles: refused on a locked selection.
        if self.selection_locked() {
            return None;
        }
        let (_, start, end) = self.line_ends(rect, ppp)?;
        [(LineEnd::Start, start), (LineEnd::End, end)]
            .into_iter()
            .map(|(which, at)| (which, at.distance(screen)))
            .filter(|(_, d)| *d <= HANDLE_PICK_PX)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(which, _)| which)
    }

    /// The oriented box a **multi-selection's** chrome sits on: its frame transform
    /// and its extent in that frame's axes, shared by the handles and the size pill.
    ///
    /// Over the members' geometry quads, not ink bounds: a quad transforms
    /// exactly, so with `frame = G · F` the gesture cancels
    /// (`frame⁻¹ · (G · Wᵢ) = F⁻¹ · Wᵢ`) and the box does not grow as the set turns.
    fn selection_frame_box(&self) -> Option<(Affine, KRect)> {
        let frame = self.selection_frame();
        let extent = self.selection_frame_extent(frame, |id| {
            Some((
                self.session.preview_local_box(id)?,
                self.session.preview_world_transform(id)?,
            ))
        })?;
        Some((frame, extent))
    }

    /// A multi-selection's frame transform: the stored orientation with the gesture
    /// in flight composed on top — the one place those are combined.
    fn selection_frame(&self) -> Affine {
        self.drag.selection_frame().unwrap_or(Affine::IDENTITY) * self.session.selection.frame()
    }

    /// The selection's extent in `frame`'s axes over the members' **quads** from
    /// `quad`. The chrome passes the preview tree, the resize the committed one
    /// as the playhead poses it, never the gesture's preview, or a scaled box
    /// compounds.
    fn selection_frame_extent(
        &self,
        frame: Affine,
        quad: impl Fn(NodeId) -> Option<(KRect, Affine)>,
    ) -> Option<KRect> {
        let inv = frame.inverse();
        let mut out: Option<KRect> = None;
        for id in self.session.selection.ids() {
            // A member with no box (an empty group) contributes nothing.
            let Some((local, world)) = quad(*id) else {
                continue;
            };
            let m = inv * world;
            for (x, y) in [
                (local.x0, local.y0),
                (local.x1, local.y0),
                (local.x1, local.y1),
                (local.x0, local.y1),
            ] {
                let p = m * Point::new(x, y);
                let cell = KRect::new(p.x, p.y, p.x, p.y);
                out = Some(match out {
                    Some(b) => b.union(cell),
                    None => cell,
                });
            }
        }
        out
    }

    /// The box a multi-selection **resizes** about: the handles' oriented box off
    /// the committed tree. `None` means nothing contributed.
    fn selection_resize_box(&self) -> Option<tools::SelectionBox> {
        self.selection_resize_box_in(&self.session.doc, &self.session.resolved)
    }

    /// [`Self::selection_resize_box`] off `doc` and `res`: the drawn document
    /// inside `EditorSession::as_drawn`, where a Motion-mode gesture measures.
    pub(crate) fn selection_resize_box_in(
        &self,
        doc: &Document,
        res: &Resolved,
    ) -> Option<tools::SelectionBox> {
        let frame = self.session.selection.frame();
        let extent = self.selection_frame_extent(frame, |id| {
            Some((
                mastik_core::local_box(doc, res, id)?,
                res.world_transform(id)?,
            ))
        })?;
        Some(tools::SelectionBox { frame, extent })
    }

    /// A multi-selection's placed transform origin in world space, off the
    /// committed tree, for the verbs that turn or mirror the set about it; `None`
    /// while it sits on the centre or one layer is selected.
    pub(crate) fn selection_pivot_world(&self) -> Option<Point> {
        self.selection_pivot_world_in(&self.session.doc, &self.session.resolved)
    }

    /// [`Self::selection_pivot_world`] off `doc` and `res`.
    pub(crate) fn selection_pivot_world_in(&self, doc: &Document, res: &Resolved) -> Option<Point> {
        let f = self.session.selection.pivot()?;
        let b = self.selection_resize_box_in(doc, res)?;
        Some(b.frame * fraction_in(b.extent, f))
    }

    /// Hold a multi-selection's placed origin on the world point `at` after a
    /// commit turned or mirrored the set about it: a mirror reverses the box
    /// around the origin, so the fraction it was stored as names another point.
    pub(crate) fn keep_selection_pivot(&mut self, at: Point) {
        if let Some(b) = self.selection_resize_box() {
            self.keep_selection_pivot_on(at, b);
        }
    }

    /// [`Self::keep_selection_pivot`] against the box `b`, for a mirror worked
    /// out on the drawn document, whose origin is a drawn point.
    pub(crate) fn keep_selection_pivot_on(&mut self, at: Point, b: tools::SelectionBox) {
        let local = b.frame.inverse() * at;
        let axis = |v: f64, min: f64, extent: f64| match extent > ORIGIN_MIN_EXTENT {
            true => (v - min) / extent,
            false => 0.5,
        };
        let f = Vec2::new(
            axis(local.x, b.extent.x0, b.extent.width()),
            axis(local.y, b.extent.y0, b.extent.height()),
        );
        let centred = (f - Vec2::new(0.5, 0.5)).hypot() < 1e-9;
        self.session.selection.set_pivot((!centred).then_some(f));
    }

    /// The set's frame and placed origin as they are, for [`Self::note_selection_turn`]
    /// once a turn or mirror has committed.
    pub(crate) fn selection_turn_state(&self) -> (Affine, Option<Vec2>) {
        let s = &self.session.selection;
        (s.frame(), s.pivot())
    }

    /// File the frame and origin the step just committed left against that step,
    /// so its undo and redo put them back (`Selection::rewind_turn`).
    pub(crate) fn note_selection_turn(&mut self, before: (Affine, Option<Vec2>)) {
        if let Some(serial) = self.session.history.current() {
            self.session.selection.note_turn(serial, before);
        }
    }

    /// The transform box for the selection: one layer's rotated box, or the
    /// **oriented** box over a set, from the preview. A lone line has none
    /// ([`Self::line_ends`] replaces it), refused on the kind ([`lone_line`]) so it
    /// cannot fail open.
    fn selection_handles(&self, rect: egui::Rect, ppp: f32) -> Option<Handles> {
        // The box steps aside for the gradient's handles: hidden handles that still
        // armed would resize from under them.
        if lone_line(&self.session).is_some() || self.gradient_handles_up() {
            return None;
        }
        let (target, box_, world, local_pivot) = match self.session.selection.ids() {
            [] => return None,
            // One `preview_local_box` walk, reused by `preview_pivot_in`.
            [id] => {
                let box_ = self.session.preview_local_box(*id)?;
                (
                    Target::Layer(*id),
                    box_,
                    self.session.preview_world_transform(*id)?,
                    self.session.preview_pivot_in(*id, box_),
                )
            }
            many => {
                // Carried by the frame's transform, never a re-union of upright
                // bounds, which would re-shape as the set shears or turns.
                let _ = many;
                let (frame, box_) = self.selection_frame_box()?;
                let placed = self.session.selection.pivot().map(|f| fraction_in(box_, f));
                (Target::Selection, box_, frame, placed)
            }
        };
        let at = |h: Handle| {
            let (ux, uy) = h.unit();
            world
                * Point::new(
                    box_.min_x() + box_.width() * ux,
                    box_.min_y() + box_.height() * uy,
                )
        };
        Some(Handles {
            target,
            pivot: world * local_pivot.unwrap_or_else(|| box_.center()),
            world,
            corners: Handle::CORNERS.map(|h| (h, self.to_screen(at(h), rect, ppp))),
            locked: self.selection_locked(),
        })
    }

    /// Whether the selection holds an effectively locked layer, which refuses its
    /// handles, a move and its spacing bands. The keyboard nudge does not ask.
    pub(crate) fn selection_locked(&self) -> bool {
        let doc = &self.session.doc;
        self.session
            .selection
            .ids()
            .iter()
            .any(|id| mastik_core::is_effectively_locked(doc, *id))
    }

    fn draw_canvas(
        &mut self,
        ui: &mut egui::Ui,
        painter: &egui::Painter,
        rect: egui::Rect,
        ppp: f32,
        resp: &egui::Response,
    ) {
        // The mode's own artwork, re-installed every frame, downstream of every way
        // the state can change; before `render_inputs` takes the borrow.
        let ghost = self.image_ghost().or_else(|| self.overlay_ghost());
        self.session.set_chrome_ghost(ghost);
        let onion = self.onion_now();
        self.session.set_onion(onion.0, onion.1);
        let ink = self
            .outline_view
            .then(|| outline_ink(self.session.preview_ground()));
        self.session.set_outline(ink);
        self.session.set_level_of_detail(true);

        // Pixel preview draws through the same path at one unit a pixel. It yields to
        // the eyedropper, which samples the canvas texture at device pixels.
        let preview = (self.pixel_preview && self.dropper_armed().is_none())
            .then(|| pixel_preview(&self.session.camera, self.canvas_px))
            .flatten();
        // Split the borrow so the read-only inputs and the mutable renderer coexist.
        let (camera, px) =
            preview.map_or((self.session.camera, self.canvas_px), |(c, s, _)| (c, s));
        let backdrop = self.session.preview_ground();
        let page = self.session.page;
        let stamps = (
            self.session.revision(),
            self.session.drawn(),
            self.session.shaped(),
        );
        let vision = self.vision_region(&camera, px);
        // The adaptive grid is shaded at device pixels, so never into pixel
        // preview's enlarged texture; a compare shows no grid.
        let lattice = (self.prefs.canvas.grid_adaptive
            && preview.is_none()
            && !self.peeking
            && self.session.compare.is_none())
        .then(|| self.grid_placed(rect, ppp))
        .flatten()
        .map(|p| p.lattice);
        let mut grid_shaded = false;
        // One clock for every moving picture: two copies of a GIF stay in step.
        let time = (!self.pause_animations).then(|| ui.input(|i| i.time));
        let pass = ui.ctx().cumulative_pass_nr();
        let held = (self.poster_hold.as_ref())
            .filter(|(_, at)| at + 1 >= pass)
            .map(|(id, _)| id.clone());
        self.canvas.images_mut().hold(held);
        self.canvas.images_mut().set_time(time);
        let (doc, res, overrides) = self.session.render_inputs();
        let ink = self.session.ink();
        let drawn = self.canvas.render(
            doc, res, overrides, stamps, ink, &camera, px, backdrop, page,
        );
        if let Some(tex) = drawn.map(|t| self.canvas.seen_through(t, vision)) {
            let shaded = lattice.and_then(|l| self.canvas.shade_grid(tex, &l));
            grid_shaded = shaded.is_some();
            let tex = shaded.unwrap_or(tex);
            let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
            match preview {
                // Enlarged over the canvas and cut to it; the texture is registered
                // with nearest sampling, which gives the hard pixel edges.
                Some((_, _, placed)) => {
                    let at = |x: f64, y: f64| rect.min + egui::vec2(x as f32, y as f32) / ppp;
                    let over = egui::Rect::from_min_max(
                        at(placed.x0, placed.y0),
                        at(placed.x1, placed.y1),
                    );
                    painter
                        .with_clip_rect(painter.clip_rect().intersect(rect))
                        .image(tex, over, uv, egui::Color32::WHITE);
                }
                None => {
                    painter.image(tex, rect, uv, egui::Color32::WHITE);
                }
            }
        }
        // An adjusted picture is showing a preview: ask for the frame that
        // promotes it, or the soft picture stays until the pointer moves.
        if self.canvas.images().wants_frame() {
            ui.ctx().request_repaint();
        }
        // A moving picture on show is owed its next frame, and only then.
        if let Some(due) = self.canvas.images().next_frame_in() {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(due.max(0.0)));
        }
        // The eyedropper reads what was just drawn.
        if self.dropper_frame(ui, resp, rect, ppp) {
            ui.ctx().request_repaint();
        }

        // A peek shows the artwork and the ruler bars, which frame it, and nothing
        // drawn over it.
        if self.peeking {
            self.draw_rulers_and_guides(painter, rect, ppp, None);
            return;
        }

        // A compare draws its own chrome and none of the editing's.
        if self.session.compare.is_some() {
            self.paint_compare(ui, painter, rect, ppp);
            return;
        }

        // Overlays in paint order: the pixel grid over the artwork (already in the
        // texture when shaded), then labels and tracks under everything that
        // answers the pointer, then hover under the selection chrome.
        if !grid_shaded {
            self.draw_pixel_grid(painter, rect, ppp);
        }

        self.draw_layout_grids(painter, rect, ppp);

        self.draw_frame_labels(ui, painter, rect, ppp);

        self.draw_component_chrome(painter, rect, ppp);

        self.draw_grid_tracks(painter, rect, ppp);
        // A dialog or popup over the canvas keeps the pointer from these.
        let over = resp.contains_pointer();
        self.draw_spacing_bands(painter, rect, ppp, over);
        self.draw_loose_spacing(painter, rect, ppp, over);
        self.draw_repeat_gaps(painter, rect, ppp);
        self.draw_shape_handles(painter, rect, ppp);
        self.draw_warp(painter, rect, ppp);
        self.draw_blend_spine(painter, rect, ppp, resp);
        self.draw_scroll_view(painter, rect, ppp);
        self.draw_pattern_pick(painter, rect, ppp, resp);
        self.draw_brush_path(painter, rect, ppp, resp);

        // Before the hover outline, which rings the layer whose link dots show.
        self.note_link_hover(ui, rect, ppp, resp);
        self.draw_hover_outline(ui, painter, rect, ppp, resp);
        self.draw_slices(ui, painter, rect, ppp, resp);
        self.draw_panel_hover(painter, rect, ppp);
        self.draw_assistant_marks(painter, rect, ppp);

        self.draw_frame_drop_outline(ui, painter, rect, ppp, resp);
        self.draw_flex_landing(ui, painter, rect, ppp, resp);

        // During an Alt-drag, a dim outline of the original under the ghost copy.
        if self.alt_clone.is_some() {
            let staying = egui::Stroke::new(1.0, color::SELECT_DIM);
            for id in self.session.selection.ids() {
                if let Some(quad) = self.committed_quad(*id, rect, ppp) {
                    painter.add(egui::Shape::closed_line(quad.to_vec(), staying));
                }
            }
        }

        // Selection outlines from the preview; `chrome_hidden` covers this down to
        // the size badge, a set's `+` excepted.
        let offset = self.alt_clone_offset(rect, ppp);
        let stroke = egui::Stroke::new(1.2, color::SELECT);
        let chrome = !self.chrome_hidden();

        // Text line box, rail, then baselines, under the box and handles.
        if chrome {
            self.draw_text_line_boxes(painter, rect, ppp, offset);
            self.draw_text_rails(painter, rect, ppp, offset);
            self.draw_text_baselines(painter, rect, ppp, offset);
        }
        // A lone line is outlined along itself, never boxed; the kind is asked
        // separately, so a failed transform lookup draws nothing rather than a box.
        let lone = lone_line(&self.session).is_some();
        match self.line_ends(rect, ppp).filter(|_| chrome) {
            Some((_, a, b)) => {
                painter.line_segment([a + offset, b + offset], stroke);
                for at in [a, b] {
                    painter.rect_stroke(
                        egui::Rect::from_center_size(at + offset, egui::Vec2::splat(HANDLE_PX)),
                        egui::CornerRadius::ZERO,
                        egui::Stroke::new(HANDLE_STROKE_PX, color::SELECT),
                        egui::StrokeKind::Middle,
                    );
                }
            }
            // The shape builder draws its faces over the shapes; their own boxes on
            // top would bury the face under the pointer.
            None if chrome && !lone && self.tool != Tool::ShapeBuilder => {
                for id in self.session.selection.ids() {
                    if let Some(quad) = self.selection_quad(*id, rect, ppp) {
                        // Each box in its own layer's hue.
                        let hue = chrome_hue(&self.session.doc, *id);
                        painter.add(egui::Shape::closed_line(
                            quad.map(|p| p + offset).to_vec(),
                            egui::Stroke {
                                color: hue,
                                ..stroke
                            },
                        ));
                    }
                }
            }
            None => {}
        }

        // Where the Align card's visual centres would land, over the boxes and
        // under the handles.
        if chrome && self.visual_marks_shown() {
            for at in self.visual_centre_marks() {
                paint_visual_centre(painter, self.to_screen(at, rect, ppp) + offset);
            }
        }

        // The rail handle: a filled dot where the type starts.
        if chrome
            && self.mode == Mode::Normal
            && let Some((_, at)) = self.rail_handle(rect, ppp)
        {
            painter.circle_filled(at + offset, HANDLE_PX * 0.5, color::SELECT);
        }

        // Transform handles (not while editing text): hollow, so the corner shows.
        if self.mode == Mode::Normal
            && chrome
            && let Some(h) = self.selection_handles(rect, ppp)
        {
            // A multi-selection's box, dimmer than the members' own outlines. The
            // shape builder keeps only this box, as the bound of what it cuts: every
            // press there builds, so the handles would offer what it never does.
            let hue = self.selection_hue();
            let building = self.tool == Tool::ShapeBuilder;
            if h.target == Target::Selection || building {
                let quad: Vec<egui::Pos2> = h.corners.iter().map(|(_, p)| *p + offset).collect();
                let dim = if hue == color::COMPONENT {
                    color::COMPONENT_DIM
                } else {
                    color::SELECT_DIM
                };
                painter.add(egui::Shape::closed_line(quad, egui::Stroke::new(1.0, dim)));
            }
            for (_, pos) in h.corners.iter().filter(|_| !building) {
                painter.rect_stroke(
                    egui::Rect::from_center_size(*pos + offset, egui::Vec2::splat(HANDLE_PX)),
                    egui::CornerRadius::ZERO,
                    egui::Stroke::new(HANDLE_STROKE_PX, hue),
                    egui::StrokeKind::Middle,
                );
            }
        }

        // The key layer, over the selection boxes.
        self.draw_key_outline(painter, rect, ppp);

        // The prototype's connectors and link dots, while prototype mode is on.
        if chrome && self.mode == Mode::Normal {
            self.draw_prototype_links(ui, painter, rect, ppp);
            // Annotated layers' marks, their notes on hover.
            self.draw_annotation_marks(ui, painter, rect, ppp, resp);
        }

        // Not under `chrome`: its hit route (`set_plus_at`) works either way.
        self.draw_set_plus(painter, rect, ppp);

        if self.mode == Mode::Normal && chrome {
            self.draw_pivot(ui, painter, rect, ppp, resp);
        }

        // One readout under the selection: a create drag's size, else the origin
        // fields while the crosshair is armed over a layer or a set, else the size
        // badge.
        if self.mode == Mode::Normal && chrome {
            let armed = self.show_pivot && !self.session.selection.is_empty();
            if matches!(self.drag, Drag::Create { .. }) {
                let _ = self.draw_create_badge(ui, painter, rect, ppp, resp);
            } else if armed {
                let _ = self.origin_fields(ui, rect, ppp);
            } else if self.show_size_badge {
                let _ = self.draw_size_badge(painter, rect, ppp, offset);
            }
        }

        // Outside the `chrome` guard: the chrome is hidden for that whole mode.
        let _ = self.crop_exit_pill(ui, rect, ppp);

        // Over the selection chrome, so no hairline crosses the number.
        self.draw_measures(ui, painter, rect, ppp, resp);

        // The bar's leap labels, over everything a layer wears.
        let pointed = self
            .command_bar
            .as_ref()
            .and_then(|_| self.pointed_at(ui, rect, ppp, resp));
        self.draw_line_references(painter, rect, ppp);
        self.draw_leap_labels(painter, rect, ppp, pointed);

        // Snap lines for the live gesture; the pen's come from the hover position,
        // from before its first anchor too.
        let pen_hover = self.pen.is_some() || self.tool == Tool::Pen;
        if let Some(p) = resp
            .interact_pointer_pos()
            .or_else(|| resp.hover_pos().filter(|_| pen_hover))
        {
            let world = self.to_world(p, rect, ppp);
            let (shift, ctrl) =
                ui.input(|i| (i.modifiers.shift, i.modifiers.ctrl || i.modifiers.command));
            // `snap::Marks` for every arm (only a move makes gaps).
            let marks: snap::Marks = match &self.drag {
                Drag::Move { anchor } => self.snapped_move(world - *anchor, shift).1,
                Drag::Resize { target, handle } => {
                    self.snapped_resize(*target, *handle, world).1.into()
                }
                Drag::Points { id, grab, anchor } => {
                    let base = self.anchor_position(*id, *anchor);
                    self.snapped_point(*id, base, Some(*anchor), world - *grab, shift)
                        .1
                }
                // A bend moves control points, which nothing snaps.
                Drag::Segment { id, at, t, grab } if !ctrl => {
                    let base = self.segment_position(*id, *at, *t);
                    self.snapped_point(*id, base, None, world - *grab, shift).1
                }
                Drag::PointBox {
                    id, handle, grab, ..
                } => self.snapped_point_box(*id, *handle, *grab, world).1.into(),
                Drag::LineEnd { id, which } => self.line_end_marks(*id, *which, world, shift),
                Drag::OverlayAt { grab, from, .. } => {
                    self.snapped_overlay(*from, *grab, world, shift).1
                }
                Drag::ProtoMark {
                    mark, grab, from, ..
                } => {
                    let alt = ui.input(|i| i.modifiers.alt);
                    self.moved_proto_mark(*mark, *grab, *from, world, shift, alt)
                        .1
                }
                _ if pen_hover => self.pen_point(world, shift).1,
                _ => snap::Marks::default(),
            };
            // A snap's guide is a distance shown, so it wears the measure's hue.
            let guide_stroke = egui::Stroke::new(1.0, color::MEASURE);
            for g in marks.guides {
                let (a, b) = match g.axis {
                    Axis::Vertical => (Point::new(g.at, g.from), Point::new(g.at, g.to)),
                    Axis::Horizontal => (Point::new(g.from, g.at), Point::new(g.to, g.at)),
                };
                painter.line_segment(
                    [self.to_screen(a, rect, ppp), self.to_screen(b, rect, ppp)],
                    guide_stroke,
                );
            }
            // The gaps an equal-spacing snap made, drawn as Alt-hover measures.
            for m in marks.gaps {
                self.draw_measure(painter, rect, ppp, m);
            }
            if let Some(p) = marks.point {
                let at = self.to_screen(p.at, rect, ppp);
                let cross = p.kind == snap::PointKind::Intersection;
                draw_snap_target(painter, at, p.kind.label(), cross);
            }
            if let Some(h) = marks.hint {
                draw_snap_hint(painter, self.to_screen(h.at, rect, ppp));
            }
            if shift && let Drag::Handle { id, at, .. } = self.drag {
                self.draw_handle_step(painter, rect, ppp, id, at, world);
            }
        }

        // The points the Clean up card's shown row would take away, in the snaps' red.
        for p in self.cleanup_dropping() {
            painter.circle_filled(
                self.to_screen(*p, rect, ppp),
                DROPPING_DOT_PX,
                color::MEASURE,
            );
        }
        // The points the Distort card's shown row would add, hollow in the selection's
        // blue, as Clean up marks the ones it would drop.
        for p in self.distort_adding() {
            painter.circle_stroke(
                self.to_screen(*p, rect, ppp),
                DROPPING_DOT_PX,
                egui::Stroke::new(1.0, color::SELECT),
            );
        }

        // As chrome, since the renderer's ghost can be culled with the root.
        if let Some(area) = self.create_outline_box(ui, rect, ppp, resp) {
            painter.rect_stroke(
                self.world_rect_to_screen(area, rect, ppp),
                egui::CornerRadius::ZERO,
                egui::Stroke::new(1.5, color::SELECT),
                egui::StrokeKind::Middle,
            );
        }

        if let Drag::Marquee {
            lasso: Some(trail), ..
        } = &self.drag
            && let Some(p) = resp.interact_pointer_pos()
        {
            self.draw_lasso(painter, rect, ppp, trail, self.to_world(p, rect, ppp));
        } else if let Drag::Marquee { origin, .. } = &self.drag
            && let Some(p) = resp.interact_pointer_pos()
        {
            let end = self.to_world(p, rect, ppp);
            let area = KRect::new(
                origin.x.min(end.x),
                origin.y.min(end.y),
                origin.x.max(end.x),
                origin.y.max(end.y),
            );
            let r = self.world_rect_to_screen(area, rect, ppp);
            painter.rect_filled(r, egui::CornerRadius::ZERO, color::MARQUEE_FILL);
            painter.rect_stroke(
                r,
                egui::CornerRadius::ZERO,
                egui::Stroke::new(1.0, color::SELECT),
                egui::StrokeKind::Middle,
            );
        }
        // The in-progress pen path, drawn as the stroke it will become.
        if let Some(pen) = &self.pen {
            let ink = color_to_egui(PEN_STROKE_COLOR);
            let width = (PEN_STROKE_WIDTH * self.session.camera.zoom) as f32 / ppp;
            let seg = egui::Stroke::new(width.max(1.0), ink);
            let outline = tools::pen_outline(&pen.anchors, false);
            // One polyline, or a thick stroke shows notches at butt ends.
            for sub in self.flatten_to_screen(&outline, rect, ppp) {
                painter.add(sub.stroked(seg));
            }

            // The segment the next click would add, at half opacity, to where the
            // anchor would land, or to the first anchor when closing. None while
            // Ctrl holds the run's points: no press places one.
            let (held, ctrl) =
                ui.input(|i| (i.modifiers.shift, i.modifiers.ctrl || i.modifiers.command));
            let holding = self.pen_holds_points(ctrl);
            let pointer = resp
                .hover_pos()
                .filter(|_| !holding)
                .map(|h| self.pen_point(self.to_world(h, rect, ppp), held).0);
            let closing = pointer.and_then(|w| {
                tools::pen_close_snap(
                    &pen.anchors,
                    w,
                    self.points_per_world(),
                    f64::from(PEN_PICK_PX),
                )
            });
            if let (Some(last), Some(to)) = (pen.anchors.last(), closing.or(pointer)) {
                let pending = tools::pen_outline(&[*last, PenAnchor::corner(to)], false);
                let ghost = egui::Stroke::new(seg.width, ink.gamma_multiply(0.45));
                for sub in self.flatten_to_screen(&pending, rect, ppp) {
                    painter.add(sub.stroked(ghost));
                }
            }

            // The handles of the anchor being shaped, or of every anchor while Ctrl
            // holds the points, so each can be taken.
            let shown = match holding {
                true => &pen.anchors[..],
                false => &pen.anchors[pen.anchors.len().saturating_sub(1)..],
            };
            for a in shown.iter().filter(|a| !a.is_corner()) {
                let at = self.to_screen(a.at, rect, ppp);
                let handle = egui::Stroke::new(1.0, color::SELECT_DIM);
                for side in Side::BOTH {
                    if (a.handle(side) - a.at).hypot() <= HANDLE_DRAWN {
                        continue;
                    }
                    let h = self.to_screen(a.handle(side), rect, ppp);
                    painter.line_segment([h, at], handle);
                    painter.circle_filled(h, HANDLE_DOT_PX, color::SELECT);
                }
            }
            // The anchors placed so far, always circles since nothing is settled.
            for (i, a) in pen.anchors.iter().enumerate() {
                let at = self.to_screen(a.at, rect, ppp);
                paint_anchor(painter, at, color::POINT);
                // The armed close target wears a ring.
                if i == 0 && closing.is_some() {
                    painter.circle_stroke(
                        at,
                        SNAP_RING_PX,
                        egui::Stroke::new(SNAP_RING_STROKE_PX, color::SELECT),
                    );
                }
            }

            // Another path's open end, which a press would join, ringed likewise.
            if closing.is_none()
                && !holding
                && let Some(p) = resp.hover_pos()
                && let Some(edit) = self.pen_join_target(self.to_world(p, rect, ppp))
                && let Some(end) = edit.endpoint()
            {
                let at = self.to_screen(end, rect, ppp);
                paint_anchor(painter, at, color::POINT);
                painter.circle_stroke(
                    at,
                    SNAP_RING_PX,
                    egui::Stroke::new(SNAP_RING_STROKE_PX, color::SELECT),
                );
            }

            // The segment's angle and length beside the pointer.
            if let Some(p) = resp.hover_pos().or_else(|| resp.interact_pointer_pos())
                && let Some((from, to)) = pen_segment(pen, closing.or(pointer))
                && (to - from).hypot() >= 0.5
            {
                crate::overlays::paint::paint_label(
                    painter,
                    p,
                    &segment_readout(from, to),
                    None,
                    color::BADGE,
                );
            }
            ui.ctx().request_repaint();
        } else if self.drag.is_none()
            && !self.gesture_cancelled
            // Not while Ctrl makes the pen point editing.
            && !ui.input(|i| i.modifiers.ctrl || i.modifiers.command)
            && let Some(p) = resp.hover_pos()
            // The standalone pen reaches any open end; the others via `pen_verb`.
            // Only with nothing in hand, as `draw_points` gates hover.
            && let Some(edit) = match self.tool {
                Tool::Pen => self.pen_resume_target(self.to_world(p, rect, ppp)),
                _ => match self.pen_verb(self.to_world(p, rect, ppp)) {
                    Some(PenVerb::Continue(edit)) => Some(*edit),
                    _ => None,
                },
            }
            && let Some(end) = edit.endpoint()
        {
            // An open endpoint the next press would resume.
            let at = self.to_screen(end, rect, ppp);
            paint_anchor(painter, at, color::POINT);
            painter.circle_stroke(
                at,
                SNAP_RING_PX,
                egui::Stroke::new(SNAP_RING_STROKE_PX, color::SELECT),
            );
        }

        self.draw_pencil(painter, rect, ppp, resp);
        self.mirror_chrome(ui, painter, rect, ppp);
        if self.tool == Tool::ShapeBuilder {
            self.draw_builder(painter, rect, ppp, resp);
        }
        self.draw_knife(painter, rect, ppp);

        // Under the points and handles, which are what a press takes.
        self.draw_combs(painter, rect, ppp);
        self.draw_points(painter, rect, ppp, resp);

        // Image editing's crop window; not inside `draw_points`, which returns
        // unless the node tool has a path.
        // Retouching hides the crop's handles; the brush takes their place.
        match self.retouch.is_some() {
            true => self.draw_retouch_brush(painter, rect, ppp, resp),
            false => self.draw_crop_box(painter, rect, ppp),
        }

        self.draw_gradient_handles(painter, rect, ppp);
        let pointer = resp
            .interact_pointer_pos()
            .map(|p| self.to_world(p, rect, ppp));
        self.draw_mesh_handles(painter, rect, ppp, pointer);
        self.draw_width_handles(painter, rect, ppp);

        // Find and replace's matches, under the edited text's own highlight.
        self.paint_find_marks(painter, rect, ppp);

        // Text caret and selection highlight. The phase is asked unconditionally:
        // `CaretBlink` notices a caret move by being asked.
        let (now, focused) = ui.input(|i| (i.time, i.focused));
        let caret = self.text.as_mut().map(|s| s.caret_phase(now, focused));
        if let Some(session) = &self.text
            && let Some(world) = self.session.preview_world_transform(session.id)
        {
            // Several convex quads per line on a curve: `convex_polygon` mis-draws
            // a concave one.
            for q in session.editor.selection_quads() {
                painter.add(egui::Shape::convex_polygon(
                    self.poly(&q, world, rect, ppp),
                    color::accent().gamma_multiply_u8(70),
                    egui::Stroke::NONE,
                ));
            }
            // Misspelled words, just under each word's baseline.
            if self.prefs.spell_check {
                let editor = &session.editor;
                let caret = (!editor.has_selection()).then(|| editor.selected_range().start);
                let runs = editor.locale_runs();
                for r in self.spell.misspelled(editor.content(), &runs, caret) {
                    for q in editor.squiggle_quads(r) {
                        let p = self.poly(&q, world, rect, ppp);
                        ui::paint_squiggle(painter, p[3], p[2]);
                    }
                }
            }
            // Only the caret blinks; the highlight shows even unfocused.
            if caret.is_some_and(|(on, _)| on) {
                let caret_width = 1.5 / self.session.camera.zoom.max(f64::EPSILON);
                for q in session.editor.caret_quads(caret_width) {
                    painter.add(egui::Shape::convex_polygon(
                        self.poly(&q, world, rect, ppp),
                        color::accent(),
                        egui::Stroke::NONE,
                    ));
                }
            }
        }
        // Repaint at the next blink flip; `None` (unfocused) asks for nothing.
        if let Some((_, Some(after))) = caret {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(after));
        }

        self.draw_drop_indicator(ui, painter, rect, ppp);
        self.draw_preparing(ui, painter, rect, ppp, resp);

        // Over everything.
        self.draw_rulers_and_guides(painter, rect, ppp, resp.hover_pos());

        if resp.dragged() {
            ui.ctx().request_repaint();
        }
    }

    /// The edge a badge hangs from and the box whose numbers it quotes; shared by
    /// the size badge and the origin fields, which take turns in one slot. A set's
    /// edge comes off the oriented box `selection_frame_box` answers.
    fn badge_placement(
        &self,
        rect: egui::Rect,
        ppp: f32,
        offset: egui::Vec2,
    ) -> Option<(BadgeEdge, KRect)> {
        match self.session.selection.ids() {
            [] => None,
            [id] => {
                let quad = self.selection_quad(*id, rect, ppp)?;
                let local = self.session.preview_local_box(*id)?;
                // The edge from the quad itself, so shear costs nothing.
                Some((badge_edge(&quad.map(|p| p + offset))?, local))
            }
            many => {
                // The box the handles sit on; the numbers are its extent.
                let _ = many;
                let (frame, box_) = self.selection_frame_box()?;
                let quad = [
                    (box_.x0, box_.y0),
                    (box_.x1, box_.y0),
                    (box_.x1, box_.y1),
                    (box_.x0, box_.y1),
                ]
                .map(|(x, y)| self.to_screen(frame * Point::new(x, y), rect, ppp) + offset);
                Some((badge_edge(&quad)?, box_))
            }
        }
    }

    /// The `W × H` pill under the selection.
    ///
    /// A single selection reports its own width and height; a set the oriented
    /// box's extent. The pill turns with the shape. A locked layer's badge carries
    /// the filled lock; `offset` moves it onto the Alt-drag copy
    /// ([`Self::alt_clone_offset`]).
    fn draw_size_badge(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        ppp: f32,
        offset: egui::Vec2,
    ) -> Option<()> {
        // No badge on a lone line; refused on the kind, so a failed transform
        // lookup cannot fail open.
        if lone_line(&self.session).is_some() {
            return None;
        }

        let ids = self.session.selection.ids();
        let (edge, box_) = self.badge_placement(rect, ppp, offset)?;
        // W × H of the layer, not of the edge the pill landed on.
        let mut label = size_label(box_);
        // A frame that picks its mode by width names the mode its width — the
        // one a resize is previewing — picks.
        if let [id] = ids
            && let Some(mode) = width_mode_label(&self.session.doc, *id, box_.width())
        {
            label = format!("{label} · {mode}");
        }
        let marks = size_badge_marks(&self.session.doc, ids);
        paint_size_pill(painter, edge, label, &marks, self.selection_hue());
        Some(())
    }

    /// The box the in-flight create drag would commit, in world units; one answer
    /// for the outline and the pill. `None` with no create, no pointer, or the
    /// Line tool.
    fn create_outline_box(
        &self,
        ui: &egui::Ui,
        rect: egui::Rect,
        ppp: f32,
        resp: &egui::Response,
    ) -> Option<KRect> {
        let Drag::Create { start, shape, .. } = &self.drag else {
            return None;
        };
        if matches!(shape, Tool::Line | Tool::Spiral | Tool::Arc) {
            return None;
        }
        let p = resp.interact_pointer_pos()?;
        let (shift, alt) = ui.input(|i| (i.modifiers.shift, i.modifiers.alt));
        let (from, to) = self.create_box(*shape, *start, self.to_world(p, rect, ppp), shift, alt);
        Some(KRect::new(
            from.x.min(to.x),
            from.y.min(to.y),
            from.x.max(to.x),
            from.y.max(to.y),
        ))
    }

    /// The size pill under a shape being *drawn*: `draw_size_badge` reads
    /// `selection.ids()`, and a shape being drawn is not selected until it commits.
    /// The count `↑`/`↓` step goes beside the pointer: a polygon's sides or a star's
    /// points as well as the size, a spiral's turns or an arc's sweep instead.
    fn draw_create_badge(
        &self,
        ui: &egui::Ui,
        painter: &egui::Painter,
        rect: egui::Rect,
        ppp: f32,
        resp: &egui::Response,
    ) -> Option<()> {
        // Beside the pointer, as every pointer readout sits (`overlays::paint::paint_label`).
        // A polygon or star keeps its size pill too; a spiral or arc has no box.
        if let Drag::Create { shape, sides, .. } = &self.drag
            && let Some(label) = tools::drawn_count_label(*shape, *sides)
            && let Some(at) = resp.interact_pointer_pos()
        {
            crate::overlays::paint::paint_label(painter, at, &label, None, color::BADGE);
        }
        let box_ = self.create_outline_box(ui, rect, ppp, resp)?;
        let label = size_label(box_);
        // Upright, so the edge is stated rather than searched for.
        let screen = self.world_rect_to_screen(box_, rect, ppp);
        let edge = BadgeEdge {
            mid: egui::pos2(screen.center().x, screen.bottom()),
            dir: egui::vec2(1.0, 0.0),
            out: egui::vec2(0.0, 1.0),
        };
        paint_size_pill(painter, edge, label, &[], color::BADGE);
        Some(())
    }

    /// Each video being prepared where it will land, and one the Image tool
    /// holds where it is being drawn: its first frame once decoded, dashed
    /// round, and in its middle a pill reading the progress (*Waiting* before
    /// it starts) with a 3 px line under it. Chrome, not a layer: nothing on
    /// it is selectable, and it goes
    /// when the video lands or is stopped.
    fn draw_preparing(
        &self,
        ui: &egui::Ui,
        painter: &egui::Painter,
        rect: egui::Rect,
        ppp: f32,
        resp: &egui::Response,
    ) {
        /// The progress line's thickness, and its air under the pill.
        const LINE: f32 = 3.0;
        const LINE_GAP: f32 = 2.0;
        let inner = self.canvas_inner(rect);
        let painter = painter.with_clip_rect(inner);
        let drawn = match self.drag {
            Drag::Create {
                shape: Tool::Image, ..
            } if self.pending_images.is_empty() => self
                .create_outline_box(ui, rect, ppp, resp)
                .and_then(|b| self.pending_video_placeholder(b)),
            _ => None,
        };
        for p in self.preparing_placeholders().into_iter().chain(drawn) {
            let screen = self.world_rect_to_screen(p.world, rect, ppp);
            // Covering the box, as a Fill frames it: a shape it replaces may
            // not have the video's proportions.
            if let Some((tex, px)) = p.first
                && px.x > 0.0
                && px.y > 0.0
                && screen.height() > 0.0
            {
                let (box_aspect, aspect) = (screen.aspect_ratio(), px.x / px.y);
                let half = match aspect > box_aspect {
                    true => egui::vec2(0.5 * box_aspect / aspect, 0.5),
                    false => egui::vec2(0.5, 0.5 * aspect / box_aspect),
                };
                let uv = egui::Rect::from_center_size(egui::pos2(0.5, 0.5), half * 2.0);
                painter.image(tex, screen, uv, egui::Color32::WHITE);
            }
            crate::ui::dashed_rect(&painter, screen, egui::Stroke::new(1.5, color::SELECT));
            let word = match p.queued {
                true => "Waiting".to_owned(),
                false => format!("Preparing · {}%", p.pct),
            };
            // The pill and its line centred together on the box.
            let centre = screen.center() - egui::vec2(0.0, (LINE_GAP + LINE) * 0.5);
            let pill = crate::ui::canvas_pill(
                &painter,
                centre,
                egui::Align2::CENTER_CENTER,
                &word,
                color::BADGE,
            );
            let track = egui::Rect::from_min_size(
                egui::pos2(pill.left(), pill.bottom() + LINE_GAP),
                egui::vec2(pill.width(), LINE),
            );
            let radius = LINE * 0.5;
            painter.rect_filled(track, radius, color::BADGE.gamma_multiply(0.3));
            let mut filled = track;
            filled.set_width(track.width() * p.done.clamp(0.0, 1.0));
            painter.rect_filled(filled, radius, color::BADGE);
        }
    }

    /// Announce a drag of files over the window and what a release would do: place
    /// a new layer, or replace the picture of the shape it lands on. It asks the
    /// release's own questions (`drop_point`, `image_drop_target`). The border goes
    /// round the target frame, falling back to [`Self::canvas_inner`]. The count is
    /// of files, since bytes are not read until the drop.
    fn draw_drop_indicator(
        &self,
        ui: &egui::Ui,
        painter: &egui::Painter,
        rect: egui::Rect,
        ppp: f32,
    ) {
        /// The border drawn inside the canvas edge, when there is no frame to
        /// put one round instead.
        const BORDER: f32 = 2.0;
        let (files, svgs, pdfs) = ui.input(|i| {
            let hovered = &i.raw.hovered_files;
            (
                hovered.len(),
                hovered.iter().filter(|f| hovers_svg(f)).count(),
                hovered.iter().filter(|f| hovers_pdf(f)).count(),
            )
        });
        if files == 0 {
            return;
        }
        // One gate for outline and words, `drop_images_at`'s own: a single picture on
        // the shape. An SVG or a PDF makes layers instead.
        let at = self.drop_point(ui.ctx());
        // One data file over an instance a list can be made of: `drop_chart_data`'s
        // own question, ringed and worded as the list it makes.
        let data_file = ui.input(|i| {
            let f = i.raw.hovered_files.first()?;
            let name = f.path.as_ref()?.file_name()?.to_string_lossy().into_owned();
            mastik_core::chart::table_io::Format::of_name(&name).map(|_| name)
        });
        if files == 1
            && let Some(name) = data_file
            && let Some(instance) = at.and_then(|p| self.list_drop_target(p))
        {
            let stroke = egui::Stroke::new(HOVER_RING_PX, color::SELECT);
            self.stroke_outlines(
                painter,
                instance,
                rect,
                ppp,
                stroke,
                self.outline_view(stroke),
            );
            if let Some(c) = self
                .session
                .preview_world_bounds(instance)
                .map(|b| b.center())
            {
                paint_drop_label(
                    painter,
                    self.canvas_inner(rect),
                    self.to_screen(c, rect, ppp),
                    &format!("Make a list from {name}"),
                );
            }
            return;
        }
        let replacing = at
            .filter(|_| files == 1 && svgs + pdfs == 0)
            .and_then(|p| self.image_drop_target(Some(p)));
        // The hover outline's weight and hue, so it does not read as selected.
        let anchor = match replacing {
            Some((id, _)) => {
                let stroke = egui::Stroke::new(HOVER_RING_PX, color::SELECT);
                self.stroke_outlines(painter, id, rect, ppp, stroke, self.outline_view(stroke));
                self.session.preview_world_bounds(id).map(|b| b.center())
            }
            None => None,
        };
        // Where the picture goes: the shape, the drop point, or the view centre.
        let world = anchor.or(at).unwrap_or_else(|| self.viewport_centre());
        // `canvas_inner`, not `rect`, so neither mark crosses the rulers.
        let inner = self.canvas_inner(rect);
        let frame = self
            .target_artboard(world)
            .and_then(|(id, _)| self.committed_quad(id, rect, ppp))
            .filter(|quad| inner.contains_rect(egui::Rect::from_points(quad)));
        match frame {
            Some(quad) => {
                painter.add(egui::Shape::closed_line(
                    quad.to_vec(),
                    egui::Stroke::new(HOVER_RING_PX, color::SELECT),
                ));
            }
            None => {
                painter.rect_stroke(
                    inner,
                    egui::CornerRadius::ZERO,
                    egui::Stroke::new(BORDER, color::SELECT),
                    egui::StrokeKind::Inside,
                );
            }
        }
        let name =
            replacing.map(|(id, _)| crate::private::layer(&self.session.doc, id).into_owned());
        paint_drop_label(
            painter,
            inner,
            self.to_screen(world, rect, ppp),
            &drop_label(files, svgs, pdfs, name.as_deref()),
        );
    }

    /// Flatten a world-space path to screen points at a screen-pixel tolerance.
    /// Each [`Polyline`] records whether its subpath closes: `Shape::line` leaves
    /// the closing edge undrawn.
    pub(crate) fn flatten_to_screen(
        &self,
        path: &mastik_core::kurbo::BezPath,
        rect: egui::Rect,
        ppp: f32,
    ) -> Vec<Polyline> {
        use mastik_core::kurbo::PathEl;
        const SCREEN_TOLERANCE: f64 = 0.25;
        let tolerance = SCREEN_TOLERANCE / self.session.camera.zoom.max(f64::EPSILON);
        let mut out: Vec<Polyline> = Vec::new();
        mastik_core::kurbo::flatten(path, tolerance, |el| match el {
            PathEl::MoveTo(p) => out.push(Polyline {
                pts: vec![self.to_screen(p, rect, ppp)],
                closed: false,
            }),
            PathEl::LineTo(p) => {
                if let Some(sub) = out.last_mut() {
                    sub.pts.push(self.to_screen(p, rect, ppp));
                }
            }
            PathEl::ClosePath => {
                if let Some(sub) = out.last_mut() {
                    sub.closed = true;
                }
            }
            _ => {}
        });
        out
    }

    /// A world-space rect as an axis-aligned screen rect.
    pub(crate) fn world_rect_to_screen(&self, b: KRect, rect: egui::Rect, ppp: f32) -> egui::Rect {
        egui::Rect::from_min_max(
            self.to_screen(Point::new(b.min_x(), b.min_y()), rect, ppp),
            self.to_screen(Point::new(b.max_x(), b.max_y()), rect, ppp),
        )
    }

    /// A local polygon's corners in screen space, correct under rotation (§15 D407).
    fn poly(&self, ps: &[Point], world: Affine, rect: egui::Rect, ppp: f32) -> Vec<egui::Pos2> {
        ps.iter()
            .map(|p| self.to_screen(world * *p, rect, ppp))
            .collect()
    }
}

/// The layer name a picture takes among siblings: the one it arrived with (a
/// filename is identity), or the next free `"Image N"` for a paste.
///
/// `CreateNode { name: None }` would number from the kind's stem ("Rectangle 4"),
/// but an image is a fill on a Rect; `"Image"` stays out of core's
/// `GENERATED_NAMES`, which inverts `NodeKind::default_name`.
pub(crate) fn image_layer_name(doc: &Document, parent: NodeId, given: Option<String>) -> String {
    given.unwrap_or_else(|| mastik_core::free_name(&doc.child_names(parent, &[]), "Image", 1))
}

/// A path anchor's mark: a filled disc with a hairline rim, [`POINT_PX`] across.
///
/// One drawing for both tools, so a path does not change appearance when it
/// commits. The pen's are always circles: the node tool's square marks a corner.
pub(crate) fn paint_anchor(painter: &egui::Painter, at: egui::Pos2, fill: egui::Color32) {
    let radius = POINT_PX * 0.5;
    painter.circle_filled(at, radius, fill);
    painter.circle_stroke(
        at,
        radius,
        egui::Stroke::new(POINT_STROKE_PX, color::SELECT),
    );
}

/// The node tool's mark for a settled anchor: a square for a corner, a circle for
/// a smooth point, [`POINT_PX`] across with a rim `weight` wide.
fn paint_point(
    painter: &egui::Painter,
    at: egui::Pos2,
    corner: bool,
    fill: egui::Color32,
    weight: f32,
) {
    let outline = egui::Stroke::new(weight, color::SELECT);
    if corner {
        let r = egui::Rect::from_center_size(at, egui::Vec2::splat(POINT_PX));
        painter.rect_filled(r, egui::CornerRadius::ZERO, fill);
        painter.rect_stroke(
            r,
            egui::CornerRadius::ZERO,
            outline,
            egui::StrokeKind::Inside,
        );
    } else {
        painter.circle_filled(at, POINT_PX * 0.5, fill);
        // A circle has no `StrokeKind`; the tessellator reaches `r + w`, so the
        // radius shrinks by the whole extra weight, not half.
        painter.circle_stroke(at, POINT_PX * 0.5 - (weight - POINT_STROKE_PX), outline);
    }
}

/// Half the diagonal of the diamond marking a visual centre, in screen pt: a 12 pt
/// mark.
const VISUAL_CENTRE_PX: f32 = 6.0;

/// A visual centre the Align card would land on: a diamond in the accent, the
/// toggle's own colour, with a light rim. Solid and armless, so it cannot be taken
/// for the pivot's open crosshair.
fn paint_visual_centre(painter: &egui::Painter, at: egui::Pos2) {
    let r = VISUAL_CENTRE_PX;
    let points = vec![
        at + egui::vec2(0.0, -r),
        at + egui::vec2(r, 0.0),
        at + egui::vec2(0.0, r),
        at + egui::vec2(-r, 0.0),
    ];
    painter.add(egui::Shape::convex_polygon(
        points,
        color::accent(),
        egui::Stroke::new(1.0, color::on_accent()),
    ));
}

/// The desktop cursor in physical screen pixels, or `None` off Windows.
///
/// The one thing a Windows file drag will not tell us, and the app's only Win32
/// call. Physical pixels, like `Window::inner_position`
/// ([`screen_pos_of_desktop_px`]). On a locked desktop it fails, and `None` puts
/// the drop on the viewport centre.
#[cfg(windows)]
fn os_cursor_desktop_px() -> Option<(f32, f32)> {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;

    let mut point = POINT { x: 0, y: 0 };
    // SAFETY: `GetCursorPos` writes a `POINT` through the pointer it is given and
    // touches nothing else; `point` is a live, correctly typed, exclusively
    // borrowed local for the length of the call.
    let ok = unsafe { GetCursorPos(&mut point) };
    (ok != 0).then_some((point.x as f32, point.y as f32))
}

/// Other platforms' drags carry their point, so `drop_point` reads it off the events.
#[cfg(not(windows))]
fn os_cursor_desktop_px() -> Option<(f32, f32)> {
    None
}

/// A desktop pixel in egui's screen space — [`os_cursor_screen_pos`]'s arithmetic.
/// `inner_rect` is the client area in points. The physical reading is scaled
/// first and the origin subtracted after; the other order is right only at 100%.
fn screen_pos_of_desktop_px(
    desktop_px: (f32, f32),
    inner_rect: egui::Rect,
    pixels_per_point: f32,
) -> egui::Pos2 {
    egui::pos2(desktop_px.0, desktop_px.1) / pixels_per_point - inner_rect.min.to_vec2()
}

/// Where the pointer really is in egui's screen space, asked of the OS. `None`
/// off Windows, and with no `inner_rect` (a minimized window takes no drop).
fn os_cursor_screen_pos(ctx: &egui::Context) -> Option<egui::Pos2> {
    let desktop_px = os_cursor_desktop_px()?;
    let inner_rect = ctx.input(|i| i.viewport().inner_rect)?;
    Some(screen_pos_of_desktop_px(
        desktop_px,
        inner_rect,
        ctx.pixels_per_point(),
    ))
}

/// What releasing the drag would do, as the future tense of `drop_images_at`'s
/// messages. It names the shape in full, since the outline can be off screen and
/// a destructive drop must not surprise.
fn drop_label(files: usize, svgs: usize, pdfs: usize, replacing: Option<&str>) -> String {
    match (files, replacing) {
        (_, Some(name)) => format!("Replace image in {name}"),
        (1, None) if svgs == 1 => "Import SVG".to_string(),
        (1, None) if pdfs == 1 => "Import PDF".to_string(),
        (n, None) if svgs == n => format!("Import {n} SVGs"),
        (n, None) if pdfs == n => format!("Import {n} PDFs"),
        (n, None) if svgs + pdfs == n => format!("Import {}", crate::ui::count(n, "file")),
        (n, None) if svgs + pdfs > 0 => format!("Place {}", crate::ui::count(n, "file")),
        (1, None) => "Place image".to_string(),
        (n, None) => format!("Place {n} images"),
    }
}

/// Whether a file hovering over the window is PDF, by its name or MIME type. An
/// Illustrator `.ai` counts: the import reads it as the PDF it carries.
fn hovers_pdf(file: &egui::HoveredFile) -> bool {
    file.mime == "application/pdf"
        || file
            .path
            .as_deref()
            .and_then(|p| p.extension())
            .is_some_and(|e| e.eq_ignore_ascii_case("pdf") || e.eq_ignore_ascii_case("ai"))
}

/// Whether a file hovering over the window is SVG, by its name or its MIME type: the
/// bytes arrive only with the drop.
fn hovers_svg(file: &egui::HoveredFile) -> bool {
    file.mime == "image/svg+xml"
        || file
            .path
            .as_deref()
            .and_then(|p| p.extension())
            .is_some_and(|e| e.eq_ignore_ascii_case("svg"))
}

/// The drop's pill, laid out on `at` but kept inside `canvas`.
///
/// Kept inside by hand: [`egui::Rect::clamp`] panics on a rect narrower than the
/// pill.
fn paint_drop_label(painter: &egui::Painter, canvas: egui::Rect, at: egui::Pos2, text: &str) {
    const GAP: f32 = 8.0;
    let size = crate::ui::canvas_pill_size(painter, text);
    // Half the room to move in, never negative, so the clamp's bounds cannot cross.
    let room = ((canvas.size() - size) * 0.5 - egui::Vec2::splat(GAP)).max(egui::Vec2::ZERO);
    let c = canvas.center();
    let at = egui::pos2(
        at.x.clamp(c.x - room.x, c.x + room.x),
        at.y.clamp(c.y - room.y, c.y + room.y),
    );
    crate::ui::canvas_pill(painter, at, egui::Align2::CENTER_CENTER, text, color::BADGE);
}

/// Whether an arrow key in a live text session moves the **caret**, or belongs
/// to the keymap chord that shares it.
///
/// `Alt`+arrows are letter spacing and line height (`docs/shortcuts.md` §10),
/// resolved by `input::resolve`; without this gate both claimants fire. It yields
/// to `Alt` without `Ctrl`, matching the keymap's `alt_only`: a plain
/// `!modifiers.alt` would hand `Ctrl+Alt+←` to neither
/// (`the_two_claimants_of_an_arrow_key_never_both_fire`).
fn arrow_moves_caret(modifiers: egui::Modifiers) -> bool {
    !(modifiers.alt && !modifiers.command)
}

/// The frame `id` **is**, or the nearest one above it; `None` on the bare canvas.
///
/// Self first, then ancestors: a selected frame answers with itself.
fn enclosing_artboard(doc: &Document, id: NodeId) -> Option<NodeId> {
    doc.self_and_ancestors(id).find(|c| {
        matches!(
            doc.get(*c).map(|n| n.kind()),
            Some(NodeKind::Artboard { .. })
        )
    })
}

/// The parent and index a panel *Paste* aims at: the slot immediately **above**
/// `id` among its siblings (`+ 1`, as `Node::children` ascends in z-order).
/// `None` for the root and a row whose parent has gone.
pub(crate) fn sibling_slot_above(doc: &Document, id: NodeId) -> Option<(NodeId, usize)> {
    let parent = doc.get(id)?.parent()?;
    let at = doc.get(parent)?.children().iter().position(|c| *c == id)?;
    Some((parent, at + 1))
}

/// The colour a component's selection chrome takes: `COMPONENT` for a main or an
/// instance root, `SELECT` for everything else, sets and inner layers included.
pub(crate) fn chrome_hue(doc: &Document, id: NodeId) -> egui::Color32 {
    let component = doc.get(id).is_some_and(|n| n.component())
        || mastik_core::component::instance_root(doc, id) == Some(id);
    if component {
        color::COMPONENT
    } else {
        color::SELECT
    }
}

/// The one selection that gets **endpoint handles instead of a transform box**: a
/// lone `Line`, with its far end. A line inside a multi-selection keeps the union
/// box. This answer suppresses the transform chrome, which all hangs off
/// [`MastikApp::selection_handles`]. Read through the preview layer.
pub(crate) fn lone_line(session: &EditorSession) -> Option<(NodeId, Point)> {
    let [id] = *session.selection.ids() else {
        return None;
    };
    match *session.display_node(id)?.kind() {
        NodeKind::Line { end } => Some((id, end)),
        _ => None,
    }
}

/// The local origin a pasted text layer takes so its box is centred on `centre`.
/// `TextLayout::origin` is non-zero for the default text (`default_text_parts`
/// trims `CapToBaseline`); centring on `size` alone leaves every paste low.
fn centred_paste_origin(centre: Point, size: mastik_core::kurbo::Size, box_offset: Vec2) -> Vec2 {
    (centre - size.to_vec2() / 2.0 - box_offset).to_vec2()
}

/// An owned copy of `s`, or `None` when empty: `Context::copy_text("")` still
/// counts as a copy and would clear the user's clipboard.
fn non_empty(s: &str) -> Option<String> {
    (!s.is_empty()).then(|| s.to_string())
}

/// Rebuild the create gesture from the one we took by value, so `create_tx`
/// (which reads `self.drag`) can see it during the commit step.
fn drag_create_again(drag: &Drag, id: NodeId, start: Point) -> Drag {
    match drag {
        Drag::Create {
            parent,
            parent_world,
            shape,
            sides,
            last,
            ..
        } => Drag::Create {
            id,
            parent: *parent,
            parent_world: *parent_world,
            start,
            shape: *shape,
            // The live count, not the tool default, or release drops the mid-drag adjustment.
            sides: *sides,
            last: *last,
        },
        _ => Drag::None,
    }
}

/// The cursor over nothing: the arrow, badged on the Scale tool, which shares
/// every gesture with Select and so needs the cursor as its only warning.
fn rest_cursor(tool: Tool) -> Pointer {
    match tool {
        Tool::Scale => arrow(Some(Badge::Scale)),
        _ => arrow(None),
    }
}

/// The angle a badge's label is laid at: along its edge, turned end-for-end if
/// upside down. Half turns, not quarters, keep it parallel to the edge.
fn badge_text_angle(dir: egui::Vec2) -> f32 {
    const HALF: f32 = std::f32::consts::PI;
    let a = dir.angle();
    a - (a / HALF).round() * HALF
}

/// This frame's wheel travel in points, as `(pan, zoom)`: `Ctrl` or `Alt` zooms,
/// `Shift` pans sideways, a plain wheel pans. `page` is what one page of a
/// page-unit wheel is worth. Shared by the canvas and present mode.
///
/// `wheel.zooms` swaps a mouse wheel's plain and `Ctrl`/`Alt` meanings
/// ([`is_mouse_wheel`]); a touchpad's two-finger scroll and pinch keep theirs.
/// `wheel.invert` turns a mouse wheel's zoom around, and a touchpad's pinch never.
pub(crate) fn wheel_travel(ctx: &egui::Context, page: f32, wheel: Wheel) -> (egui::Vec2, f32) {
    let (mut pan, mut zoom) = (egui::Vec2::ZERO, 0.0_f32);
    for (d, modifiers, mouse) in wheel_events(ctx, page) {
        // `x + y` when modified: the platform may have swapped the axis.
        // `Alt` aliases `Ctrl` (`docs/shortcuts.md` §9).
        let zoom_key = modifiers.command || modifiers.alt;
        let turn = if mouse && wheel.invert { -1.0 } else { 1.0 };
        if wheel.zooms && mouse && !modifiers.shift {
            if zoom_key {
                pan.y += d.x + d.y;
            } else {
                zoom += turn * (d.x + d.y);
            }
        } else if zoom_key {
            zoom += turn * (d.x + d.y);
        } else if modifiers.shift {
            pan.x += d.x + d.y;
        } else {
            pan += d;
        }
    }
    (pan, zoom)
}

/// This frame's wheel travel in points, all of it as zoom, on any axis and with any
/// modifier: the minimap's wheel, which has nothing to pan. `invert` turns a
/// mouse wheel's around, as in [`wheel_travel`].
pub(crate) fn wheel_zoom_only(ctx: &egui::Context, page: f32, invert: bool) -> f32 {
    wheel_events(ctx, page)
        .into_iter()
        .map(|(d, _, mouse)| {
            if mouse && invert {
                -(d.x + d.y)
            } else {
                d.x + d.y
            }
        })
        .sum()
}

/// What the wheel does under the Settings modal's *Canvas* switches: whether a
/// mouse wheel zooms rather than pans, and whether its zoom is turned around.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Wheel {
    pub zooms: bool,
    pub invert: bool,
}

impl From<&crate::prefs::CanvasPrefs> for Wheel {
    fn from(c: &crate::prefs::CanvasPrefs) -> Self {
        Self {
            zooms: c.wheel_zooms,
            invert: c.invert_zoom,
        }
    }
}

/// This frame's wheel events in points, each with its modifiers and whether it
/// came from a mouse wheel ([`is_mouse_wheel`]). `page` is what one page of a
/// page-unit wheel is worth.
fn wheel_events(ctx: &egui::Context, page: f32) -> Vec<(egui::Vec2, egui::Modifiers, bool)> {
    // Read before taking the input lock — `Context::options` takes its own.
    let per_line = ctx.options(|o| o.input_options.line_scroll_speed).max(1.0);
    ctx.input(|i| {
        i.events
            .iter()
            .filter_map(|ev| match ev {
                egui::Event::MouseWheel {
                    unit,
                    delta,
                    modifiers,
                    ..
                } => {
                    let d = match unit {
                        egui::MouseWheelUnit::Point => *delta,
                        egui::MouseWheelUnit::Line => *delta * per_line,
                        egui::MouseWheelUnit::Page => *delta * page,
                    };
                    Some((d, *modifiers, is_mouse_wheel(*unit, *delta)))
                }
                _ => None,
            })
            .collect()
    })
}

/// Whether a wheel event came from a mouse's notched wheel rather than a touchpad:
/// a page delta, or a line delta of whole lines. Not the line unit alone: on
/// Windows every wheel message, a precision touchpad's scroll and pinch included,
/// arrives in lines, but a touchpad's come in fractions of one and a notch is one.
/// A free-spinning wheel's fractional lines read as a touchpad and pan.
pub(crate) fn is_mouse_wheel(unit: egui::MouseWheelUnit, delta: egui::Vec2) -> bool {
    match unit {
        egui::MouseWheelUnit::Point => false,
        egui::MouseWheelUnit::Page => true,
        egui::MouseWheelUnit::Line => {
            delta != egui::Vec2::ZERO && delta.x.fract() == 0.0 && delta.y.fract() == 0.0
        }
    }
}

#[cfg(test)]
mod wheel_tests {
    use eframe::egui;

    fn wheel(unit: egui::MouseWheelUnit, y: f32, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::MouseWheel {
            unit,
            delta: egui::vec2(0.0, y),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers,
        }
    }

    fn travel(ev: egui::Event, wheel_zooms: bool) -> (egui::Vec2, f32) {
        travel_with(
            ev,
            super::Wheel {
                zooms: wheel_zooms,
                invert: false,
            },
        )
    }

    fn travel_with(ev: egui::Event, wheel: super::Wheel) -> (egui::Vec2, f32) {
        let ctx = crate::theme::test_context();
        let mut out = (egui::Vec2::ZERO, 0.0);
        let input = egui::RawInput {
            events: vec![ev],
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| {
            out = super::wheel_travel(ui.ctx(), 100.0, wheel);
        });
        out
    }

    /// *Invert zoom direction* turns a mouse wheel's zoom around, plain under
    /// wheel-zoom and with `Ctrl` under scroll-to-pan, and leaves a touchpad's
    /// pinch (fractional `Ctrl` lines) and its pan alone.
    ///
    /// flip: `wheel_travel` turning every event rather than a mouse wheel's →
    /// fails at "a pinch keeps its direction".
    #[test]
    fn invert_zoom_turns_a_mouse_wheels_zoom_only() {
        use egui::{Modifiers as M, MouseWheelUnit as U};
        let inv = |zooms| super::Wheel {
            zooms,
            invert: true,
        };
        let (_, plain) = travel(wheel(U::Line, 1.0, M::NONE), true);
        let (_, turned) = travel_with(wheel(U::Line, 1.0, M::NONE), inv(true));
        assert!(
            plain > 0.0 && turned == -plain,
            "a notch zooms the other way"
        );
        let (_, turned) = travel_with(wheel(U::Line, 1.0, M::COMMAND), inv(false));
        assert!(turned < 0.0, "Ctrl+notch under scroll-to-pan too");
        let (_, pinch) = travel_with(wheel(U::Line, 0.3, M::COMMAND), inv(false));
        assert!(pinch > 0.0, "a pinch keeps its direction");
        let (pan, zoom) = travel_with(wheel(U::Line, 1.0, M::NONE), inv(false));
        assert!(
            zoom == 0.0 && pan.y > 0.0,
            "and a plain notch still pans the same way"
        );
    }

    /// With the preference on, a notch zooms and `Ctrl`+notch pans; a touchpad's
    /// fractional lines and points pan, and its pinch (`Ctrl`, fractional) zooms.
    ///
    /// flip: `is_mouse_wheel` answering true for every line delta → fails at "a touchpad's fractional lines pan"
    #[test]
    fn the_wheel_zoom_preference_swaps_a_mouse_wheel_only() {
        use egui::{Modifiers as M, MouseWheelUnit as U};
        let (pan, zoom) = travel(wheel(U::Line, 1.0, M::NONE), false);
        assert!(zoom == 0.0 && pan.y != 0.0, "off: a notch pans");
        let (pan, zoom) = travel(wheel(U::Line, 1.0, M::NONE), true);
        assert!(zoom > 0.0 && pan == egui::Vec2::ZERO, "on: a notch zooms");
        let (pan, zoom) = travel(wheel(U::Line, -2.0, M::COMMAND), true);
        assert!(zoom == 0.0 && pan.y < 0.0, "on: Ctrl+notch pans");
        let (pan, zoom) = travel(wheel(U::Line, 0.25, M::NONE), true);
        assert!(
            zoom == 0.0 && pan.y > 0.0,
            "a touchpad's fractional lines pan"
        );
        let (pan, zoom) = travel(wheel(U::Point, 12.0, M::NONE), true);
        assert!(zoom == 0.0 && pan.y > 0.0, "points pan");
        let (_, zoom) = travel(wheel(U::Line, 0.3, M::COMMAND), true);
        assert!(zoom > 0.0, "a Windows pinch still zooms");
        let (pan, zoom) = travel(wheel(U::Line, 1.0, M::SHIFT), true);
        assert!(
            zoom == 0.0 && pan.x != 0.0,
            "Shift+notch still pans sideways"
        );
    }
}

/// The zoom factor for `zoom` points of [`wheel_travel`]: a 40pt wheel notch is
/// about 7%, a third of egui's `scroll_zoom_speed`, so 100% to 30% takes ~18
/// notches. Clamped: a trackpad can deliver a whole gesture in one frame.
pub(crate) fn wheel_zoom_factor(zoom: f32) -> f64 {
    (f64::from(zoom) / 600.0).exp().clamp(0.2, 5.0)
}

/// This frame's pinch as a zoom factor, `1.0` with none. macOS sends a trackpad
/// pinch as a gesture, which egui hands on as `Event::Zoom`; a Windows trackpad
/// sends `Ctrl`+wheel, which [`wheel_travel`] reads; a touchscreen sends touches,
/// which egui measures in `multi_touch`. Not `InputState::zoom_delta`, which
/// folds in the `Ctrl`+wheel and would count it twice. Clamped as
/// [`wheel_zoom_factor`] is.
pub(crate) fn pinch_zoom(ctx: &egui::Context) -> f64 {
    ctx.input(|i| {
        let touch = i.multi_touch().map_or(1.0, |t| f64::from(t.zoom_delta));
        let gesture = i
            .events
            .iter()
            .filter_map(|ev| match ev {
                egui::Event::Zoom(f) => Some(f64::from(*f)),
                _ => None,
            })
            .product::<f64>();
        (gesture * touch).clamp(0.2, 5.0)
    })
}

/// What the size pill says about a box: whole units, `W × H`.
///
/// Whole units are a report; the W/H fields hold the exact value. One function for
/// a selected and a drawn shape, so the number does not twitch on release.
fn size_label(box_: KRect) -> String {
    format!("{} × {}", box_.width().round(), box_.height().round())
}

/// The name of the mode frame `id` picks at `width`, while it picks one by its
/// width (`Document::width_pick`) or its contents do by a width query of its
/// own (the first one it pins no mode of); `None` otherwise — a pin names
/// nothing here, the frame tag does. A width query reads the content box at
/// `width`, as the canvas picks (`Document::query_width_in`).
fn width_mode_label(doc: &mastik_core::Document, id: NodeId, width: f64) -> Option<String> {
    let t = doc.variables();
    if let Some(n) = doc.get(id)
        && !n.queries().is_empty()
        && let Some(inside) = doc.query_width_in(&t.with_width(id, width), id)
        && let Some(m) = n
            .queries()
            .iter()
            .filter(|q| {
                !q.keys()
                    .next()
                    .is_some_and(|k| n.modes().iter().any(|m| var_same(t, *m, *k)))
            })
            .find_map(|q| mastik_core::variable::query_mode(t, q, inside))
    {
        return t
            .mode(m)
            .map(|m| m.name.clone())
            .or_else(|| t.kit_mode_of(m).map(|(_, k)| k.name.clone()));
    }
    doc.width_pick(id)?;
    let c = doc.variables().by_width()?;
    let m = c.mode_for_width(width)?;
    Some(doc.variables().mode(m)?.name.clone())
}

/// Whether two modes are of one collection (`variable::same_collection`).
fn var_same(t: &mastik_core::Variables, a: mastik_core::ModeId, b: mastik_core::ModeId) -> bool {
    mastik_core::variable::same_collection(t, a, b)
}

/// The segment the pen's readout quotes, in world space: from the last anchor to
/// `next`, where a press would land, or, while an anchor is being shaped, the one
/// that placed it. `None` before there is a segment.
fn pen_segment(pen: &PenState, next: Option<Point>) -> Option<(Point, Point)> {
    match (pen.shaping, pen.anchors.as_slice()) {
        (true, [.., from, to]) => Some((from.at, to.at)),
        (false, [.., last]) => next.map(|to| (last.at, to)),
        _ => None,
    }
}

/// `"45° · 120"`: a segment's angle as a Line's Rotation field shows it (world
/// start to end, clockwise from the right, as y grows down) and its length.
fn segment_readout(from: Point, to: Point) -> String {
    let d = to - from;
    // `+ 0.0` turns a rounded `-0` into `0`.
    let deg = d.y.atan2(d.x).to_degrees().round() + 0.0;
    format!("{deg:.0}° · {:.0}", d.hypot())
}

/// The glyphs a selection's size badge leads with: the filled lock when any
/// member refuses to move, and for a lone layer what the canvas does not say
/// otherwise — a main's or an instance's hexagon where it wears no tag
/// ([`crate::app::wears_tag`]), and the mirror switch's glyph on a mirrored path.
pub(crate) fn size_badge_marks(doc: &mastik_core::Document, ids: &[NodeId]) -> Vec<&'static str> {
    let mut marks = Vec::new();
    if ids
        .iter()
        .any(|id| mastik_core::is_effectively_locked(doc, *id))
    {
        marks.push(icon::LOCK_SIMPLE_FILL);
    }
    let [id] = ids else {
        return marks;
    };
    let Some(node) = doc.get(*id) else {
        return marks;
    };
    if !crate::app::wears_tag(doc, *id) {
        if node.component() {
            marks.push(icon::HEXAGON_FILL);
        } else if mastik_core::component::instance_root(doc, *id) == Some(*id) {
            marks.push(icon::HEXAGON);
        }
    }
    if let NodeKind::Path { mirror, .. } = node.kind()
        && !mirror.is_none()
    {
        marks.push(match mirror.is_radial() {
            true => icon::RADIAL_SYMMETRY,
            false => icon::FLIP_HORIZONTAL,
        });
    }
    marks
}

/// Paint the size pill under `oriented`, laid out in `frame`.
///
/// Shared by a selection's badge and a shape being drawn. `hue` is the pill's
/// ground (`color::BADGE`, or `color::COMPONENT`) and picks the ink. A
/// [`crate::ui::canvas_pill`]'s type, air and ink, painted here because it turns
/// with the shape and carries `marks`: icon glyphs ahead of the numbers, such as
/// the lock ([`size_badge_marks`]).
fn paint_size_pill(
    painter: &egui::Painter,
    edge: BadgeEdge,
    label: String,
    marks: &[&'static str],
    hue: egui::Color32,
) {
    /// Gap below the box and the mark-to-text gap. The gap cannot go below
    /// `HANDLE_PICK_PX`, or the pill covers a handle's grab area.
    const GAP: f32 = HANDLE_PICK_PX;
    const PAD: egui::Vec2 = crate::ui::PILL_PAD;
    const MARK_GAP: f32 = 5.0;
    const MARK_PT: f32 = 10.0;

    let ink = crate::ui::pill_ink(hue);
    let font = egui::FontId::proportional(crate::ui::BADGE_PT);
    let galley = painter.layout_no_wrap(label, font, ink);
    let marks_w = marks.len() as f32 * (MARK_PT + MARK_GAP);
    let size = egui::vec2(
        galley.size().x + marks_w + PAD.x * 2.0,
        galley.size().y + PAD.y * 2.0,
    );

    let pill = badge_frame(edge, size, GAP);
    painter.add(egui::Shape::convex_polygon(
        pill.rounded_rect(size, 4.0),
        hue,
        egui::Stroke::NONE,
    ));

    let mut x = -size.x * 0.5 + PAD.x;
    for glyph in marks {
        crate::ui::paint_glyph_centred(
            painter,
            glyph,
            pill.to_screen(egui::pos2(x + MARK_PT * 0.5, 0.0)),
            MARK_PT,
            ink,
            pill.angle,
        );
        x += MARK_PT + MARK_GAP;
    }
    painter.add(
        egui::epaint::TextShape::new(
            pill.to_screen(egui::pos2(x, -size.y * 0.5 + PAD.y)),
            galley,
            ink,
        )
        .with_angle(pill.angle),
    );
}

/// Where the size badge sits: laid along `edge`, pushed `gap` clear of it.
///
/// Half the pill's height is the whole offset only because the label is parallel
/// to the edge ([`badge_text_angle`] reduces by half turns); with quarter turns
/// it would be the half-extent projected onto `edge.out`.
fn badge_frame(edge: BadgeEdge, pill: egui::Vec2, gap: f32) -> Frame2 {
    Frame2::rotated(
        badge_text_angle(edge.dir),
        edge.mid + edge.out * (gap + pill.y * 0.5),
    )
}

/// The edge of a selection's outline a badge hangs from ([`badge_edge`] chooses
/// it, [`badge_frame`] places a pill on it): midpoint, direction, and which way is
/// *out* of the shape.
#[derive(Clone, Copy)]
struct BadgeEdge {
    mid: egui::Pos2,
    /// Along the edge, unit length. The pill's text is laid parallel to this,
    /// through [`badge_text_angle`], which only ever flips it end-for-end.
    dir: egui::Vec2,
    /// The outward normal, unit length — the direction the pill is pushed in.
    out: egui::Vec2,
}

/// Which edge of `quad` the badge hangs from: the one whose outward normal points
/// most steeply down the screen.
///
/// Chosen from the quad, not the layer's angle, so a sheared box works. The normal
/// rather than the lowest midpoint: it switches at 45° whatever the aspect ratio,
/// which protects the label's angle. The pill hangs off the edge's midpoint, so it
/// can sit beside a lower corner. At exactly 45° the first edge found wins
/// (`the_badge_label_lies_along_its_edge_at_every_angle`). `None` for a degenerate
/// outline.
fn badge_edge(quad: &[egui::Pos2; 4]) -> Option<BadgeEdge> {
    /// How much steeper a later edge must face to win: about a twentieth of a degree.
    const TIE: f32 = 1e-3;
    let centroid = quad.iter().fold(egui::Vec2::ZERO, |a, p| a + p.to_vec2()) / 4.0;
    let mut best: Option<BadgeEdge> = None;
    for i in 0..4 {
        let (a, b) = (quad[i], quad[(i + 1) % 4]);
        let along = b - a;
        if along.length() < 1e-6 {
            continue;
        }
        let mid = a + along * 0.5;
        // Perpendicular, turned to face away from the middle of the shape.
        let mut out = egui::vec2(-along.y, along.x).normalized();
        if out.dot(mid.to_vec2() - centroid) < 0.0 {
            out = -out;
        }
        // Screen y points down, so the largest `out.y` faces most downward. A tie
        // keeps the first, within a margin: at 45° a resize nudges the two normals
        // by float noise, and an exact compare flips the pill every frame.
        if best.is_none_or(|w| out.y > w.out.y + TIE) {
            best = Some(BadgeEdge {
                mid,
                dir: along.normalized(),
                out,
            });
        }
    }
    best
}

/// `corner` pulled onto the diagonal from `start`, so the box it makes with
/// `start` is square — a Shift-drawn rect, circle or regular polygon.
///
/// The larger extent wins, so the shape encloses the pointer; each axis keeps its
/// sign.
fn squared_corner(start: Point, corner: Point) -> Point {
    let d = corner - start;
    let side = d.x.abs().max(d.y.abs());
    Point::new(start.x + side.copysign(d.x), start.y + side.copysign(d.y))
}

/// The two ends of a shape drawn from its centre: `corner` and its mirror through
/// `start` (an Alt-drawn shape). `Alt`+`Shift` squares first, then mirrors; the
/// other order centres the square off the press.
fn centred_ends(start: Point, corner: Point) -> (Point, Point) {
    (start - (corner - start), corner)
}

/// The box a *click* with a shape tool makes: `size` ([`tools::click_size`]),
/// with the click at its top-left corner, or — under Alt — at its centre.
///
/// Alt only moves the box: a click authors no extent, so doubling it (as a drag's
/// Alt does) would give a 200-unit shape. Half a side, doubled back by
/// [`centred_ends`], keeps one rule.
fn click_box(start: Point, alt: bool, size: (f64, f64)) -> (Point, Point) {
    let k = if alt { 0.5 } else { 1.0 };
    let corner = start + Vec2::new(size.0 * k, size.1 * k);
    match alt {
        true => centred_ends(start, corner),
        false => (start, corner),
    }
}

/// What a click selects, given the modifiers and the group chain above the leaf:
/// the whole click-to-select policy as a table. After the `Ctrl`-only arm:
///
/// - no groups above the leaf: the leaf;
/// - `Ctrl+Alt` with two or more groups: one level into the outermost;
/// - `Ctrl+Alt` with exactly one: one level in is the leaf;
/// - no modifier: the outermost group.
fn pick_from_chain(ctrl: bool, alt: bool, chain: &[NodeId], leaf: NodeId) -> NodeId {
    // `Ctrl` alone means this exact thing, the deepest layer; the chain is unread.
    if ctrl && !alt {
        return leaf;
    }
    match (ctrl && alt, chain) {
        (_, []) => leaf,
        (true, [_outermost, next, ..]) => *next,
        (true, _) => leaf,
        (false, [outermost, ..]) => *outermost,
    }
}

/// The nearest group (or boolean) above `id`, if any — the container a move may
/// not take `id` out of ([`MastikApp::move_destination`]).
fn group_fence(doc: &mastik_core::Document, id: NodeId) -> Option<NodeId> {
    doc.ancestors(id).find(|p| {
        doc.get(*p)
            .is_some_and(|n| matches!(n.kind(), NodeKind::Group | NodeKind::Boolean { .. }))
    })
}

/// Whether frame `f` is one of `moving`, or inside one — the frames a move can
/// never land in (`MastikApp::moving_with`).
fn within_moving(
    doc: &mastik_core::Document,
    f: NodeId,
    moving: &std::collections::HashSet<NodeId>,
) -> bool {
    doc.self_and_ancestors(f).any(|a| moving.contains(&a))
}

/// What a move says when a main dropped over a component set of another kind was
/// kept out of it (one kind per set). The layers panel's drop says the same.
pub(crate) const SET_OF_ANOTHER_KIND: &str =
    "Not added to the set — a component set holds one kind of layer, and its variants are another";

/// What a move says when mains of two kinds dropped together over a component
/// set were kept out of it — an empty set fits either alone, and taking both
/// would make it two kinds (`variant::takes_together`).
pub(crate) const SET_OF_MIXED_KINDS: &str =
    "Not added to the set — a component set holds one kind of layer, and these mains mix kinds";

/// Which of `frames` owns a layer whose world bounds are `bounds`: the topmost
/// one covering more than half of it, or `None` for "no frame — the canvas".
///
/// Area, not the centre point: a centre test flips while a large layer is still
/// mostly outside. `frames` is in paint order, so the topmost qualifying one wins.
fn frame_covering(bounds: KRect, frames: &[(NodeId, KRect)]) -> Option<NodeId> {
    let area = bounds.width() * bounds.height();
    if area <= 0.0 {
        return None;
    }
    let mut chosen = None;
    for (id, frame) in frames {
        let overlap = frame.intersect(bounds);
        if overlap.width() > 0.0
            && overlap.height() > 0.0
            && overlap.width() * overlap.height() > area * 0.5
        {
            chosen = Some(*id);
        }
    }
    chosen
}

use mastik_core::geometry::closed_overlap as overlaps;

/// The character and paragraph span lists `tx` states for `id`, each `None` where
/// the transaction says nothing about that scope.
///
/// [`MastikApp::text_session_restyled_after`]'s decision. Per scope: a character
/// write must leave the editor's paragraph list alone.
fn stated_spans(tx: &Transaction, id: NodeId) -> (Option<CharSpans>, Option<ParaSpans>) {
    let mut spans = None;
    let mut para_spans = None;
    for op in &tx.0 {
        match op {
            Operation::SetTextSpans { id: on, spans: s } if *on == id => spans = Some(s.clone()),
            Operation::SetParagraphSpans { id: on, spans: s } if *on == id => {
                para_spans = Some(s.clone());
            }
            _ => {}
        }
    }
    (spans, para_spans)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A node of `kind` on the starter document's first artboard.
    fn add(s: &mut EditorSession, kind: NodeKind) -> NodeId {
        let id = s.ids.mint();
        let parent = s.doc.get(s.doc.first_page()).unwrap().children()[0];
        let index = s.doc.get(parent).unwrap().children().len();
        assert!(s.commit(Transaction(vec![Operation::CreateNode {
            id,
            parent,
            index,
            kind,
            transform: None,
            name: None,
        }])));
        id
    }

    /// The size pill names the mode the canvas picks: a frame 650 wide with 24
    /// of side padding is 602 inside, so Regular (from 320), not Wide (from
    /// 640). flip: `width_mode_label` passing `width` to `query_mode` → Wide.
    #[test]
    fn the_size_pill_names_the_mode_of_the_content_box() {
        use mastik_core::container::{Display, Flex};
        use mastik_core::variable::{self as var, ModeOwner};
        let mut s = EditorSession::new();
        let card = add(
            &mut s,
            NodeKind::Artboard {
                size: mastik_core::kurbo::Size::new(300.0, 200.0),
                corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
        );
        let c = var::CollectionId::FIRST;
        let (z, a, b) = (s.ids.mint_mode(), s.ids.mint_mode(), s.ids.mint_mode());
        let mode = |id, name: &str| var::Mode {
            id,
            name: name.into(),
        };
        let add_mode = |index, id, name| Operation::AddMode {
            collection: c,
            mode: mode(id, name),
            index,
            cells: vec![],
        };
        assert!(s.commit(Transaction(vec![
            add_mode(0, z, "Compact"),
            add_mode(1, a, "Regular"),
            add_mode(2, b, "Wide"),
            Operation::SetDisplay {
                id: card,
                display: Some(Display::Flex(Flex {
                    padding: [0.0, 12.0, 0.0, 12.0],
                    ..Default::default()
                })),
            },
        ])));
        let ops = var::query_ops(&s.doc, card, ModeOwner::Collection(c), true)
            .expect("a frame 300 wide picks by width");
        assert!(s.commit(Transaction(ops)));
        assert_eq!(
            width_mode_label(&s.doc, card, 650.0).as_deref(),
            Some("Regular")
        );
        assert_eq!(
            width_mode_label(&s.doc, card, 664.0).as_deref(),
            Some("Wide")
        );
    }

    /// A commit settles nested width queries through the session, round after
    /// round: the column resized to 700 stretches Shell, which picks Wide, so
    /// Inner's width bound to 260 / 400 / 700 is 700, and Inner then picks Wide
    /// itself.
    /// flip: `EditorSession::settle_derived` running one width round → Inner's
    /// contents stay Compact, failing at "and so does Inner".
    #[test]
    fn a_commit_settles_nested_queries_round_after_round() {
        use mastik_core::container::{Dimension, Display, Flex, FlexDirection};
        use mastik_core::variable::{self as var, ModeOwner};
        let mut s = EditorSession::new();
        let frame = |w| NodeKind::Artboard {
            size: mastik_core::kurbo::Size::new(w, 200.0),
            corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
            corner_smoothing: 0.0,
        };
        let col = add(&mut s, frame(300.0));
        let c = var::CollectionId::FIRST;
        let modes = [s.ids.mint_mode(), s.ids.mint_mode(), s.ids.mint_mode()];
        let (shell, inner, leaf) = (s.ids.mint(), s.ids.mint(), s.ids.mint());
        let w = s.ids.mint_var();
        let mut ops: Vec<Operation> = ["Compact", "Regular", "Wide"]
            .iter()
            .zip(modes)
            .enumerate()
            .map(|(index, (name, id))| Operation::AddMode {
                collection: c,
                mode: var::Mode {
                    id,
                    name: (*name).into(),
                },
                index,
                cells: vec![],
            })
            .collect();
        let child = |id, parent, kind| Operation::CreateNode {
            id,
            parent,
            index: 0,
            kind,
            transform: None,
            name: None,
        };
        ops.extend([
            Operation::SetDisplay {
                id: col,
                display: Some(Display::Flex(Flex {
                    direction: FlexDirection::Column,
                    ..Default::default()
                })),
            },
            child(shell, col, frame(300.0)),
            child(inner, shell, frame(300.0)),
            child(leaf, inner, frame(10.0)),
            Operation::AddVariable {
                var: var::Variable {
                    id: w,
                    name: "w".into(),
                    kind: var::VarKind::Number,
                    cells: [
                        (modes[0], var::Cell::Number(260.0)),
                        (modes[1], var::Cell::Number(400.0)),
                        (modes[2], var::Cell::Number(700.0)),
                    ]
                    .into(),
                    scope: None,
                    origin: None,
                    forked: None,
                    description: String::new(),
                },
            },
        ]);
        assert!(s.commit(Transaction(ops)));
        let mut fill = *s.doc.get(shell).unwrap().item();
        fill.width = Dimension::Percent(100.0);
        assert!(s.commit(Transaction(vec![Operation::SetLayoutItem {
            id: shell,
            item: fill,
        }])));
        for f in [shell, inner] {
            let ops = var::query_ops(&s.doc, f, ModeOwner::Collection(c), true)
                .expect("a plain frame picks by width");
            assert!(s.commit(Transaction(ops)));
        }
        let ops = mastik_core::bind_size_ops(&s.doc, inner, [Some(w), None]);
        assert!(!ops.is_empty(), "the fixture: the width binds");
        assert!(s.commit(Transaction(ops)));
        assert_eq!(
            s.doc.mode_at(leaf, c),
            Some(modes[0]),
            "the fixture: 300, Compact"
        );
        assert!(s.commit(Transaction(vec![Operation::SetGeometry {
            id: col,
            geometry: mastik_core::GeometryPatch::Size(mastik_core::kurbo::Size::new(700.0, 200.0)),
        }])));
        assert_eq!(s.doc.mode_at(inner, c), Some(modes[2]), "Shell picks Wide");
        assert_eq!(s.doc.mode_at(leaf, c), Some(modes[2]), "and so does Inner");
    }

    /// Alt while drawing puts the press point at the centre, not at a corner.
    #[test]
    fn alt_grows_the_drawn_box_out_from_the_press_point() {
        let start = Point::new(100.0, 100.0);
        let (from, to) = centred_ends(start, Point::new(130.0, 120.0));
        assert_eq!(from, Point::new(70.0, 80.0));
        assert_eq!(to, Point::new(130.0, 120.0));
        assert_eq!(from.midpoint(to), start);
        assert_eq!((to.x - from.x, to.y - from.y), (60.0, 40.0));
    }

    /// `Alt`+`Shift` squares first and mirrors second, so the square is centred on
    /// the press.
    #[test]
    fn alt_and_shift_centre_the_square_on_the_press_rather_than_near_it() {
        let start = Point::new(100.0, 100.0);
        let pointer = Point::new(130.0, 120.0);
        let (from, to) = centred_ends(start, squared_corner(start, pointer));
        assert_eq!(to.x - from.x, to.y - from.y, "not square");
        assert_eq!(from.midpoint(to), start, "square is not on the press point");
        assert_eq!(
            (from, to),
            (Point::new(70.0, 70.0), Point::new(130.0, 130.0))
        );
    }

    /// A click with a shape tool makes a `tools::CLICK_CREATE_SIZE` square with the press at its top-left, and the chart tool its wider box.
    #[test]
    fn a_click_makes_a_default_square_from_the_press_corner() {
        let at = Point::new(40.0, 60.0);
        let (from, to) = click_box(at, false, tools::click_size(Tool::Rect));
        assert_eq!(from, at);
        assert_eq!(
            (to.x - from.x, to.y - from.y),
            (tools::CLICK_CREATE_SIZE, tools::CLICK_CREATE_SIZE)
        );
        let (from, to) = click_box(at, false, tools::click_size(Tool::Chart));
        assert_eq!((to.x - from.x, to.y - from.y), tools::CHART_CLICK_SIZE);
    }

    /// A click with the chart tool on bare canvas makes a chart of the slot's kind,
    /// selected and generated, with the data window shut, and a marquee over the
    /// page offers the chart, not its parts.
    /// flip: `marquee_range`'s chart arm removed → fails at "the chart, not its parts".
    #[test]
    fn the_chart_tool_clicks_a_chart_that_picks_whole() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        app.rail.chart = mastik_core::chart::ChartKind::Pie;
        app.choose_tool(Tool::Chart);
        app.click_create(Point::new(-5000.0, -5000.0), false);
        let [id] = *app.session.selection.ids() else {
            panic!("one layer selected");
        };
        let node = app.session.doc.get(id).expect("created");
        assert_eq!(
            node.parent(),
            Some(app.session.doc.first_page()),
            "on bare canvas"
        );
        assert_eq!(
            node.chart().map(|c| c.kind),
            Some(mastik_core::chart::ChartKind::Pie)
        );
        assert!(!node.children().is_empty(), "settle generated the parts");
        assert_eq!(app.tool, Tool::Select, "the tool hands back to Select");
        assert!(
            app.chart_data.is_none(),
            "drawing leaves the data window shut"
        );
        let range = app.marquee_candidates();
        assert!(range.contains(&id), "the chart, not its parts");
        assert!(
            node.children().iter().all(|c| !range.contains(c)),
            "the chart, not its parts"
        );
    }

    /// A drawn frame, shape and text start in Settings' *New layers* fills and
    /// *Default size*.
    /// flip: `create_tx` passing `Color::WHITE` for a frame → fails at "frame".
    #[test]
    fn a_drawn_layer_starts_in_the_settings_defaults() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let frame_fill = Color::from_rgb8(250, 240, 230);
        let shape_fill = Color::from_rgba8(30, 60, 90, 200);
        app.prefs.canvas.frame_fill = frame_fill;
        app.prefs.canvas.shape_fill = shape_fill;
        app.prefs.default_text_size = 13.0;
        let mut made = |tool, at: f64| {
            app.choose_tool(tool);
            app.click_create(Point::new(at, -5000.0), false);
            let [id] = *app.session.selection.ids() else {
                panic!("{tool:?}: one layer selected");
            };
            app.session.doc.get(id).expect("created").clone()
        };
        let fill = |node: &mastik_core::Node| {
            node.paint()
                .fills
                .first()
                .and_then(|f| f.brush.literal().cloned())
        };
        let frame = made(Tool::Frame, -5000.0);
        assert_eq!(
            fill(&frame),
            Some(mastik_core::Brush::Solid(frame_fill)),
            "frame"
        );
        let ellipse = made(Tool::Ellipse, -2000.0);
        assert_eq!(
            fill(&ellipse),
            Some(mastik_core::Brush::Solid(shape_fill)),
            "shape"
        );
        let text = made(Tool::Text, 1000.0);
        let NodeKind::Text { style, .. } = text.kind() else {
            panic!("the text tool made {:?}", text.kind());
        };
        assert_eq!(style.font_size, 13.0, "text");
    }

    /// A chart on the page is one layer to every older door: a click there
    /// picks it, a rect drawn over it lands beside it on the page, a guide
    /// dropped over it scopes to no part, bulk selects take no part, and its
    /// generated padding offers no spacing handle.
    /// flip: `FrameIndex` keeping part frames → the draw target is a part,
    /// failing at "not a part, nor the chart"; `pick_leaf` without its chart
    /// arm → fails at "the chart picks".
    #[test]
    fn a_chart_on_the_page_is_one_layer_to_the_canvas() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        app.rail.chart = mastik_core::chart::ChartKind::Column;
        app.choose_tool(Tool::Chart);
        app.click_create(Point::new(-5000.0, -5000.0), false);
        let [chart] = *app.session.selection.ids() else {
            panic!("one layer selected");
        };
        let centre = app.session.resolved.world_bounds(chart).unwrap().center();
        assert_eq!(app.pick_leaf(centre), Some(chart), "the chart picks");
        assert_eq!(
            app.target_artboard(centre),
            None,
            "not a part, nor the chart"
        );
        assert_eq!(app.frame_at_world(centre), None, "no guide scope inside");
        let doc = &app.session.doc;
        let part = doc.get(chart).unwrap().children()[0];
        assert!(!app.may_select_in_bulk(part), "a part never in bulk");
        assert!(app.may_select_in_bulk(chart));
        assert!(app.spacing_subject(None).is_none(), "no spacing handles");
    }

    /// The chart tool pressed inside a main component makes nothing and says why
    /// in its own words, not the core's diagnostic.
    /// flip: `begin_create` without its `chart_barred_here` check → fails at "the tool's words".
    #[test]
    fn the_chart_tool_inside_a_main_says_why() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        app.choose_tool(Tool::Frame);
        app.click_create(Point::new(-5000.0, -5000.0), false);
        let main = *app.session.selection.ids().first().expect("the frame");
        app.session.selection.set_one(main);
        app.create_component();
        assert!(
            app.session.doc.get(main).is_some_and(|n| n.component()),
            "fixture: a main"
        );
        app.choose_tool(Tool::Chart);
        app.click_create(Point::new(-4990.0, -4990.0), false);
        let main_node = app.session.doc.get(main).unwrap();
        assert!(main_node.children().is_empty(), "nothing made");
        assert_eq!(
            app.session.status().text,
            "A chart cannot go inside a component, an instance or a mask",
            "the tool's words"
        );
    }

    /// Alt centres the default box on the press and leaves its size alone (the centre and size assertions each catch a different wrong version).
    #[test]
    fn alt_centres_the_default_box_without_resizing_it() {
        let at = Point::new(40.0, 60.0);
        let (from, to) = click_box(at, true, tools::click_size(Tool::Rect));
        assert_eq!(from.midpoint(to), at, "not centred on the press");
        assert_eq!(
            (to.x - from.x, to.y - from.y),
            (tools::CLICK_CREATE_SIZE, tools::CLICK_CREATE_SIZE),
            "Alt resized the default box, and it has no extent to resize"
        );
    }

    /// Only a lone line trades its box for endpoint handles; `lone_line` is the one answer all the suppression sites ask.
    #[test]
    fn only_a_line_on_its_own_trades_its_box_for_endpoint_handles() {
        let mut s = EditorSession::new();
        let end = Point::new(30.0, 10.0);
        let line = add(&mut s, NodeKind::Line { end });
        let rect = add(
            &mut s,
            NodeKind::Rect {
                size: mastik_core::kurbo::Size::new(10.0, 10.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
        );

        assert_eq!(lone_line(&s), None, "nothing is selected");

        s.selection.set_one(line);
        assert_eq!(
            lone_line(&s),
            Some((line, end)),
            "a lone line answers itself and the far end its handles go on"
        );

        s.selection.set_one(rect);
        assert_eq!(lone_line(&s), None, "a rect on its own keeps its box");

        s.selection.set(vec![line, rect]);
        assert_eq!(
            lone_line(&s),
            None,
            "a line picked with something else scales with the union box like \
             anything else, and taking the box away would leave the set with no \
             chrome at all"
        );
    }

    /// A character write states the character list and nothing else, for the edited node only.
    #[test]
    fn a_transaction_states_only_the_scopes_it_carries() {
        let mut ids = mastik_core::IdSource::new(1);
        let id = ids.mint();
        let other = ids.mint();
        let style = mastik_core::TextStyle::default();
        let paragraph = mastik_core::ParagraphStyle::default();

        let mut chars = CharSpans::default();
        chars.set(0..2, mastik_core::CharAttr::Size(24.0), &style);
        let mut paras = ParaSpans::default();
        paras.set(
            0..2,
            mastik_core::ParaAttr::Indent(mastik_core::Length::Px(8.0)),
            &paragraph,
        );

        // The character pair, as `char_attrs_tx` builds it.
        let (c, p) = stated_spans(
            &Transaction(vec![
                Operation::SetTextStyle {
                    id,
                    style: style.clone(),
                    spans: None,
                },
                Operation::SetTextSpans {
                    id,
                    spans: chars.clone(),
                },
            ]),
            id,
        );
        assert_eq!(c, Some(chars.clone()), "the character list is stated");
        assert_eq!(p, None, "and the paragraph list is left to the editor");

        // The paragraph pair says the mirror image.
        let (c, p) = stated_spans(
            &Transaction(vec![Operation::SetParagraphSpans {
                id,
                spans: paras.clone(),
            }]),
            id,
        );
        assert_eq!(c, None);
        assert_eq!(p, Some(paras.clone()));

        // A sizing change says nothing about either.
        let (c, p) = stated_spans(
            &Transaction(vec![Operation::SetGeometry {
                id,
                geometry: mastik_core::GeometryPatch::TextSizing(mastik_core::TextSizing::Auto),
            }]),
            id,
        );
        assert_eq!((c, p), (None, None));

        // Another node's spans are not this session's.
        let (c, p) = stated_spans(
            &Transaction(vec![
                Operation::SetTextSpans {
                    id: other,
                    spans: chars,
                },
                Operation::SetParagraphSpans {
                    id: other,
                    spans: paras,
                },
            ]),
            id,
        );
        assert_eq!((c, p), (None, None));
    }

    /// A rect's flattened path closes, and a closed `Polyline` strokes its closing edge.
    #[test]
    fn a_rect_outline_closes() {
        use mastik_core::kurbo::PathEl;

        let kind = NodeKind::Rect {
            size: mastik_core::kurbo::Size::new(80.0, 40.0),
            corner_radii: mastik_core::kurbo::RoundedRectRadii::from_single_radius(0.0),
            corner_smoothing: 0.0,
        };
        let path = mastik_core::geometry::local_path(&kind).expect("a rect has an outline");
        let (mut subpaths, mut closes) = (0, 0);
        mastik_core::kurbo::flatten(&path, 0.1, |el| match el {
            PathEl::MoveTo(_) => subpaths += 1,
            PathEl::ClosePath => closes += 1,
            _ => {}
        });
        assert_eq!((subpaths, closes), (1, 1), "one subpath, and it closes");

        let pts = vec![
            egui::pos2(0.0, 0.0),
            egui::pos2(80.0, 0.0),
            egui::pos2(80.0, 40.0),
            egui::pos2(0.0, 40.0),
        ];
        let stroke = egui::Stroke::new(2.0, color::SELECT);
        let open = Polyline {
            pts: pts.clone(),
            closed: false,
        }
        .stroked(stroke);
        let shut = Polyline { pts, closed: true }.stroked(stroke);
        match (open, shut) {
            (egui::Shape::Path(o), egui::Shape::Path(c)) => {
                assert!(!o.closed, "an open subpath stays open");
                assert!(c.closed, "a closed subpath strokes its last edge");
            }
            other => panic!("expected two paths, got {other:?}"),
        }
    }

    /// Build the screen-space handle set for a box under a given rotation.
    fn handles_rotated(degrees: f64) -> Handles {
        handles_for(degrees, KRect::new(0.0, 0.0, 200.0, 40.0)) // deliberately wide
    }

    fn handles_for(degrees: f64, local: KRect) -> Handles {
        let world = Affine::rotate(degrees.to_radians());
        Handles {
            target: Target::Layer(NodeId::from_wire("1:1").unwrap()),
            pivot: world * local.center(),
            world,
            corners: Handle::CORNERS.map(|h| {
                let (ux, uy) = h.unit();
                let p = world * Point::new(local.width() * ux, local.height() * uy);
                (h, egui::pos2(p.x as f32, p.y as f32))
            }),
            locked: false,
        }
    }

    /// Only the Scale tool takes a cursor of its own at rest, since it shares every gesture with Select.
    #[test]
    fn only_the_scale_tool_takes_a_cursor_of_its_own_at_rest() {
        assert_eq!(
            rest_cursor(Tool::Scale).1,
            Some(Bitmap::Arrow(Some(Badge::Scale)))
        );
        for tool in [Tool::Select, Tool::Hand] {
            assert_eq!(rest_cursor(tool).1, Some(Bitmap::Arrow(None)), "{tool:?}");
        }
        assert_ne!(rest_cursor(Tool::Scale).1, rest_cursor(Tool::Select).1);
    }

    /// Select and Scale differ only in what a handle drag means; no drawing tool answers `selects`.
    #[test]
    fn scale_shares_selects_gestures_and_only_its_verb_differs() {
        use crate::tools::Scaling;
        assert!(Tool::Select.selects() && Tool::Scale.selects());
        assert_eq!(Tool::Select.scaling(), Scaling::Geometry);
        assert_eq!(Tool::Scale.scaling(), Scaling::Photographic);
        assert!(!Tool::Scale.drags_a_box());
        for tool in [
            Tool::Hand,
            Tool::Frame,
            Tool::Rect,
            Tool::Ellipse,
            Tool::Polygon,
            Tool::Star,
            Tool::Line,
            Tool::Pen,
            Tool::Text,
        ] {
            assert!(!tool.selects(), "{tool:?}");
            assert_eq!(tool.scaling(), Scaling::Geometry, "{tool:?}");
        }
    }

    /// Unrotated, each corner asks for its diagonal (opposite corners share one) and each side for its axis.
    #[test]
    fn every_handle_gets_the_cursor_that_matches_its_direction() {
        use egui::CursorIcon::*;
        let h = handles_rotated(0.0);
        for (handle, want) in [
            (Handle::TopLeft, ResizeNwSe),
            (Handle::BottomRight, ResizeNwSe),
            (Handle::TopRight, ResizeNeSw),
            (Handle::BottomLeft, ResizeNeSw),
            (Handle::Top, ResizeVertical),
            (Handle::Bottom, ResizeVertical),
            (Handle::Left, ResizeHorizontal),
            (Handle::Right, ResizeHorizontal),
        ] {
            assert_eq!(resize_icon(h.screen_direction(handle)), want, "{handle:?}");
        }
    }

    /// The rotate band is outside the shape only; just inside a corner the gesture is a move.
    #[test]
    fn rotation_is_armed_outside_the_box_and_never_within_it() {
        let h = handles_for(0.0, KRect::new(0.0, 0.0, 200.0, 120.0));
        // The top-left corner sits at (0, 0); +x/+y heads into the shape.
        let inside = egui::pos2(14.0, 14.0);
        assert!(h.contains(inside), "the probe is not actually inside");
        assert_eq!(h.rotate_zone(inside), None, "rotate leaked inside the box");
        assert_eq!(h.armed(inside, false), None, "bare interior arms nothing");

        let outside = egui::pos2(-10.0, -10.0);
        assert!(!h.contains(outside));
        assert_eq!(
            h.armed(outside, false),
            Some(Armed::Rotate(Handle::TopLeft)),
            "just outside the corner must rotate"
        );
    }

    /// Ctrl turns a side into a skew; corners and the rotate band beyond them are unchanged.
    #[test]
    fn ctrl_turns_a_side_into_a_skew_and_leaves_corners_alone() {
        let h = handles_for(0.0, KRect::new(0.0, 0.0, 200.0, 120.0));
        for (probe, plain, held) in [
            // A side: resize without Ctrl, skew with it.
            (
                egui::pos2(100.0, -3.0),
                Armed::Resize(Handle::Top),
                Armed::Skew(Handle::Top),
            ),
            (
                egui::pos2(203.0, 60.0),
                Armed::Resize(Handle::Right),
                Armed::Skew(Handle::Right),
            ),
            // A corner, and the rotate band past it: the same either way.
            (
                egui::pos2(2.0, 2.0),
                Armed::Resize(Handle::TopLeft),
                Armed::Resize(Handle::TopLeft),
            ),
            (
                egui::pos2(-14.0, -3.0),
                Armed::Rotate(Handle::TopLeft),
                Armed::Rotate(Handle::TopLeft),
            ),
        ] {
            assert_eq!(h.armed(probe, false), Some(plain), "plain, at {probe:?}");
            assert_eq!(h.armed(probe, true), Some(held), "with Ctrl, at {probe:?}");
        }
    }

    /// The skew cursor runs along the side, the resize cursor's opposite on every side.
    #[test]
    fn the_skew_cursor_runs_along_the_side_a_resize_pushes() {
        use egui::CursorIcon::{ResizeHorizontal, ResizeVertical};
        let h = handles_for(0.0, KRect::new(0.0, 0.0, 200.0, 120.0));
        for (handle, across, along) in [
            (Handle::Top, ResizeVertical, ResizeHorizontal),
            (Handle::Bottom, ResizeVertical, ResizeHorizontal),
            (Handle::Left, ResizeHorizontal, ResizeVertical),
            (Handle::Right, ResizeHorizontal, ResizeVertical),
        ] {
            assert_eq!(
                resize_icon(h.screen_direction(handle)),
                across,
                "{handle:?} resize"
            );
            assert_eq!(
                resize_icon(h.screen_tangent(handle)),
                along,
                "{handle:?} skew"
            );
        }
    }

    /// Zones around a corner in priority order: the corner, the side, then the rotate band.
    #[test]
    fn corners_beat_sides_and_sides_beat_the_rotate_band() {
        let h = handles_for(0.0, KRect::new(0.0, 0.0, 200.0, 120.0));
        for (probe, want) in [
            (egui::pos2(2.0, 2.0), Armed::Resize(Handle::TopLeft)),
            // Just outside and just inside the side, so a thin shape stays resizable.
            (egui::pos2(100.0, -3.0), Armed::Resize(Handle::Top)),
            (egui::pos2(100.0, 3.0), Armed::Resize(Handle::Top)),
            (egui::pos2(203.0, 60.0), Armed::Resize(Handle::Right)),
            // Past the corner the side band has ended and the rotate band begun.
            (egui::pos2(-14.0, -3.0), Armed::Rotate(Handle::TopLeft)),
        ] {
            assert_eq!(h.armed(probe, false), Some(want), "at {probe:?}");
        }
    }

    /// The pill top sits at least `HANDLE_PICK_PX` below the box, through the real
    /// `paint_size_pill`.
    #[test]
    fn the_size_pill_hangs_clear_of_the_bottom_handles_grab_radius() {
        let box_ = egui::Rect::from_min_max(egui::pos2(100.0, 80.0), egui::pos2(300.0, 200.0));
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let out = ctx.run_ui(Default::default(), |ui| {
            paint_size_pill(
                ui.painter(),
                // The upright box's bottom edge, as `draw_create_badge` states it.
                BadgeEdge {
                    mid: egui::pos2(box_.center().x, box_.bottom()),
                    dir: egui::vec2(1.0, 0.0),
                    out: egui::vec2(0.0, 1.0),
                },
                size_label(KRect::new(0.0, 0.0, 200.0, 120.0)),
                &[],
                color::BADGE,
            );
        });

        let ground = out
            .shapes
            .iter()
            .find_map(|c| match &c.shape {
                egui::Shape::Path(p) if p.fill == color::BADGE => Some(p.visual_bounding_rect()),
                _ => None,
            })
            .expect("the pill paints a BADGE-filled polygon");
        let text = out
            .shapes
            .iter()
            .find_map(|c| match &c.shape {
                egui::Shape::Text(t) => Some(t.galley.job.text.clone()),
                _ => None,
            })
            .expect("the pill paints its label");

        assert_eq!(text, "200 × 120", "the pill quotes the box in whole units");
        assert!(
            ground.top() - box_.bottom() >= HANDLE_PICK_PX,
            "pill top is {} below the box, which does not clear the {HANDLE_PICK_PX}px handle grab",
            ground.top() - box_.bottom()
        );
        assert!(
            (ground.center().x - box_.center().x).abs() < 0.5,
            "pill centre {} against box centre {}",
            ground.center().x,
            box_.center().x
        );
    }

    /// The pill is centred on a real edge's midpoint, `GAP` clear along that edge's
    /// axes, at any turn and lean (sheared cases included), on the lowest edge.
    #[test]
    fn the_size_badge_hangs_off_a_real_edge_at_any_angle_or_lean() {
        const GAP: f32 = 11.0;
        let pill = egui::vec2(48.0, 16.0);
        // A 200×120 box centred on the screen origin, so the turn is pure.
        let local = [
            egui::pos2(-100.0, -60.0),
            egui::pos2(100.0, -60.0),
            egui::pos2(100.0, 60.0),
            egui::pos2(-100.0, 60.0),
        ];

        for (degrees, lean) in [
            (0.0_f32, 0.0_f32),
            (30.0, 0.0),
            (90.0, 0.0),
            (145.0, 0.0),
            (270.0, 0.0),
            // Sheared cases.
            (-48.56, 44.97),
            (-54.89, -67.96),
            (-57.80, -70.52),
        ] {
            let angle = degrees.to_radians();
            let (sin, cos) = angle.sin_cos();
            let k = lean.to_radians().tan();
            // Lean first, then turn, the order the gestures compose in.
            let place = |p: egui::Pos2| {
                let s = egui::pos2(p.x + k * p.y, p.y);
                egui::pos2(s.x * cos - s.y * sin, s.x * sin + s.y * cos)
            };
            let quad: [egui::Pos2; 4] = local.map(place);
            let edge = badge_edge(&quad).expect("a real quad has edges");
            let badge = badge_frame(edge, pill, GAP);
            let what = format!("{degrees}° turned, {lean}° leaning");

            // `edge.mid` must be the midpoint of one of the four edges.
            let mids: Vec<egui::Pos2> = (0..4)
                .map(|i| quad[i] + (quad[(i + 1) % 4] - quad[i]) * 0.5)
                .collect();
            assert!(
                mids.iter().any(|m| m.distance(edge.mid) < 1e-3),
                "{what}: the badge hangs off {:?}, which is no edge's midpoint",
                edge.mid
            );

            // `GAP` clear at the nearest corner and no further; on the corners, as
            // the centre distance would repeat `badge_frame`.
            let clearances: Vec<f32> = badge
                .rounded_rect(pill, 4.0)
                .iter()
                .map(|p| (*p - edge.mid).dot(edge.out))
                .collect();
            let nearest = clearances.iter().copied().fold(f32::MAX, f32::min);
            assert!(
                nearest >= GAP - 1e-3,
                "{what}: nearest pill corner {nearest} from the edge, inside GAP {GAP}"
            );
            assert!(
                nearest <= GAP + 6.0,
                "{what}: the pill floats {nearest} off an edge it should hug at {GAP}"
            );
            // Centred on it: no drift along the edge.
            let along = (badge.origin - edge.mid).dot(edge.dir);
            assert!(
                along.abs() < 1e-3,
                "{what}: badge slid {along} along the edge it is measuring"
            );
            // Outward means away from the shape, not into it.
            let centroid = quad.iter().fold(egui::Vec2::ZERO, |a, p| a + p.to_vec2()) / 4.0;
            assert!(
                (badge.origin.to_vec2() - centroid).length()
                    > (edge.mid.to_vec2() - centroid).length(),
                "{what}: the badge moved toward the middle of the shape"
            );
            // The lowest edge, not merely one of the four (flip: take the first edge → fails here).
            assert!(
                badge.origin.y > centroid.y,
                "{what}: the badge is above the middle of the shape at {:?}",
                badge.origin
            );
            let steepest = (0..4)
                .filter_map(|i| {
                    let along = quad[(i + 1) % 4] - quad[i];
                    (along.length() > 1e-6).then(|| {
                        let mid = quad[i] + along * 0.5;
                        let n = egui::vec2(-along.y, along.x).normalized();
                        let n = if n.dot(mid.to_vec2() - centroid) < 0.0 {
                            -n
                        } else {
                            n
                        };
                        n.y
                    })
                })
                .fold(f32::MIN, f32::max);
            assert!(
                edge.out.y >= steepest - 1e-4,
                "{what}: hung off an edge facing {} when one faces {steepest}",
                edge.out.y
            );
        }
    }

    /// The badge never tips past a readable slant and hangs under a real edge: swept
    /// a whole turn in 5° steps, since `badge_edge` hops edges at the boundaries.
    #[test]
    fn the_size_badge_stays_legible_and_hops_edges_as_the_shape_turns() {
        const GAP: f32 = 11.0;
        const QUARTER: f32 = std::f32::consts::FRAC_PI_2;
        let pill = egui::vec2(48.0, 16.0);
        // Not square, so a wrong edge shows up as a wrong width.
        let local = [
            egui::pos2(-100.0, -60.0),
            egui::pos2(100.0, -60.0),
            egui::pos2(100.0, 60.0),
            egui::pos2(-100.0, 60.0),
        ];

        let mut seen_widths = Vec::new();
        let mut edges = Vec::new();
        for step in 0..72 {
            let degrees = step as f32 * 5.0;
            let angle = degrees.to_radians();
            let (sin, cos) = angle.sin_cos();
            let turn = |p: egui::Pos2| egui::pos2(p.x * cos - p.y * sin, p.x * sin + p.y * cos);
            let quad: Vec<egui::Pos2> = local.iter().copied().map(turn).collect();

            let corners0: [egui::Pos2; 4] = [quad[0], quad[1], quad[2], quad[3]];
            let laid = badge_text_angle(badge_edge(&corners0).expect("edges").dir);
            // Within an eighth of a turn of upright, never upside down.
            assert!(
                laid.abs() <= QUARTER / 2.0 + 1e-4,
                "{degrees}°: badge laid out at {}°, past the readable range",
                laid.to_degrees()
            );
            // A whole number of quarter turns from the shape's angle: parallel to an edge.
            let turns = (angle - laid) / QUARTER;
            assert!(
                (turns - turns.round()).abs() < 1e-4,
                "{degrees}°: {turns} quarter turns off the shape"
            );

            let frame = Frame2::rotated(laid, egui::Pos2::ZERO);
            let oriented = frame.bounds_of(&quad);
            // Square-on in the reduced frame: 200×120 or 120×200.
            let (w, h) = (oriented.width(), oriented.height());
            assert!(
                ((w - 200.0).abs() < 1e-2 && (h - 120.0).abs() < 1e-2)
                    || ((w - 120.0).abs() < 1e-2 && (h - 200.0).abs() < 1e-2),
                "{degrees}°: the box is {w}×{h} in the badge's frame, not square-on"
            );
            seen_widths.push(w.round());

            // For a pure turn the edge is the bottom of `oriented` in this reduced frame.
            let corners: [egui::Pos2; 4] = [quad[0], quad[1], quad[2], quad[3]];
            let edge = badge_edge(&corners).expect("edges");
            let badge = badge_frame(edge, pill, GAP);
            // Clear of the edge it hangs from, not the box's bottom: at a diagonal
            // two edges tie.
            for p in badge.rounded_rect(pill, 4.0) {
                assert!(
                    (p - edge.mid).dot(edge.out) > 0.0,
                    "{degrees}°: the pill overlaps the shape at {p:?}"
                );
            }

            // Centred on a real edge, `GAP` + half a pill clear, in screen space.
            let midpoints: Vec<egui::Pos2> = (0..4)
                .map(|i| {
                    let (a, b) = (quad[i], quad[(i + 1) % 4]);
                    egui::pos2((a.x + b.x) * 0.5, (a.y + b.y) * 0.5)
                })
                .collect();
            let (nearest, d) = (0..4)
                .map(|i| (i, badge.origin.distance(midpoints[i])))
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .unwrap();
            assert!(
                (d - (GAP + pill.y * 0.5)).abs() < 1e-2,
                "{degrees}°: badge {d} from edge {nearest}, want {}",
                GAP + pill.y * 0.5
            );

            // The outward normal points most steeply down, not the midpoint lowest;
            // `quad` runs clockwise on screen, so it is `(e.y, -e.x)`.
            let down = |i: usize| {
                let e = (quad[(i + 1) % 4] - quad[i]).normalized();
                egui::vec2(e.y, -e.x).y
            };
            let steepest = (0..4).map(down).fold(f32::MIN, f32::max);
            // By steepness, not index: on the diagonals two edges tie.
            assert!(
                (down(nearest) - steepest).abs() < 1e-3,
                "{degrees}°: badge on edge {nearest}, facing {} where {steepest} was available",
                down(nearest)
            );
            edges.push(nearest);
        }
        // Both extents show up over a turn: the pill moves between long and short edges.
        assert!(seen_widths.contains(&200.0) && seen_widths.contains(&120.0));
        // Four hops in a turn, one per quarter.
        assert_eq!(
            edges.windows(2).filter(|w| w[0] != w[1]).count(),
            4,
            "{edges:?}"
        );
    }

    /// At exactly 45° the pill keeps one edge while the box is resized, though each
    /// size leaves the two lower normals a float hair apart.
    /// flip: `badge_edge` comparing `out.y` with no margin → fails at "stayed on one edge".
    #[test]
    fn the_size_badge_holds_its_edge_through_a_resize_at_45_degrees() {
        let (sin, cos) = std::f32::consts::FRAC_PI_4.sin_cos();
        let turn =
            |x: f32, y: f32| egui::pos2(400.0 + x * cos - y * sin, 300.0 + x * sin + y * cos);
        let mut outs = Vec::new();
        for step in 0..200 {
            let (w, h) = (200.0 + step as f32 * 0.37, 150.0 + step as f32 * 0.21);
            let quad = [turn(0.0, 0.0), turn(w, 0.0), turn(w, h), turn(0.0, h)];
            let edge = badge_edge(&quad).expect("edges");
            outs.push((edge.out.x > 0.0, edge.out.y));
        }
        // The fixture is the tie: both lower edges face down by the same amount.
        assert!(
            outs.iter()
                .all(|(_, y)| (y - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-4)
        );
        let first = outs[0].0;
        assert!(
            outs.iter().all(|(right, _)| *right == first),
            "stayed on one edge: {:?}",
            outs.iter().map(|o| o.0).collect::<Vec<_>>()
        );
    }

    /// The label lies along its edge, with no angle where it jumps across it; the
    /// 44/46 pair would have swung 88° under a quarter-turn reduction.
    #[test]
    fn the_badge_label_lies_along_its_edge_at_every_angle() {
        let at = |d: f32| badge_text_angle(egui::Vec2::angled(d.to_radians())).to_degrees();

        // Always parallel: the answer differs from the input by whole half turns.
        for step in 0..144 {
            let d = step as f32 * 2.5 - 180.0;
            let turns = (d - at(d)) / 180.0;
            assert!(
                (turns - turns.round()).abs() < 1e-3,
                "{d}° gave {}, which is {turns} half turns — not along the edge",
                at(d)
            );
            assert!(
                at(d).abs() <= 90.0 + 1e-3,
                "{d}° gave {}, past upside down",
                at(d)
            );
        }

        // Either side of 45° the label barely moves.
        assert!((at(44.0) - 44.0).abs() < 1e-3, "{}", at(44.0));
        assert!((at(46.0) - 46.0).abs() < 1e-3, "{}", at(46.0));
        assert!(
            (at(46.0) - at(44.0)).abs() < 3.0,
            "2° of shape turned the label {}°",
            (at(46.0) - at(44.0)).abs()
        );

        // Upright edges are left exactly alone.
        for d in [0.0, 180.0, -180.0, 360.0] {
            assert!(at(d).abs() < 1e-3, "{d}° gave {}", at(d));
        }
        // A vertical edge is the steep limit, one answer rather than a tremble.
        assert_eq!(at(90.0), at(90.0));
        assert!(at(90.0).abs() <= 90.0 + 1e-3);
    }

    /// A Shift-drawn line lands on one of eight directions exactly: `dx` and `dy`
    /// are whole numbers and equal (or one is zero), as `axial_corner` does.
    #[test]
    fn a_constrained_line_lands_on_an_exact_eighth_of_a_turn() {
        const OCTANT: f64 = std::f64::consts::TAU / 8.0;
        let start = Point::new(100.0, 100.0);
        // The step and projected length, with the grid on — `axial_corner`'s body.
        let drawn = |world: Point| {
            let d = world - start;
            let angle = (d.y.atan2(d.x) / OCTANT).round() * OCTANT;
            let step = Vec2::new(angle.cos().round(), angle.sin().round());
            let t = (d.dot(step) / step.dot(step)).round();
            start + step * t
        };

        // Near-horizontal snaps flat, and keeps the distance travelled along it.
        assert_eq!(drawn(Point::new(200.0, 105.0)), Point::new(200.0, 100.0));
        // Near-vertical, both ways.
        assert_eq!(drawn(Point::new(103.0, 200.0)), Point::new(100.0, 200.0));
        assert_eq!(drawn(Point::new(97.0, 20.0)), Point::new(100.0, 20.0));
        // Near-diagonal: (100, 90) projects to 95 along both axes.
        assert_eq!(drawn(Point::new(200.0, 190.0)), Point::new(195.0, 195.0));
        // All eight directions are reachable, and each is exact.
        for k in 0..8 {
            let a = k as f64 * OCTANT;
            let aim = start + Vec2::new(a.cos(), a.sin()) * 141.0;
            let d = drawn(aim) - start;
            assert_eq!(d.x, d.x.round(), "octant {k}: {d:?} is off the grid");
            assert_eq!(d.y, d.y.round(), "octant {k}: {d:?} is off the grid");
            // Axis-aligned or exactly diagonal, never in between.
            assert!(
                d.x == 0.0 || d.y == 0.0 || d.x.abs() == d.y.abs(),
                "octant {k}: {d:?} is not an eighth of a turn"
            );
            assert!(d.hypot() > 1.0, "octant {k}: collapsed to nothing");
        }
        // A drag that has not moved makes no line and no NaN out of `atan2`.
        assert_eq!(drawn(start), start);
    }

    /// Shift while drawing gives a square, in whichever direction the drag went,
    /// and the square encloses the pointer rather than falling short of it.
    #[test]
    fn a_constrained_draw_is_square_in_every_direction() {
        let start = Point::new(100.0, 100.0);
        // Down-right, wider than tall: the width wins and the height grows.
        assert_eq!(
            squared_corner(start, Point::new(180.0, 130.0)),
            Point::new(180.0, 180.0)
        );
        // Taller than wide: the height wins.
        assert_eq!(
            squared_corner(start, Point::new(130.0, 180.0)),
            Point::new(180.0, 180.0)
        );
        // Up-left, and the mixed diagonals: the signs are the drag's, the
        // magnitude is the larger one.
        assert_eq!(
            squared_corner(start, Point::new(20.0, 70.0)),
            Point::new(20.0, 20.0)
        );
        assert_eq!(
            squared_corner(start, Point::new(180.0, 70.0)),
            Point::new(180.0, 20.0)
        );
        assert_eq!(
            squared_corner(start, Point::new(70.0, 180.0)),
            Point::new(20.0, 180.0)
        );
        // A drag along one axis alone still yields a square, not a sliver.
        assert_eq!(
            squared_corner(start, Point::new(180.0, 100.0)),
            Point::new(180.0, 180.0)
        );
        // Degenerate: no drag, no shape, and no NaN out of `copysign`.
        assert_eq!(squared_corner(start, start), start);
    }

    /// Frame membership follows the artwork: more than half in means in, and
    /// the same rule run backwards is what lets a shape leave.
    #[test]
    fn a_layer_belongs_to_the_frame_that_covers_most_of_it() {
        let frame = NodeId::from_wire("1:1").unwrap();
        let frames = [(frame, KRect::new(0.0, 0.0, 100.0, 100.0))];
        // A 40-wide shape straddling the right edge. Its own area is 40×20.
        let straddling = |x0: f64| KRect::new(x0, 40.0, x0 + 40.0, 60.0);
        assert_eq!(
            frame_covering(straddling(70.0), &frames),
            Some(frame),
            "30 of 40 inside is in"
        );
        assert_eq!(
            frame_covering(straddling(85.0), &frames),
            None,
            "15 of 40 inside has left the frame"
        );
        // Exactly half is out: the rule is more than half, so a boundary shape does not flicker.
        assert_eq!(frame_covering(straddling(80.0), &frames), None);
        assert_eq!(frame_covering(straddling(79.0), &frames), Some(frame));
        // Clear of the frame entirely.
        assert_eq!(
            frame_covering(KRect::new(300.0, 300.0, 340.0, 320.0), &frames),
            None
        );
    }

    /// Overlapping frames: the topmost one that qualifies wins, matching what a
    /// click on the same spot would pick.
    #[test]
    fn the_topmost_qualifying_frame_wins() {
        let (under, over) = (
            NodeId::from_wire("1:1").unwrap(),
            NodeId::from_wire("1:2").unwrap(),
        );
        let frames = [
            (under, KRect::new(0.0, 0.0, 100.0, 100.0)),
            (over, KRect::new(0.0, 0.0, 100.0, 100.0)),
        ];
        let shape = KRect::new(10.0, 10.0, 30.0, 30.0);
        assert_eq!(frame_covering(shape, &frames), Some(over));
    }

    /// A nested frame is listed after its parent (`MastikApp::artboards` walks
    /// depth-first), so the topmost-qualifying rule picks the inner one.
    #[test]
    fn a_layer_inside_a_nested_frame_belongs_to_the_inner_one() {
        let (page, card) = (
            NodeId::from_wire("1:1").unwrap(),
            NodeId::from_wire("1:2").unwrap(),
        );
        // Paint order: the page, then the card sitting in a corner of it.
        let frames = [
            (page, KRect::new(0.0, 0.0, 400.0, 400.0)),
            (card, KRect::new(0.0, 0.0, 100.0, 100.0)),
        ];
        assert_eq!(
            frame_covering(KRect::new(10.0, 10.0, 30.0, 30.0), &frames),
            Some(card),
            "inside both, so it belongs to the smaller one it is really in"
        );
        // And the rest of the page still belongs to the page.
        assert_eq!(
            frame_covering(KRect::new(200.0, 200.0, 240.0, 240.0), &frames),
            Some(page)
        );
    }

    /// A zero-area layer has no half to be inside of, so no frame adopts it.
    #[test]
    fn a_degenerate_box_belongs_to_no_frame() {
        let frame = NodeId::from_wire("1:1").unwrap();
        let frames = [(frame, KRect::new(0.0, 0.0, 100.0, 100.0))];
        assert_eq!(
            frame_covering(KRect::new(50.0, 50.0, 50.0, 50.0), &frames),
            None
        );
    }

    /// The rotate ring is reachable out to the distance it claims.
    #[test]
    fn the_rotate_band_reaches_as_far_as_it_says() {
        let h = handles_for(0.0, KRect::new(0.0, 0.0, 200.0, 120.0));
        let inner = (HANDLE_PICK_PX + 1.0) / std::f32::consts::SQRT_2;
        let outer = (HANDLE_PICK_PX + ROTATE_RING_PX - 1.0) / std::f32::consts::SQRT_2;
        for d in [inner, outer] {
            assert_eq!(
                h.rotate_zone(egui::pos2(-d, -d)),
                Some(Handle::TopLeft),
                "the ring is not continuous at {d}"
            );
        }
        let past = (HANDLE_PICK_PX + ROTATE_RING_PX + 2.0) / std::f32::consts::SQRT_2;
        assert_eq!(h.rotate_zone(egui::pos2(-past, -past)), None);
    }

    /// A corner's cursor is not measured from the box centre: on a flat 200×40 box
    /// that would ask for a horizontal resize on a two-axis handle.
    #[test]
    fn a_corner_stays_diagonal_however_flat_the_box_is() {
        let h = handles_rotated(0.0);
        assert_eq!(
            resize_icon(h.screen_direction(Handle::BottomRight)),
            egui::CursorIcon::ResizeNwSe
        );
    }

    /// Cursors rotate with the node: at 90° the down-right corner takes the other diagonal.
    #[test]
    fn cursors_follow_the_nodes_rotation() {
        use egui::CursorIcon::*;
        assert_eq!(
            resize_icon(handles_rotated(90.0).screen_direction(Handle::BottomRight)),
            ResizeNeSw
        );
        // 45° puts that same corner straight down.
        assert_eq!(
            resize_icon(handles_rotated(45.0).screen_direction(Handle::BottomRight)),
            ResizeVertical
        );
    }
}

/// The layout grid overlay through `draw_layout_grids` on a headless app: the wiring
/// from `Node::grids` to the painter, the scrub buffer and the suppressing switches.
#[cfg(test)]
mod layout_grid_tests {
    use super::*;
    use mastik_core::{GridAxis, LayoutGrid, kurbo::Size};

    const FRAME: Size = Size::new(400.0, 200.0);

    /// A document that is one 400×200 frame at the origin, with `grids` on it.
    fn app_with_grids(ctx: &egui::Context, grids: Vec<LayoutGrid>) -> (MastikApp, NodeId) {
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(1);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let frame = ids.mint();
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id: frame,
                parent: root,
                index: 0,
                kind: NodeKind::Artboard {
                    size: FRAME,
                    corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            },
            Operation::SetLayoutGrids {
                id: frame,
                grids: mastik_core::keyed_by_position(grids),
            },
        ]))
        .expect("build the fixture");
        app.session.adopt_document(doc, None);
        (app, frame)
    }

    /// Every band the overlay painted, as screen rects; filtered by shape, not
    /// colour, which a document may override.
    fn bands(app: &MastikApp, ctx: &egui::Context) -> Vec<egui::Rect> {
        let area = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
        ctx.run_ui(Default::default(), |ui| {
            app.draw_layout_grids(ui.painter(), area, 1.0);
        })
        .shapes
        .into_iter()
        .filter_map(|c| match c.shape {
            egui::Shape::Path(p) => Some(p.visual_bounding_rect()),
            _ => None,
        })
        .collect()
    }

    /// Four columns reach the painter and divide the frame's width.
    #[test]
    fn a_frames_columns_reach_the_painter_and_divide_its_box() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let grid = LayoutGrid {
            count: 4,
            gutter: 0.0,
            margin: 0.0,
            ..LayoutGrid::new(GridAxis::Columns)
        };
        let (app, frame) = app_with_grids(&ctx, vec![grid]);
        let out = bands(&app, &ctx);
        assert_eq!(out.len(), 4, "four columns, four bands");

        let area = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
        let quad = app
            .selection_quad(frame, area, 1.0)
            .expect("the frame's box");
        let (left, right) = (quad[0].x, quad[1].x);
        assert!(
            (out[0].left() - left).abs() < 0.5 && (out[3].right() - right).abs() < 0.5,
            "the run spans the frame: {} to {} against {left} to {right}",
            out[0].left(),
            out[3].right()
        );
        let widths: Vec<f32> = out.iter().map(|r| r.width()).collect();
        assert!(
            widths.windows(2).all(|w| (w[0] - w[1]).abs() < 0.5),
            "four equal columns, got {widths:?}"
        );
    }

    /// The bands follow a gesture that has not committed, including a rotation.
    /// flip: read `resolved.world_transform` → fails at "the run spans the frame"
    #[test]
    fn the_bands_follow_a_frame_that_is_still_being_dragged() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let grid = LayoutGrid {
            count: 4,
            gutter: 0.0,
            margin: 0.0,
            ..LayoutGrid::new(GridAxis::Columns)
        };
        let (mut app, frame) = app_with_grids(&ctx, vec![grid]);
        let area = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
        // The invariant, asked of whatever state the app is in.
        let spans = |app: &MastikApp| {
            let out = bands(app, &ctx);
            assert_eq!(out.len(), 4, "four columns, four bands");
            let quad = app
                .selection_quad(frame, area, 1.0)
                .expect("the frame's box");
            let left = quad.iter().fold(f32::MAX, |a, p| a.min(p.x));
            let right = quad.iter().fold(f32::MIN, |a, p| a.max(p.x));
            let run_l = out.iter().fold(f32::MAX, |a, r| a.min(r.left()));
            let run_r = out.iter().fold(f32::MIN, |a, r| a.max(r.right()));
            (run_l, run_r, left, right)
        };

        let (l, r, ql, qr) = spans(&app);
        assert!(
            (l - ql).abs() < 0.5 && (r - qr).abs() < 0.5,
            "committed: the run spans the frame, {l}..{r} against {ql}..{qr}"
        );
        let resting = ql;

        // Mid-drag: moved and turned, and nothing committed.
        let moved = Affine::translate((137.0, 42.0)) * Affine::rotate(0.4);
        app.session
            .set_preview(&Transaction(vec![Operation::SetTransform {
                id: frame,
                transform: moved,
            }]));
        let before = app.session.revision();
        let (l, r, ql, qr) = spans(&app);
        assert!(
            (l - ql).abs() < 0.5 && (r - qr).abs() < 0.5,
            "mid-gesture: the run spans the frame, {l}..{r} against {ql}..{qr}"
        );
        // The frame really moved, or the assertion above is trivially true.
        assert!(
            (ql - resting).abs() > 5.0,
            "the preview left the frame at {resting}, so this test asserted nothing"
        );
        assert_eq!(
            app.session.revision(),
            before,
            "the fixture committed the gesture, so this is not a preview at all"
        );
    }

    /// A hidden grid and a hidden frame draw nothing; focus mode is a chrome
    /// switch and the grid still draws.
    /// flip: reinstate `if self.focus { return; }` → fails at "focus mode is a chrome switch"
    #[test]
    fn a_hidden_grid_and_a_hidden_frame_draw_nothing_and_focus_mode_draws_anyway() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let visible = LayoutGrid::new(GridAxis::Columns);
        let hidden = LayoutGrid {
            visible: false,
            ..visible
        };

        let (app, _) = app_with_grids(&ctx, vec![hidden]);
        assert!(bands(&app, &ctx).is_empty(), "the grid's own eye is off");

        let (mut app, frame) = app_with_grids(&ctx, vec![visible]);
        assert!(!bands(&app, &ctx).is_empty(), "the control case draws");
        app.focus = true;
        assert!(
            !bands(&app, &ctx).is_empty(),
            "focus mode is a chrome switch, not an overlay switch — the grid is \
             on the canvas and a designer editing with the panels out of the way \
             is still aligning to it (§15 D750)"
        );
        app.focus = false;

        assert!(app.session.commit(Transaction(vec![Operation::SetVisible {
            id: frame,
            visible: false,
        }])));
        assert!(
            bands(&app, &ctx).is_empty(),
            "a switched-off frame's grid is chrome over nothing, like its name tag"
        );
    }

    /// *View ▸ Show layout grid* is an outer gate that hides the bands without
    /// writing `LayoutGrid::visible`, and back on restores them.
    /// flip: write over `LayoutGrid::visible` → fails at "the switch left the document alone"
    #[test]
    fn the_workspace_switch_hides_every_band_and_spends_no_per_grid_state() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let visible = LayoutGrid::new(GridAxis::Columns);
        let hidden = LayoutGrid {
            visible: false,
            ..visible
        };

        // One of each, so a switch that wrote the document would come back with both on.
        let (mut app, frame) = app_with_grids(
            &ctx,
            vec![visible, LayoutGrid { ..hidden }, {
                let mut rows = LayoutGrid::new(GridAxis::Rows);
                rows.visible = true;
                rows
            }],
        );
        let grids_unchanged = |app: &MastikApp| {
            app.session
                .doc
                .get(frame)
                .expect("the frame")
                .grids()
                .iter()
                .map(|g| g.visible)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            grids_unchanged(&app),
            vec![true, false, true],
            "the fixture is not in the state this test is about"
        );

        let lit = bands(&app, &ctx).len();
        assert!(
            lit > 0,
            "the control case draws — two of the three grids have their eye on"
        );

        app.set_view_switch(crate::input::ViewSwitch::LayoutGrid, false);
        assert!(
            bands(&app, &ctx).is_empty(),
            "the switch takes the bands away"
        );
        assert_eq!(
            grids_unchanged(&app),
            vec![true, false, true],
            "the switch left the document alone — it is an outer gate, not a write \
             over `LayoutGrid::visible` (§15 D387's eye is per grid and saved)"
        );

        app.set_view_switch(crate::input::ViewSwitch::LayoutGrid, true);
        assert_eq!(
            bands(&app, &ctx).len(),
            lit,
            "and back on restores exactly what the eyes said, because it never \
             touched them"
        );

        // The other two gates still hold with the switch on.
        app.set_view_switch(crate::input::ViewSwitch::LayoutGrid, true);
        assert!(app.session.commit(Transaction(vec![Operation::SetVisible {
            id: frame,
            visible: false,
        }])));
        assert!(
            bands(&app, &ctx).is_empty(),
            "the frame's own eye still wins with the workspace switch on"
        );
    }

    /// The overlay reads the scrub buffer, so the bands move with the number
    /// under the hand.
    /// flip: drop the buffer read → fails at "the in-flight count is what is drawn"
    #[test]
    fn the_bands_follow_a_scrub_that_has_not_been_committed() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let grid = LayoutGrid {
            count: 4,
            gutter: 0.0,
            margin: 0.0,
            ..LayoutGrid::new(GridAxis::Columns)
        };
        let (mut app, frame) = app_with_grids(&ctx, vec![grid]);
        assert_eq!(bands(&app, &ctx).len(), 4);

        app.in_flight.grid_scrub = Some((vec![frame], 0, LayoutGrid { count: 7, ..grid }));
        assert_eq!(
            bands(&app, &ctx).len(),
            7,
            "the in-flight count is what is drawn"
        );
        // The scrub has committed nothing yet.
        assert_eq!(app.session.doc.get(frame).unwrap().grids()[0].count, 4);

        // A buffer naming a different frame is not this frame's.
        app.in_flight.grid_scrub = Some((
            vec![app.session.doc.first_page()],
            0,
            LayoutGrid { count: 7, ..grid },
        ));
        assert_eq!(bands(&app, &ctx).len(), 4);
    }
}

/// A selected grid container's track lines: `track_lines`' arithmetic, and that
/// `draw_grid_tracks` puts them over the right box while selected.
#[cfg(test)]
mod grid_track_tests {
    use super::*;
    use mastik_core::container::{Display, Grid, LaidGrid, LaidTracks};
    use mastik_core::kurbo::Size;

    const AREA: egui::Rect =
        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(800.0, 600.0));

    /// A 400×200 frame at the origin laying out `100px 1fr` columns — gap 10,
    /// padding 20, so columns at 20–120 and 130–380 — with one 20×20 rect in it.
    fn app_with_grid(ctx: &egui::Context) -> (MastikApp, NodeId) {
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(1);
        let root = ids.mint();
        let (frame, item) = (ids.mint(), ids.mint());
        let mut doc = Document::new(root);
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id: frame,
                parent: root,
                index: 0,
                kind: NodeKind::Artboard {
                    size: Size::new(400.0, 200.0),
                    corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            },
            Operation::CreateNode {
                id: item,
                parent: frame,
                index: 0,
                kind: NodeKind::Rect {
                    size: Size::new(20.0, 20.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            },
            Operation::SetDisplay {
                id: frame,
                display: Some(Display::Grid(Grid {
                    columns: mastik_core::container::parse_tracks("100px 1fr").unwrap(),
                    column_gap: 10.0,
                    padding: [20.0; 4],
                    ..Default::default()
                })),
            },
        ]))
        .expect("build the fixture");
        app.session.adopt_document(doc, None);
        // The canvas the size of `AREA`: the lines are cut to the view.
        app.canvas_px = (800, 600);
        (app, frame)
    }

    /// The screen x of every vertical line the overlay drew, and how many gap
    /// bands — the only `convex_polygon`s it makes.
    fn drawn(app: &MastikApp, ctx: &egui::Context) -> (Vec<f32>, usize) {
        let shapes = ctx
            .run_ui(Default::default(), |ui| {
                app.draw_grid_tracks(ui.painter(), AREA, 1.0);
            })
            .shapes;
        let mut xs: Vec<f32> = Vec::new();
        let mut bands = 0;
        for c in shapes {
            match c.shape {
                egui::Shape::LineSegment { points: [a, b], .. } if (a.x - b.x).abs() < 0.01 => {
                    if !xs.iter().any(|x| (x - a.x).abs() < 0.01) {
                        xs.push(a.x);
                    }
                }
                egui::Shape::Path(_) => bands += 1,
                _ => {}
            }
        }
        xs.sort_by(f32::total_cmp);
        (xs, bands)
    }

    fn screen_x(app: &MastikApp, x: f64) -> f32 {
        app.to_screen(Point::new(x, 0.0), AREA, 1.0).x
    }

    /// A selected grid draws a line per column edge and a band in its gap; an
    /// unselected one nothing until an item moves; under an Alt-drag a copied
    /// container's lines ride the copy and a copied item's container stays.
    /// flip: apply the offset to every subject → fails at "an item's container stays"
    #[test]
    fn a_selected_grid_draws_its_column_edges_and_gap() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, frame) = app_with_grid(&ctx);
        assert_eq!(drawn(&app, &ctx), (Vec::new(), 0), "nothing selected");
        app.session.selection.set(vec![frame]);
        let (xs, bands) = drawn(&app, &ctx);
        let want: Vec<f32> = [20.0, 120.0, 130.0, 380.0]
            .map(|x| screen_x(&app, x))
            .to_vec();
        assert_eq!(xs.len(), 4, "four column edges: {xs:?}");
        for (x, w) in xs.iter().zip(&want) {
            assert!((x - w).abs() < 0.01, "{xs:?} against {want:?}");
        }
        assert_eq!(bands, 1, "one column gap, and no row gap");

        // An item draws nothing until moved, then its container's lines.
        let item = app.session.doc.get(frame).unwrap().children()[0];
        app.session.selection.set(vec![item]);
        assert_eq!(drawn(&app, &ctx), (Vec::new(), 0), "an item at rest");
        app.drag = Drag::Move {
            anchor: Point::ZERO,
        };
        let moving = drawn(&app, &ctx).0;
        assert_eq!(moving.len(), 4, "its container's, while it moves");

        // An Alt-drag carries a copy 50 right.
        app.alt_clone = Some(AltClone {
            copies: Vec::new(),
            delta: Vec2::new(50.0, 0.0),
        });
        assert_eq!(drawn(&app, &ctx).0, moving, "an item's container stays");
        app.session.selection.set(vec![frame]);
        let copied = drawn(&app, &ctx).0;
        let shift = screen_x(&app, 70.0) - screen_x(&app, 20.0);
        assert!(
            (copied[0] - (moving[0] + shift)).abs() < 0.01,
            "a copied container's ride the copy: {copied:?} from {moving:?}"
        );
    }

    /// The lines follow a resize's preview: 600 wide moves the `1fr` column's end to 580.
    /// flip: read `build::laid_grid` → fails at "the fr column's end follows the drag"
    #[test]
    fn the_lines_follow_a_resize_preview() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, frame) = app_with_grid(&ctx);
        app.session.selection.set(vec![frame]);
        app.session
            .set_preview(&Transaction(vec![Operation::SetGeometry {
                id: frame,
                geometry: mastik_core::GeometryPatch::Size(Size::new(600.0, 200.0)),
            }]));
        let (xs, _) = drawn(&app, &ctx);
        let last = *xs.last().expect("lines");
        assert!(
            (last - screen_x(&app, 580.0)).abs() < 0.01,
            "the fr column's end follows the drag: {xs:?}"
        );
    }

    /// `track_lines` draws each edge once, dashed wherever an explicit track has it,
    /// and a band in each gap (implicit rows before and after the template).
    /// flip: drop the `edge.1 |= …` merge → fails at "an edge an explicit track shares is dashed"
    #[test]
    fn track_lines_merge_edges_and_mark_the_explicit_ones() {
        let tracks = |spans: Vec<(f64, f64)>, before, explicit| LaidTracks {
            spans,
            before,
            explicit,
        };
        let grid = LaidGrid {
            columns: tracks(vec![(20.0, 120.0), (130.0, 210.0), (220.0, 380.0)], 0, 3),
            rows: tracks(
                vec![(0.0, 20.0), (20.0, 70.0), (80.0, 120.0), (120.0, 140.0)],
                1,
                2,
            ),
            areas: Vec::new(),
        };
        let out = MastikApp::track_lines(&grid, KRect::new(0.0, 0.0, 400.0, 200.0));
        let vertical: Vec<(f64, f64, f64, bool)> = out
            .lines
            .iter()
            .filter(|(a, b, _)| a.x == b.x)
            .map(|(a, b, e)| (a.x, a.y, b.y, *e))
            .collect();
        assert_eq!(
            vertical.iter().map(|v| v.0).collect::<Vec<_>>(),
            vec![20.0, 120.0, 130.0, 210.0, 220.0, 380.0]
        );
        assert!(
            vertical.iter().all(|v| v.1 == 0.0 && v.2 == 140.0 && v.3),
            "every column edge crosses the rows' run, dashed: {vertical:?}"
        );
        let horizontal: Vec<(f64, bool)> = out
            .lines
            .iter()
            .filter(|(a, b, _)| a.y == b.y)
            .map(|(a, b, e)| {
                assert_eq!((a.x, b.x), (20.0, 380.0), "across the columns' run");
                (a.y, *e)
            })
            .collect();
        assert_eq!(
            horizontal,
            vec![
                (0.0, false),
                (20.0, true),
                (70.0, true),
                (80.0, true),
                (120.0, true),
                (140.0, false),
            ],
            "an edge an explicit track shares is dashed, each edge once"
        );
        assert_eq!(
            out.gaps,
            vec![
                KRect::new(120.0, 0.0, 130.0, 140.0),
                KRect::new(210.0, 0.0, 220.0, 140.0),
                KRect::new(20.0, 70.0, 380.0, 80.0),
            ]
        );
    }

    /// Every segment the overlay drew, as its two screen ends.
    fn segments(app: &MastikApp, ctx: &egui::Context) -> Vec<[egui::Pos2; 2]> {
        ctx.run_ui(Default::default(), |ui| {
            app.draw_grid_tracks(ui.painter(), AREA, 1.0);
        })
        .shapes
        .into_iter()
        .filter_map(|c| match c.shape {
            egui::Shape::LineSegment { points, .. } => Some(points),
            _ => None,
        })
        .collect()
    }

    /// The lines follow their container moved 50 right and turned a quarter in the preview.
    /// flip: read `resolved.world_transform` → fails at "moved 50 right"
    #[test]
    fn the_lines_follow_their_container_moved_and_turned() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, frame) = app_with_grid(&ctx);
        app.session.selection.set(vec![frame]);
        let at_rest = drawn(&app, &ctx).0;
        app.session
            .set_preview(&Transaction(vec![Operation::SetTransform {
                id: frame,
                transform: Affine::translate((50.0, 0.0)),
            }]));
        let moved = drawn(&app, &ctx).0;
        let shift = screen_x(&app, 70.0) - screen_x(&app, 20.0);
        assert_eq!(moved.len(), 4);
        for (m, r) in moved.iter().zip(&at_rest) {
            assert!((m - (r + shift)).abs() < 0.01, "moved 50 right: {moved:?}");
        }

        app.session
            .set_preview(&Transaction(vec![Operation::SetTransform {
                id: frame,
                // 305 right to stay in view and put the turned row edges off every
                // column edge.
                transform: Affine::translate((305.0, 0.0))
                    * Affine::rotate(std::f64::consts::FRAC_PI_2),
            }]));
        // None sits where a column was.
        let upright = drawn(&app, &ctx).0;
        assert!(
            at_rest
                .iter()
                .all(|c| upright.iter().all(|u| (u - c).abs() > 0.01)),
            "no column edge left upright: {upright:?}"
        );
        let y = |v: f64| app.to_screen(Point::new(0.0, v), AREA, 1.0).y;
        let mut across: Vec<f32> = Vec::new();
        for [a, b] in segments(&app, &ctx) {
            if (a.y - b.y).abs() < 0.01 && !across.iter().any(|v| (v - a.y).abs() < 0.01) {
                across.push(a.y);
            }
        }
        for want in [20.0, 120.0, 130.0, 380.0] {
            assert!(
                across.iter().any(|v| (v - y(want)).abs() < 0.01),
                "a column edge laid across at {want}: {across:?}"
            );
        }
    }

    /// Explicit edges are dashed (4pt) and implicit ones dotted (1.5pt).
    /// flip: swap dash and dot → fails at "the columns dashed"
    #[test]
    fn explicit_edges_are_dashed_and_implicit_ones_dotted() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, frame) = app_with_grid(&ctx);
        app.session.selection.set(vec![frame]);
        let (mut upright, mut level) = (0.0_f32, 0.0_f32);
        for [a, b] in segments(&app, &ctx) {
            let length = (b - a).length();
            if (a.x - b.x).abs() < 0.01 {
                upright = upright.max(length);
            } else {
                level = level.max(length);
            }
        }
        assert!(
            (upright - 4.0).abs() < 0.01,
            "the columns dashed: {upright}"
        );
        assert!(
            (level - 1.5).abs() < 0.01,
            "the implicit row dotted: {level}"
        );
    }

    /// Under an inspector edit's hold, the lines stay for a scrub of the container's
    /// own layout and go for any other, and return on release.
    /// flip: the hold hides every subject → fails at "a gap scrub keeps them"; ignore the hold → "an opacity scrub hides them"
    #[test]
    fn a_layout_scrub_keeps_the_lines_and_any_other_hides_them() {
        use crate::app::ChromeHold;
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, frame) = app_with_grid(&ctx);
        app.session.selection.set(vec![frame]);
        app.chrome_hold = ChromeHold::Scrubbing;
        let Some(Display::Grid(g)) = app.session.doc.get(frame).unwrap().display().cloned() else {
            panic!("the fixture's grid");
        };
        app.session
            .set_preview(&Transaction(vec![Operation::SetDisplay {
                id: frame,
                display: Some(Display::Grid(Grid {
                    column_gap: 40.0,
                    ..g
                })),
            }]));
        let xs = drawn(&app, &ctx).0;
        assert!(
            xs.iter().any(|x| (x - screen_x(&app, 160.0)).abs() < 0.01),
            "a gap scrub keeps them: {xs:?}"
        );
        app.session
            .set_preview(&Transaction(vec![Operation::SetOpacity {
                id: frame,
                opacity: 0.5,
            }]));
        assert_eq!(
            drawn(&app, &ctx),
            (Vec::new(), 0),
            "an opacity scrub hides them"
        );
        app.session.clear_gesture_preview();
        assert_eq!(drawn(&app, &ctx).0.len(), 4, "and they are back on release");
    }

    /// While an item is moved, its container's lines are the grid the drop reads:
    /// the drawn column under the moved centre is the one the drop writes.
    /// flip: read the container from `ov.laid_grid` → fails at "the drawn column under the centre is the one the drop writes"
    #[test]
    fn a_moved_items_lines_are_the_grid_its_drop_reads() {
        use mastik_core::container::parse_tracks;
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut app = MastikApp::headless(&ctx);
        let mut ids = mastik_core::IdSource::new(1);
        let root = ids.mint();
        let frame = ids.mint();
        let mut doc = Document::new(root);
        let mut ops = vec![Operation::CreateNode {
            id: frame,
            parent: root,
            index: 0,
            kind: NodeKind::Artboard {
                size: Size::new(400.0, 100.0),
                corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: None,
        }];
        let mut items = Vec::new();
        for (i, w) in [200.0, 20.0, 20.0].into_iter().enumerate() {
            let id = ids.mint();
            items.push(id);
            ops.push(Operation::CreateNode {
                id,
                parent: frame,
                index: i,
                kind: NodeKind::Rect {
                    size: Size::new(w, 20.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            });
        }
        ops.push(Operation::SetDisplay {
            id: frame,
            display: Some(Display::Grid(Grid {
                columns: parse_tracks("auto auto auto").unwrap(),
                ..Default::default()
            })),
        });
        doc.apply(&Transaction(ops)).expect("build the fixture");
        app.session.adopt_document(doc, None);
        app.canvas_px = (800, 600);
        let b = items[1];
        let centre = app.session.resolved.world_bounds(b).unwrap().center();
        assert!(
            (centre.x - 263.33).abs() < 0.01,
            "b in the second: {centre:?}"
        );

        let delta = Vec2::new(-110.0, 0.0);
        app.session.selection.set(vec![b]);
        let preview = app.move_preview_tx(delta).expect("a preview");
        app.session.set_preview(&preview);
        app.drag = Drag::Move {
            anchor: Point::ZERO,
        };
        let xs = drawn(&app, &ctx).0;
        assert_eq!(xs.len(), 4, "three columns' edges: {xs:?}");
        let cx = screen_x(&app, centre.x + delta.x);
        let under = xs.windows(2).position(|w| w[0] <= cx && cx < w[1]);
        assert_eq!(
            under,
            Some(0),
            "the drawn column under the centre is the one the drop writes: {xs:?} at {cx}"
        );

        app.session.clear_gesture_preview();
        app.drag = Drag::None;
        let tx = app.move_tx(delta);
        app.session.commit(tx);
        let laid = mastik_core::build::laid_grid(&app.session.doc, frame).unwrap();
        let area = laid.areas.iter().find(|(n, _)| *n == b).unwrap().1;
        assert_eq!(area[0], 1, "and the drop wrote the first column");
    }

    /// A grid's lines cost what is on screen: a few hundred shapes at 256×, dash
    /// phase fixed under a pan, and no layout pass (`GRIDS_LAID`) for an
    /// off-screen container.
    /// flip: `dashed_in_view` returns `[a, b]` → fails at "a few hundred at 256×"; cut starts at `t0` → "whole periods from the top"; container cull off → "and no layout pass for it either"
    #[test]
    fn the_lines_are_cut_to_the_view_and_hold_their_dashes_still() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, frame) = app_with_grid(&ctx);
        app.session.selection.set(vec![frame]);
        let count = |app: &MastikApp| {
            ctx.run_ui(Default::default(), |ui| {
                app.draw_grid_tracks(ui.painter(), AREA, 1.0);
            })
            .shapes
            .len()
        };
        app.session.camera.zoom = 256.0;
        app.session.camera.center = Point::new(20.0, 100.0);
        let zoomed = count(&app);
        assert!(
            zoomed > 0 && zoomed < 1500,
            "a few hundred at 256×: {zoomed}"
        );

        // The first column edge, x 20, runs down from the row's top.
        let grid = mastik_core::build::laid_grid(&app.session.doc, frame).unwrap();
        let top = grid.rows.spans[0].0;
        for pan in [0.0, 0.0013] {
            app.session.camera.center = Point::new(20.0, 100.0 + pan);
            let from = app.to_screen(Point::new(20.0, top), AREA, 1.0);
            let starts: Vec<f32> = segments(&app, &ctx)
                .into_iter()
                .filter(|[a, b]| (a.x - from.x).abs() < 0.01 && (b.x - from.x).abs() < 0.01)
                .map(|[a, b]| a.y.min(b.y))
                .collect();
            assert!(starts.len() > 10, "the edge is drawn: {starts:?}");
            for s in starts {
                let periods = (s - from.y) / 7.0;
                assert!(
                    (periods - periods.round()).abs() < 0.01,
                    "whole periods from the top at pan {pan}: {s} from {}",
                    from.y
                );
            }
        }

        app.session.camera.zoom = 1.0;
        let laid = || GRIDS_LAID.with(|n| n.get());
        let before = laid();
        count(&app);
        assert_eq!(laid(), before + 1, "the control: on screen, laid once");
        app.session.camera.center = Point::new(1.0e6, 1.0e6);
        let before = laid();
        assert_eq!(count(&app), 0, "nothing off screen");
        assert_eq!(laid(), before, "and no layout pass for it either");
    }
}

#[cfg(test)]
mod paste_text_tests {
    use super::*;

    /// A root, a frame, a group in the frame, a rect in the group, and a rect
    /// straight on the canvas, returned in that order.
    fn nested() -> (Document, [NodeId; 5]) {
        let mut ids = mastik_core::IdSource::new(1);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let (frame, group, deep, loose) = (ids.mint(), ids.mint(), ids.mint(), ids.mint());
        let rect = || NodeKind::Rect {
            size: mastik_core::kurbo::Size::new(10.0, 10.0),
            corner_radii: Default::default(),
            corner_smoothing: 0.0,
        };
        let create = |id, parent, index, kind| Operation::CreateNode {
            id,
            parent,
            index,
            kind,
            transform: None,
            name: None,
        };
        doc.apply(&Transaction(vec![
            create(
                frame,
                root,
                0,
                NodeKind::Artboard {
                    size: mastik_core::kurbo::Size::new(100.0, 100.0),
                    corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
            ),
            create(group, frame, 0, NodeKind::Group),
            create(deep, group, 0, rect()),
            create(loose, root, 1, rect()),
        ]))
        .expect("the fixture builds");
        (doc, [root, frame, group, deep, loose])
    }

    /// A selected frame answers with itself, and a layer inside one with its frame.
    /// flip: seed the walk from `parent()` → fails at the first assertion only
    #[test]
    fn the_frame_a_paste_is_aimed_at_is_the_one_the_selection_is_or_is_inside() {
        let (doc, [root, frame, group, deep, loose]) = nested();

        assert_eq!(
            enclosing_artboard(&doc, frame),
            Some(frame),
            "a selected frame is the frame — the case the old rule was the only one to get right"
        );
        assert_eq!(
            enclosing_artboard(&doc, group),
            Some(frame),
            "a group inside it hands over the frame"
        );
        assert_eq!(
            enclosing_artboard(&doc, deep),
            Some(frame),
            "and so does a shape two levels down"
        );

        // The bare canvas.
        assert_eq!(
            enclosing_artboard(&doc, loose),
            None,
            "a shape on the canvas is in no frame, and must not borrow one"
        );
        assert_eq!(
            enclosing_artboard(&doc, root),
            None,
            "the root is not a frame"
        );
    }

    /// A panel Paste lands above the clicked row, which is `+ 1`; the two `None`
    /// cases are what the fallback in `paste_clipboard_beside` rests on.
    /// flip: `position(id)` without `+ 1` → fails at all four slot assertions
    #[test]
    fn a_panel_paste_lands_in_the_slot_above_the_clicked_row() {
        let (doc, [root, frame, group, deep, loose]) = nested();

        assert_eq!(
            doc.get(root).map(|n| n.children().to_vec()),
            Some(vec![frame, loose])
        );
        assert_eq!(
            doc.get(frame).map(|n| n.children().to_vec()),
            Some(vec![group])
        );

        // `loose` sits at 1, so "above" is 2 and "at" is 1.
        assert_eq!(sibling_slot_above(&doc, loose), Some((root, 2)));
        assert_eq!(sibling_slot_above(&doc, frame), Some((root, 1)));
        // The parent is the clicked row's, so a row inside a group pastes into it.
        assert_eq!(sibling_slot_above(&doc, group), Some((frame, 1)));
        assert_eq!(sibling_slot_above(&doc, deep), Some((group, 1)));

        // The two with no answer.
        assert_eq!(
            sibling_slot_above(&doc, root),
            None,
            "the root has no siblings to sit beside"
        );
        assert_eq!(
            sibling_slot_above(&doc, NodeId { actor: 99, seq: 99 }),
            None,
            "and neither has a row that is not in the document"
        );
    }

    /// The box is centred, not the node's origin (default text's trimmed origin
    /// sits 4.54 units above its box).
    /// flip: drop the `box_offset` term → the first assertion passes, the second is 4.54 out
    #[test]
    fn a_pasted_layer_centres_its_box_and_not_its_origin() {
        let centre = Point::new(100.0, 100.0);
        let size = mastik_core::kurbo::Size::new(55.11, 17.46);

        // Untrimmed: the box *is* the origin, so this is plain centring.
        assert_eq!(
            centred_paste_origin(centre, size, Vec2::ZERO),
            Vec2::new(100.0 - 55.11 / 2.0, 100.0 - 17.46 / 2.0),
            "the fixture: with no trim the two points coincide"
        );

        // Trimmed, which is what `default_text_parts` actually produces.
        let origin = centred_paste_origin(centre, size, Vec2::new(0.0, 4.54));
        assert_eq!(
            origin.y + 4.54 + 17.46 / 2.0,
            100.0,
            "the box's own centre has to land on the point, not the node's origin"
        );
    }
}

#[cfg(test)]
mod image_name_tests {
    use super::*;

    /// A document whose root already holds children with these names.
    fn doc_with(names: &[&str]) -> (Document, NodeId) {
        let mut ids = mastik_core::IdSource::new(1);
        let root = ids.mint();
        let mut doc = Document::new(root);
        for (i, name) in names.iter().enumerate() {
            let id = ids.mint();
            doc.apply(&Transaction(vec![Operation::CreateNode {
                id,
                parent: root,
                index: i,
                kind: NodeKind::Rect {
                    size: mastik_core::kurbo::Size::new(10.0, 10.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: Some((*name).to_string()),
            }]))
            .expect("a named sibling");
        }
        (doc, root)
    }

    /// A picture with no name of its own is numbered `Image N`, not `Rectangle N`
    /// (an image is a fill on a Rect), taking the lowest free number.
    #[test]
    fn a_picture_that_arrived_without_a_name_is_numbered_image() {
        let (doc, root) = doc_with(&[]);
        assert_eq!(image_layer_name(&doc, root, None), "Image 1");

        let (doc, root) = doc_with(&["Image 1", "Image 2"]);
        assert_eq!(image_layer_name(&doc, root, None), "Image 3");

        // The lowest free number fills the hole.
        let (doc, root) = doc_with(&["Image 1", "Image 3"]);
        assert_eq!(image_layer_name(&doc, root, None), "Image 2");
    }

    /// A filename is identity and survives, even when a sibling has the same name.
    #[test]
    fn a_picture_that_arrived_with_a_filename_keeps_it() {
        let (doc, root) = doc_with(&[]);
        assert_eq!(
            image_layer_name(&doc, root, Some("hero.png".into())),
            "hero.png"
        );
        let (doc, root) = doc_with(&["hero.png"]);
        assert_eq!(
            image_layer_name(&doc, root, Some("hero.png".into())),
            "hero.png"
        );
    }
}

#[cfg(test)]
mod drop_label_tests {
    use super::*;

    /// A hovering SVG or PDF is announced as an import and never as a picture
    /// replace; a mix is counted as files.
    #[test]
    fn a_hovering_svg_is_an_import() {
        assert_eq!(drop_label(1, 1, 0, None), "Import SVG");
        assert_eq!(drop_label(1, 0, 1, None), "Import PDF");
        assert_eq!(drop_label(2, 2, 0, None), "Import 2 SVGs");
        assert_eq!(drop_label(2, 0, 2, None), "Import 2 PDFs");
        assert_eq!(drop_label(2, 1, 1, None), "Import 2 files");
        assert_eq!(drop_label(3, 1, 0, None), "Place 3 files");
        assert_eq!(drop_label(2, 0, 0, None), "Place 2 images");
        let svg = egui::HoveredFile {
            path: Some("C:/art/Logo.SVG".into()),
            ..Default::default()
        };
        let pdf = egui::HoveredFile {
            mime: "application/pdf".into(),
            ..Default::default()
        };
        let png = egui::HoveredFile {
            path: Some("C:/art/logo.png".into()),
            ..Default::default()
        };
        assert!(hovers_svg(&svg) && !hovers_svg(&png));
        let ai = egui::HoveredFile {
            path: Some("C:/art/Logo.ai".into()),
            ..Default::default()
        };
        assert!(hovers_pdf(&pdf) && hovers_pdf(&ai) && !hovers_pdf(&svg) && !hovers_pdf(&png));
    }

    /// The pill `paint_drop_label` paints, as a screen rect.
    fn pill(canvas: egui::Rect, at: egui::Pos2) -> egui::Rect {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        ctx.run_ui(Default::default(), |ui| {
            paint_drop_label(ui.painter(), canvas, at, "Replace image in Photograph");
        })
        .shapes
        .into_iter()
        .find_map(|c| match c.shape {
            egui::Shape::Rect(r) => Some(r.rect),
            _ => None,
        })
        .expect("the label painted no pill")
    }

    /// The pill stays inside the canvas however far off its anchor is; the anchor is only a preference.
    #[test]
    fn the_label_stays_inside_the_canvas_however_far_off_its_anchor_is() {
        let canvas = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(900.0, 600.0));
        for at in [
            egui::pos2(4000.0, -3000.0),
            egui::pos2(-4000.0, 3000.0),
            canvas.center(),
        ] {
            let pill = pill(canvas, at);
            assert!(
                canvas.contains_rect(pill),
                "anchored at {at:?} the pill landed at {pill:?}, outside the {canvas:?} canvas"
            );
        }
    }

    /// A canvas smaller than the pill centres it; `egui::Rect::clamp` would panic here.
    #[test]
    fn a_canvas_too_small_for_the_pill_centres_it_rather_than_panicking() {
        let canvas = egui::Rect::from_min_size(egui::pos2(20.0, 10.0), egui::vec2(60.0, 30.0));
        let pill = pill(canvas, egui::pos2(4000.0, -3000.0));
        let off = (pill.center() - canvas.center()).abs();
        assert!(
            off.max_elem() < 0.5,
            "the pill went to {:?} rather than the canvas centre {:?}",
            pill.center(),
            canvas.center()
        );
    }

    /// The desktop cursor maps into egui space at a scale factor of 1.5, where the
    /// wrong order of scaling and subtracting differs.
    #[test]
    fn the_desktop_cursor_lands_in_egui_space_at_a_scale_factor_that_is_not_one() {
        let inner = egui::Rect::from_min_size(egui::pos2(100.0, 50.0), egui::vec2(800.0, 600.0));
        let at = screen_pos_of_desktop_px((450.0, 375.0), inner, 1.5);
        assert!(
            (at - egui::pos2(200.0, 200.0)).abs().max_elem() < 0.01,
            "the cursor mapped to {at:?} rather than 200,200 inside the client area"
        );
    }

    /// The client area's top-left is egui's origin, whatever the desktop thinks.
    #[test]
    fn the_client_areas_top_left_is_the_origin_of_egui_space() {
        let inner = egui::Rect::from_min_size(egui::pos2(100.0, 50.0), egui::vec2(800.0, 600.0));
        let at = screen_pos_of_desktop_px((150.0, 75.0), inner, 1.5);
        assert!(
            at.to_vec2().abs().max_elem() < 0.01,
            "the window's own corner mapped to {at:?} rather than the origin"
        );
    }
}

#[cfg(test)]
mod autopan_tests {
    use super::*;
    use crate::preview::Drag;

    /// An 800x600 canvas at the window origin.
    const RECT: egui::Rect = egui::Rect {
        min: egui::Pos2 { x: 0.0, y: 0.0 },
        max: egui::Pos2 { x: 800.0, y: 600.0 },
    };

    /// The view travels toward the pointer: `pan_pixels` takes the delta the
    /// content moves by, so the sign is asserted through the camera.
    #[test]
    fn scrolling_into_an_edge_moves_the_view_that_way() {
        for (label, p, dx, dy) in [
            ("right", egui::pos2(799.0, 300.0), true, false),
            ("left", egui::pos2(1.0, 300.0), true, false),
            ("bottom", egui::pos2(400.0, 599.0), false, true),
            ("top", egui::pos2(400.0, 1.0), false, true),
        ] {
            let pan = autopan_delta(p, RECT, 1.0 / 60.0, 1.0).expect("inside the band");
            let mut cam = crate::view::Camera::default();
            let before = cam.center;
            cam.pan_pixels(pan);
            let moved = cam.center - before;
            if dx {
                let toward = (p.x - RECT.center().x).signum();
                assert!(
                    moved.x.signum() == f64::from(toward) && moved.y == 0.0,
                    "{label}: view moved {moved:?}, expected x toward {toward}"
                );
            }
            if dy {
                let toward = (p.y - RECT.center().y).signum();
                assert!(
                    moved.y.signum() == f64::from(toward) && moved.x == 0.0,
                    "{label}: view moved {moved:?}, expected y toward {toward}"
                );
            }
        }
    }

    /// Clear of both bands is no scroll, or every drag would drift.
    #[test]
    fn the_middle_of_the_canvas_does_not_scroll() {
        assert!(autopan_delta(egui::pos2(400.0, 300.0), RECT, 1.0 / 60.0, 1.0).is_none());
        // The band's inner lip, on both axes.
        let lip = egui::pos2(RECT.right() - AUTOPAN_BAND, RECT.bottom() - AUTOPAN_BAND);
        assert!(autopan_delta(lip, RECT, 1.0 / 60.0, 1.0).is_none());
    }

    /// The ramp is quadratic: half way into the band is a quarter speed.
    #[test]
    fn the_ramp_is_quadratic_and_clamps_past_the_edge() {
        let at = |x: f32| autopan_axis(x, 0.0, 800.0);
        let full = at(800.0);
        assert!((full - AUTOPAN_MAX).abs() < 1e-3, "at the edge: {full}");
        let half = at(800.0 - AUTOPAN_BAND / 2.0);
        assert!(
            (half - AUTOPAN_MAX / 4.0).abs() < 1e-3,
            "half into the band should be a quarter speed, got {half}"
        );
        assert!(
            (at(1200.0) - full).abs() < 1e-3,
            "400px past the window is not forty times faster"
        );
        assert_eq!(at(-400.0), -full, "and the same on the way out the left");
    }

    /// A canvas narrower than two bands scrolls in neither direction.
    #[test]
    fn a_canvas_too_narrow_for_two_bands_does_not_scroll() {
        let thin = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(40.0, 600.0));
        assert!(autopan_delta(egui::pos2(20.0, 300.0), thin, 1.0 / 60.0, 1.0).is_none());
    }

    /// A hitch must not throw the view across the document (the clamp is the caller's).
    #[test]
    fn a_long_frame_is_clamped_before_it_becomes_a_leap() {
        let p = egui::pos2(799.0, 300.0);
        let frame = |dt: f32| {
            autopan_delta(p, RECT, dt.min(AUTOPAN_MAX_DT), 1.0)
                .unwrap()
                .x
                .abs()
        };
        let normal = frame(1.0 / 60.0);
        assert!(frame(0.5) < normal * 5.0, "clamped to {AUTOPAN_MAX_DT}s");
        assert!(
            frame(0.5) > normal,
            "but a slow frame does still move further"
        );
    }

    /// Which gestures auto-pan and which are exempt, `Drag::Guide` and `PointRotate` included.
    /// flip: drop `PointRotate` or `Guide` from the `matches!` → fails naming that case
    #[test]
    fn panning_and_rotating_do_not_autopan() {
        assert!(!Drag::None.autopans());
        assert!(
            !Drag::Pan.autopans(),
            "the hand is already moving the view; the band's speed would add to it"
        );
        assert!(
            !Drag::Rotate {
                target: crate::preview::Target::Selection,
                pivot: mastik_core::kurbo::Point::ZERO,
                start: 0.0,
                turn: Affine::IDENTITY,
            }
            .autopans(),
            "a rotation turns around a pivot and never needs more room"
        );
        assert!(
            !Drag::PointRotate {
                id: mastik_core::NodeId::from_wire("1:1").unwrap(),
                pivot: mastik_core::kurbo::Point::ZERO,
                start: 0.0,
            }
            .autopans(),
            "a point rotation turns about a fixed pivot on exactly the argument \
             that exempts `Drag::Rotate`, and auto-panned 42.23 px for months \
             (§15 D760)"
        );
        assert!(
            !Drag::Guide(crate::preview::GuideDrag {
                id: None,
                axis: mastik_core::GuideAxis::Vertical,
                position: 0.0,
                owner: mastik_core::NodeId::from_wire("1:1").unwrap(),
                grab: mastik_core::kurbo::Vec2::ZERO,
                discarding: false,
                left_ruler: false,
                rulers_shown: true,
                copying: false,
            })
            .autopans(),
            "a guide's band and its home are the same place (§15 D303) — exempt \
             since then, and asserted by nothing until D760"
        );
        assert!(
            Drag::Move {
                anchor: mastik_core::kurbo::Point::ZERO
            }
            .autopans()
        );
        assert!(
            Drag::Marquee {
                origin: mastik_core::kurbo::Point::ZERO,
                mode: MarqueeMode::Replace,
                base: Default::default(),
                points: None,
                lasso: None,
            }
            .autopans()
        );
        assert!(Drag::TextSelect.autopans());
    }

    /// A hovered marker is heavier, not bigger, measured through the tessellator
    /// because a stroked circle reaches `r + w`, not `r + w/2`.
    #[test]
    fn the_hover_weight_does_not_change_a_markers_silhouette() {
        fn bounds(shape: egui::Shape) -> egui::Rect {
            let mut mesh = egui::epaint::Mesh::default();
            egui::epaint::Tessellator::new(
                1.0,
                egui::epaint::TessellationOptions::default(),
                [1, 1],
                Vec::new(),
            )
            .tessellate_shape(shape, &mut mesh);
            let mut r = egui::Rect::NOTHING;
            for v in &mesh.vertices {
                r.extend_with(v.pos);
            }
            r
        }

        let at = egui::pos2(50.0, 50.0);
        let marker = |weight: f32| {
            let stroke = egui::Stroke::new(weight, egui::Color32::WHITE);
            (
                bounds(egui::Shape::rect_stroke(
                    egui::Rect::from_center_size(at, egui::Vec2::splat(POINT_PX)),
                    egui::CornerRadius::ZERO,
                    stroke,
                    egui::StrokeKind::Inside,
                )),
                bounds(egui::Shape::circle_stroke(
                    at,
                    POINT_PX * 0.5 - (weight - POINT_STROKE_PX),
                    stroke,
                )),
            )
        };

        let (square, circle) = marker(POINT_STROKE_PX);
        let (square_hovered, circle_hovered) = marker(POINT_STROKE_HOVER_PX);
        assert_eq!(square, square_hovered, "the corner marker changed size");
        assert_eq!(circle, circle_hovered, "the smooth marker changed size");

        // The resting circle is the plain radius.
        assert_eq!(
            circle,
            bounds(egui::Shape::circle_stroke(
                at,
                POINT_PX * 0.5,
                egui::Stroke::new(POINT_STROKE_PX, egui::Color32::WHITE),
            ))
        );
    }
}

#[cfg(test)]
mod text_gesture {
    //! The egui behaviour the Text tool's gestures rest on: `normal_mode_input`
    //! plants a node on `resp.clicked()` and begins a create on
    //! `resp.drag_started()`, exclusive only because egui reports a press as either.

    use super::MIN_CREATE_PX;
    use eframe::egui;

    fn button(pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        }
    }

    /// Press at `from`, move through `path`, release — reporting what the sensed
    /// region said over the whole gesture as `(clicked, drag_started, drag_stopped)`.
    fn gesture(from: egui::Pos2, path: &[egui::Pos2]) -> (bool, bool, bool) {
        let ctx = crate::theme::test_context();
        let id = egui::Id::unique("canvas-under-test");
        let mut seen = (false, false, false);
        let mut t = 0.0_f64;
        let mut frame = |events: Vec<egui::Event>, seen: &mut (bool, bool, bool)| {
            t += 0.1;
            let _ = ctx.run_ui(
                egui::RawInput {
                    time: Some(t),
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(400.0, 300.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    let resp = ui.interact(
                        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0)),
                        id,
                        egui::Sense::click_and_drag(),
                    );
                    seen.0 |= resp.clicked();
                    seen.1 |= resp.drag_started();
                    seen.2 |= resp.drag_stopped();
                },
            );
        };
        frame(vec![egui::Event::PointerMoved(from)], &mut seen);
        frame(vec![button(from, true)], &mut seen);
        for p in path {
            frame(vec![egui::Event::PointerMoved(*p)], &mut seen);
        }
        frame(
            vec![button(*path.last().unwrap_or(&from), false)],
            &mut seen,
        );
        frame(Vec::new(), &mut seen);
        seen
    }

    /// egui's drag threshold (6px) sits at or above `MIN_CREATE_PX`, so no gesture
    /// falls between the two; raising `MIN_CREATE_PX` fails here.
    #[test]
    fn egui_starts_a_drag_only_past_the_distance_a_create_needs() {
        let at = egui::pos2(100.0, 100.0);
        // The largest move egui calls a click, and the smallest it calls a drag.
        let click_only = 6.0_f32;
        let drags = 6.5_f32;
        let (c, s, _) = gesture(at, &[egui::pos2(100.0 + click_only, 100.0)]);
        assert!(c && !s, "{click_only}px is still a click");
        let (c, s, _) = gesture(at, &[egui::pos2(100.0 + drags, 100.0)]);
        assert!(s && !c, "{drags}px is a drag");
        assert!(
            f64::from(click_only) >= MIN_CREATE_PX,
            "egui's threshold ({click_only}px) must stay at or above MIN_CREATE_PX \
             ({MIN_CREATE_PX}), or a drag could be too short to create and the Text \
             tool would have a gesture that does nothing"
        );
    }

    /// **A press is a click or a drag, never both.**
    #[test]
    fn a_press_is_reported_as_a_click_or_a_drag_and_never_both() {
        let at = egui::pos2(100.0, 100.0);

        let (clicked, started, _) = gesture(at, &[]);
        assert!(clicked, "a still press is a click");
        assert!(!started, "and starts no drag");

        let (clicked, started, stopped) =
            gesture(at, &[egui::pos2(160.0, 140.0), egui::pos2(220.0, 180.0)]);
        assert!(started && stopped, "a long press-move-release is a drag");
        assert!(
            !clicked,
            "and must not also be a click, or the Text tool would plant twice"
        );

        // Out and back is a drag too, which the text release arm acts on.
        let (clicked, started, stopped) =
            gesture(at, &[egui::pos2(160.0, 100.0), egui::pos2(100.5, 100.0)]);
        assert!(started && stopped, "out and back is still a drag");
        assert!(!clicked, "and still not a click, so nothing else plants");
    }
}

#[cfg(test)]
mod overlay_claim {
    //! The egui behaviour the canvas's origin fields rest on: a press must resolve
    //! to the topmost layer by itself, pinned against egui directly.

    use eframe::egui;

    /// Press at `pos` with a `Foreground` area covering `over`, and report what the
    /// full-window canvas region beneath said: `(clicked, drag_started)`.
    fn canvas_saw(pos: egui::Pos2, over: egui::Rect) -> (bool, bool) {
        let ctx = crate::theme::test_context();
        let id = egui::Id::unique("canvas-under-test");
        let mut seen = (false, false);
        let mut t = 0.0_f64;
        let mut frame = |events: Vec<egui::Event>, seen: &mut (bool, bool)| {
            t += 0.1;
            let _ = ctx.run_ui(
                egui::RawInput {
                    time: Some(t),
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(400.0, 300.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    // The overlay first, the hostile order, so this tests the area
                    // rather than registration order.
                    egui::Area::new(egui::Id::unique("overlay"))
                        .order(egui::Order::Foreground)
                        .fixed_pos(over.min)
                        .show(ui.ctx(), |ui| {
                            ui.allocate_exact_size(over.size(), egui::Sense::click_and_drag());
                        });
                    // The canvas: the full window, sensed as `canvas_ui` senses it.
                    let resp = ui.interact(
                        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0)),
                        id,
                        egui::Sense::click_and_drag(),
                    );
                    seen.0 |= resp.clicked();
                    seen.1 |= resp.drag_started();
                },
            );
        };
        // Two settling frames: interaction resolves against the previous frame's rects.
        frame(vec![egui::Event::PointerMoved(pos)], &mut seen);
        frame(vec![egui::Event::PointerMoved(pos)], &mut seen);
        frame(
            vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: Default::default(),
            }],
            &mut seen,
        );
        frame(
            vec![egui::Event::PointerMoved(pos + egui::vec2(40.0, 30.0))],
            &mut seen,
        );
        frame(
            vec![egui::Event::PointerButton {
                pos: pos + egui::vec2(40.0, 30.0),
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Default::default(),
            }],
            &mut seen,
        );
        frame(Vec::new(), &mut seen);
        seen
    }

    /// `layer_id_at` names the area under the pointer, so `wheel_input` can take the
    /// wheel back from an area that swallows it.
    /// flip: ask for a layer id no area was created with → the exemption never matches
    #[test]
    fn the_layer_under_the_pointer_is_nameable() {
        let ctx = crate::theme::test_context();
        let over = egui::Rect::from_min_size(egui::pos2(100.0, 100.0), egui::vec2(69.0, 20.0));
        let ours = egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("ours"));
        let mut at_pill = None;
        let mut at_canvas = None;
        for _ in 0..3 {
            let _ = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(400.0, 300.0),
                    )),
                    events: vec![egui::Event::PointerMoved(over.center())],
                    ..Default::default()
                },
                |ui| {
                    ui.interact(
                        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0)),
                        egui::Id::unique("canvas"),
                        egui::Sense::click_and_drag(),
                    );
                    egui::Area::new(ours.id)
                        .order(ours.order)
                        .fixed_pos(over.min)
                        .show(ui.ctx(), |ui| {
                            ui.allocate_exact_size(over.size(), egui::Sense::click_and_drag());
                        });
                    at_pill = ui.ctx().layer_id_at(over.center());
                    at_canvas = ui.ctx().layer_id_at(egui::pos2(20.0, 20.0));
                },
            );
        }
        assert_eq!(
            at_pill,
            Some(ours),
            "the area under the pointer has to be nameable, or the wheel cannot be \
             handed back to the canvas"
        );
        assert_ne!(
            at_canvas, at_pill,
            "and a point off the pills must not answer with the pills' layer"
        );
    }

    /// A press on an `Area` does not reach the canvas beneath it, so pressing an
    /// origin field cannot start a marquee. A press just outside must reach the
    /// canvas, or the harness delivered nothing.
    #[test]
    fn an_overlay_takes_the_press_from_the_canvas_beneath() {
        let over = egui::Rect::from_min_size(egui::pos2(100.0, 100.0), egui::vec2(120.0, 20.0));

        let (clicked, started) = canvas_saw(over.center(), over);
        assert!(
            !clicked && !started,
            "the canvas must not see a press that landed on the overlay"
        );

        let outside = egui::pos2(over.left() - 10.0, over.center().y);
        let (clicked, started) = canvas_saw(outside, over);
        assert!(
            clicked || started,
            "the fixture is delivering presses — a press beside the overlay reaches \
             the canvas"
        );
    }
}

/// The one key in a live text session with two claimants (`docs/shortcuts.md` §10).
#[cfg(test)]
mod arrow_claim_tests {
    use super::arrow_moves_caret;
    use crate::input::{Action, Mode, TextChord, resolve};
    use eframe::egui;

    /// Drive `input::resolve` for one arrow key under one set of modifiers.
    fn keymap_claims(key: egui::Key, modifiers: egui::Modifiers) -> bool {
        let ctx = crate::theme::test_context();
        let raw = crate::input::with_modifiers(
            egui::RawInput {
                events: vec![egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers,
                }],
                ..Default::default()
            },
            modifiers,
        );
        let mut got = Vec::new();
        let _ = ctx.run_ui(raw, |ui| {
            // Insert mode resolves no nudge, so the step is immaterial.
            got = resolve(
                ui.ctx(),
                Mode::TextInsert,
                crate::input::NudgeStep::default(),
            );
        });
        got.iter().any(|a| {
            matches!(
                a,
                Action::TextStyle(TextChord::Tracking(_) | TextChord::Leading(_))
            )
        })
    }

    /// Exactly one of the editor's loop and the keymap takes an arrow, for every
    /// modifier combination; `Ctrl+Alt` catches a keymap written `m.alt` instead of
    /// `!cmd && m.alt`.
    #[test]
    fn the_two_claimants_of_an_arrow_key_never_both_fire() {
        let arrows = [
            egui::Key::ArrowLeft,
            egui::Key::ArrowRight,
            egui::Key::ArrowUp,
            egui::Key::ArrowDown,
        ];
        for bits in 0..8u8 {
            let modifiers = egui::Modifiers {
                alt: bits & 1 != 0,
                shift: bits & 2 != 0,
                ctrl: bits & 4 != 0,
                command: bits & 4 != 0,
                mac_cmd: false,
            };
            for key in arrows {
                let caret = arrow_moves_caret(modifiers);
                let chord = keymap_claims(key, modifiers);
                assert!(
                    caret != chord,
                    "{key:?} with {modifiers:?}: caret={caret}, chord={chord} — \
                     exactly one claimant must take it"
                );
            }
        }
    }
}

#[cfg(test)]
mod headless_app_tests {
    //! Assertions against a real headless `MastikApp`, which swaps a wgpu device,
    //! font threads and the preferences file for inert ones.
    use super::*;
    use mastik_core::kurbo::Size;

    fn rect(w: f64, h: f64) -> NodeKind {
        NodeKind::Rect {
            size: Size::new(w, h),
            corner_radii: Default::default(),
            corner_smoothing: 0.0,
        }
    }

    /// Two 100×100 rects side by side, their union spanning (0,0)–(300,100);
    /// `pub(super)` so `autopan_ownership_tests` shares the fixture.
    pub(super) fn app_with_two_rects(ctx: &egui::Context) -> (MastikApp, NodeId, NodeId) {
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(1);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let (a, b) = (ids.mint(), ids.mint());
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id: a,
                parent: root,
                index: 0,
                kind: rect(100.0, 100.0),
                transform: None,
                name: None,
            },
            Operation::CreateNode {
                id: b,
                parent: root,
                index: 1,
                kind: rect(100.0, 100.0),
                transform: Some(Affine::translate((200.0, 0.0))),
                name: None,
            },
        ]))
        .expect("build the fixture");
        app.session.adopt_document(doc, None);
        (app, a, b)
    }

    /// An `MastikApp` can be built without a GPU.
    #[test]
    fn the_app_builds_headless_and_holds_a_document() {
        let ctx = crate::theme::test_context();
        let (app, a, _) = app_with_two_rects(&ctx);
        assert_eq!(
            app.session.doc.get(a).map(|n| n.kind()),
            Some(&rect(100.0, 100.0))
        );
        // The decode cache is real even with no device.
        assert!(
            app.canvas.images().is_empty(),
            "nothing has been decoded yet"
        );
    }

    /// `Shift` inverts the proportion lock rather than setting it (an exclusive-or).
    #[test]
    fn shift_inverts_the_proportion_lock_rather_than_setting_it() {
        let ctx = crate::theme::test_context();
        let (mut app, a, _) = app_with_two_rects(&ctx);
        let target = crate::preview::Target::Layer(a);

        for (locked, shift, want) in [
            (false, false, false),
            (false, true, true),
            (true, false, true),
            (true, true, false),
        ] {
            app.session
                .try_commit(Transaction(vec![Operation::SetProportionsLocked {
                    id: a,
                    locked,
                }]))
                .expect("set the lock");
            assert_eq!(
                app.resize_opts(target, shift, false).keep_ratio,
                want,
                "locked={locked}, shift={shift}"
            );
        }
    }

    /// A multi-selection resize scales every member about the shared box, so the
    /// far rect must move (200 to 400) as well as grow.
    #[test]
    fn dragging_a_corner_of_a_multi_selection_scales_the_whole_box() {
        let ctx = crate::theme::test_context();
        let (mut app, a, b) = app_with_two_rects(&ctx);
        app.session.selection.set(vec![a, b]);
        let opts = app.resize_opts(crate::preview::Target::Selection, false, false);
        let tx = app.resize_tx(
            crate::preview::Target::Selection,
            crate::preview::Handle::BottomRight,
            Point::new(600.0, 100.0),
            opts,
        );
        assert!(!tx.0.is_empty(), "a selection resize has to produce edits");

        let mut doc = app.session.doc.clone();
        doc.apply(&tx).expect("apply the resize");
        let res = Resolved::rebuild(&doc);
        let far = res.world_bounds(b).expect("the far rect has bounds");
        assert!(
            (far.x0 - 400.0).abs() < 0.5,
            "the far rect has to travel with the box, not just grow: {far:?}"
        );
        assert!(
            (far.width() - 200.0).abs() < 0.5,
            "and double, since the union went 300 wide to 600: {far:?}"
        );
    }

    /// A skewing set's frame leans instead of inflating: the bottom pair (the held
    /// side) stays put and the top pair slides by the same amount.
    /// flip: drop the `Drag::Skew` arm from `selection_handles` → fails at the held side (`BottomLeft` moves)
    #[test]
    fn a_skewing_selections_frame_leans_rather_than_inflating() {
        let ctx = crate::theme::test_context();
        let (mut app, a, b) = app_with_two_rects(&ctx);
        app.canvas_px = (800, 600);
        let area = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
        app.session.selection.set(vec![a, b]);

        let corners = |app: &MastikApp| {
            let h = app.selection_handles(area, 1.0).expect("a set has handles");
            let mut out: Vec<(Handle, egui::Pos2)> = h.corners.to_vec();
            out.sort_by_key(|(handle, _)| format!("{handle:?}"));
            out
        };

        let before = corners(&app);
        let union = app
            .session
            .resolved
            .world_bounds(a)
            .unwrap()
            .union(app.session.resolved.world_bounds(b).unwrap());
        assert!(
            (union.width() - 300.0).abs() < 1e-9,
            "the fixture's union should be 300 wide, not {union:?}"
        );

        // Arm a skew on the top side through `skew_tx`, as `update_drag` does.
        let press = Point::new(union.center().x, union.min_y());
        app.drag = Drag::Skew {
            target: Target::Selection,
            handle: Handle::Top,
            press,
            lean: Affine::IDENTITY,
        };
        let (tx, lean) = app.skew_tx(
            Target::Selection,
            Handle::Top,
            press,
            Point::new(press.x + 60.0, press.y),
            false,
        );
        app.session.set_preview(&tx);
        app.drag = Drag::Skew {
            target: Target::Selection,
            handle: Handle::Top,
            press,
            lean,
        };

        let after = corners(&app);

        // The held side is the bottom: those two corners must not have moved.
        for (h, p0) in &before {
            let (_, p1) = after.iter().find(|(k, _)| k == h).expect("same handles");
            if matches!(h, Handle::BottomLeft | Handle::BottomRight) {
                assert!(
                    (p1.x - p0.x).abs() < 0.01 && (p1.y - p0.y).abs() < 0.01,
                    "{h:?} is on the held side and moved: {p0:?} -> {p1:?}"
                );
            }
        }

        // The top pair slides by the same amount: a lean, not a widening.
        let slide = |h: Handle| {
            let p0 = before.iter().find(|(k, _)| *k == h).unwrap().1;
            let p1 = after.iter().find(|(k, _)| *k == h).unwrap().1;
            (p1.x - p0.x, (p1.y - p0.y).abs())
        };
        let (dl, dly) = slide(Handle::TopLeft);
        let (dr, dry) = slide(Handle::TopRight);
        assert!(
            dl > 1.0 && (dl - dr).abs() < 0.01,
            "both top corners should slide the same way — a lean, not a stretch: \
             left {dl}, right {dr}"
        );
        assert!(
            dly < 0.01 && dry < 0.01,
            "and the top edge stays at its own height: {dly}, {dry}"
        );
    }

    /// A turning set's frame turns with it, keeping its 300×100 size, through
    /// `Drag::selection_frame`.
    /// flip: `Drag::selection_frame` answers `None` for a rotation → the sides come back 236.6 and 309.8
    #[test]
    fn a_turning_selections_frame_turns_and_keeps_its_size() {
        let ctx = crate::theme::test_context();
        let (mut app, a, b) = app_with_two_rects(&ctx);
        app.canvas_px = (800, 600);
        let area = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
        app.session.selection.set(vec![a, b]);

        let corner = |app: &MastikApp, want: Handle| {
            let h = app.selection_handles(area, 1.0).expect("a set has handles");
            h.corners
                .iter()
                .find(|(k, _)| *k == want)
                .expect("the handle")
                .1
        };
        let side = |app: &MastikApp, p: Handle, q: Handle| corner(app, p).distance(corner(app, q));

        // An upright 300×100 union, in screen units at zoom 1.
        assert!(
            (side(&app, Handle::TopLeft, Handle::TopRight) - 300.0).abs() < 0.01
                && (side(&app, Handle::TopLeft, Handle::BottomLeft) - 100.0).abs() < 0.01,
            "the fixture should start 300×100"
        );

        let union = app
            .session
            .resolved
            .world_bounds(a)
            .unwrap()
            .union(app.session.resolved.world_bounds(b).unwrap());
        let pivot = union.center();
        // 60° of turn.
        let at = pivot + Vec2::new(100.0 * 0.5, 100.0 * 3f64.sqrt() / 2.0);
        let (tx, turn) = app.rotate_tx(Target::Selection, pivot, 0.0, at, false);
        app.session.set_preview(&tx);
        app.drag = Drag::Rotate {
            target: Target::Selection,
            pivot,
            start: 0.0,
            turn,
        };

        let top = side(&app, Handle::TopLeft, Handle::TopRight);
        let left = side(&app, Handle::TopLeft, Handle::BottomLeft);
        assert!(
            (top - 300.0).abs() < 0.01 && (left - 100.0).abs() < 0.01,
            "a turned frame keeps its own 300×100; a re-unioned one measures about \
             236.6 × 309.8 — got {top} × {left}"
        );
        // Still a rectangle: equal diagonals, so it turned rather than deformed.
        let d1 = corner(&app, Handle::TopLeft).distance(corner(&app, Handle::BottomRight));
        let d2 = corner(&app, Handle::TopRight).distance(corner(&app, Handle::BottomLeft));
        assert!(
            (d1 - d2).abs() < 0.01,
            "the frame should still be a rectangle: diagonals {d1} and {d2}"
        );
        // It actually turned: the top edge is no longer level.
        let (tl, tr) = (
            corner(&app, Handle::TopLeft),
            corner(&app, Handle::TopRight),
        );
        assert!(
            (tr.y - tl.y).abs() > 10.0,
            "the frame did not turn at all: top edge from {tl:?} to {tr:?}"
        );
    }

    /// The frame keeps its orientation after release and gives it up when the
    /// selection changes, driven through the real `finish_drag`.
    /// flip: drop `set_frame` from the skew release arm → the frame squares up; `Selection::frame` ignores its stored ids → the last assertion; compose with `IDENTITY` → the first of two gestures is lost
    #[test]
    fn a_sets_frame_outlives_the_gesture_and_dies_with_the_selection() {
        let ctx = crate::theme::test_context();
        let (mut app, a, b) = app_with_two_rects(&ctx);
        app.canvas_px = (800, 600);
        let area = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
        app.session.selection.set(vec![a, b]);

        // A lean holds the top edge level and tilts the sides.
        let side_slant = |app: &MastikApp| {
            let h = app.selection_handles(area, 1.0).expect("handles");
            let c = |want: Handle| {
                h.corners
                    .iter()
                    .find(|(k, _)| *k == want)
                    .expect("the handle")
                    .1
            };
            (c(Handle::TopLeft).x - c(Handle::BottomLeft).x).abs()
        };
        assert!(
            side_slant(&app) < 0.01,
            "the fixture starts upright, or nothing below means anything"
        );

        let union = app
            .session
            .resolved
            .world_bounds(a)
            .unwrap()
            .union(app.session.resolved.world_bounds(b).unwrap());
        let press = Point::new(union.center().x, union.min_y());
        app.drag = Drag::Skew {
            target: Target::Selection,
            handle: Handle::Top,
            press,
            lean: Affine::IDENTITY,
        };
        app.finish_drag(Some(Point::new(press.x + 60.0, press.y)), false, false);

        let leaning = side_slant(&app);
        assert!(
            leaning > 10.0,
            "the frame should still lean after the mouse came up, not square up: \
             the left side slants by {leaning}"
        );
        assert!(
            app.session.selection.frame().as_coeffs() != Affine::IDENTITY.as_coeffs(),
            "and the stored orientation is what keeps it there"
        );

        // Selecting again, even the same layers, is a new selection.
        app.session.selection.set(vec![a, b]);
        assert!(
            side_slant(&app) < 0.01,
            "reselecting squares the frame up: the orientation belongs to the \
             selection, not to the layers"
        );
    }

    /// Deselecting and reselecting the same pair must not resurrect the old
    /// orientation: `clear()` only makes the stored ids stop matching, so
    /// `crate::session::Selection::forget_frame` runs on every mutator.
    /// flip: drop `forget_frame()` from `set` → fails here and in the sibling test; from `clear` alone changes nothing (defence in depth)
    #[test]
    fn deselecting_does_not_leave_an_orientation_to_come_back_to() {
        let ctx = crate::theme::test_context();
        let (mut app, a, b) = app_with_two_rects(&ctx);
        app.canvas_px = (800, 600);
        let area = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
        app.session.selection.set(vec![a, b]);

        let slant = |app: &MastikApp| {
            let h = app.selection_handles(area, 1.0).expect("handles");
            let c = |want: Handle| {
                h.corners
                    .iter()
                    .find(|(k, _)| *k == want)
                    .expect("the handle")
                    .1
            };
            (c(Handle::TopLeft).x - c(Handle::BottomLeft).x).abs()
        };

        // Leave a lean on the set, as a released gesture does.
        let union = app
            .session
            .resolved
            .world_bounds(a)
            .unwrap()
            .union(app.session.resolved.world_bounds(b).unwrap());
        let press = Point::new(union.center().x, union.min_y());
        app.drag = Drag::Skew {
            target: Target::Selection,
            handle: Handle::Top,
            press,
            lean: Affine::IDENTITY,
        };
        app.finish_drag(Some(Point::new(press.x + 60.0, press.y)), false, false);
        assert!(
            slant(&app) > 10.0,
            "the fixture needs a leaning frame first"
        );

        // Click away, then take the same two layers again.
        app.session.selection.clear();
        app.session.selection.set(vec![a, b]);
        assert!(
            slant(&app) < 0.01,
            "the old orientation came back after a deselect — the stored entry \
             outlived the selection it belonged to"
        );
    }

    /// The size pill sits on the same oriented box as the handles, not an upright
    /// re-derivation.
    #[test]
    fn the_size_pill_measures_the_frame_the_handles_are_on() {
        let ctx = crate::theme::test_context();
        let (mut app, a, b) = app_with_two_rects(&ctx);
        app.canvas_px = (800, 600);
        let area = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
        app.session.selection.set(vec![a, b]);

        // Leave the set turned.
        let union = app
            .session
            .resolved
            .world_bounds(a)
            .unwrap()
            .union(app.session.resolved.world_bounds(b).unwrap());
        let pivot = union.center();
        let at = pivot + Vec2::new(100.0 * 0.5, 100.0 * 3f64.sqrt() / 2.0);
        let (tx, turn) = app.rotate_tx(Target::Selection, pivot, 0.0, at, false);
        app.session.try_commit(tx).expect("the turn commits");
        app.session.selection.set_frame(turn);

        let (_, want) = app.selection_frame_box().expect("an oriented box");
        let (_, got) = app
            .badge_placement(area, 1.0, egui::Vec2::ZERO)
            .expect("a pill for a set");
        assert!(
            (got.x0 - want.x0).abs() < 1e-9
                && (got.y0 - want.y0).abs() < 1e-9
                && (got.width() - want.width()).abs() < 1e-9
                && (got.height() - want.height()).abs() < 1e-9,
            "the pill measures {got:?} where the handles are on {want:?}"
        );
        // Its numbers are the set's own 300 × 100, not an upright box's.
        assert!(
            (got.width() - 300.0).abs() < 0.01 && (got.height() - 100.0).abs() < 0.01,
            "the pill should read the set's own extent: {got:?}"
        );
    }

    /// An Alt-drag copy lands above its own original whichever order the stack was
    /// picked in; the document-order case is the control.
    #[test]
    fn an_alt_drag_copy_lands_above_its_own_original_in_either_pick_order() {
        for (pick, label) in [(false, "document order"), (true, "reverse pick order")] {
            let ctx = crate::theme::test_context();
            let (mut app, a, b) = app_with_two_rects(&ctx);
            app.session.selection.set(match pick {
                false => vec![a, b],
                true => vec![b, a],
            });
            app.sync_alt_clone(true);
            let tx = app.clone_tx(Vec2::new(10.0, 0.0));
            app.session.try_commit(tx).expect("the clone commits");

            let kids = app
                .session
                .doc
                .get(app.session.doc.first_page())
                .unwrap()
                .children();
            assert_eq!(kids.len(), 4, "{label}: two originals and two copies");
            let at = |id: NodeId| kids.iter().position(|c| *c == id).expect("in the parent");
            assert_eq!(
                at(b) - at(a),
                2,
                "{label}: `a`'s copy sits between the two originals, so they are two \
                 apart — got {kids:?} with a at {} and b at {}",
                at(a),
                at(b)
            );
        }
    }

    /// One box-less member (an empty group) is skipped, so the rest of the
    /// selection keeps its transform box, handles and size badge.
    #[test]
    fn an_empty_group_in_the_selection_is_skipped_rather_than_fatal() {
        let ctx = crate::theme::test_context();
        let (mut app, a, b) = app_with_two_rects(&ctx);
        app.canvas_px = (800, 600);
        let area = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));

        app.session.selection.set(vec![a, b]);
        let (_, control) = app
            .selection_frame_box()
            .expect("control: two rects have a box");
        assert!(
            app.selection_handles(area, 1.0).is_some(),
            "control: and handles to grab it by"
        );

        let group = app.session.ids.mint();
        app.session
            .try_commit(Transaction(vec![Operation::CreateNode {
                id: group,
                parent: app.session.doc.first_page(),
                index: 2,
                kind: NodeKind::Group,
                transform: None,
                name: None,
            }]))
            .expect("an empty group is a legal document");
        assert!(
            app.session.preview_local_box(group).is_none(),
            "the fixture must actually reach the box-less state it names"
        );

        app.session.selection.set(vec![a, b, group]);
        let (_, with) = app
            .selection_frame_box()
            .expect("the empty group is skipped, not fatal");
        assert_eq!(
            with, control,
            "and the box is the one the members that have a box measure"
        );
        assert!(
            app.selection_handles(area, 1.0).is_some(),
            "so there are still handles on it"
        );
        assert!(
            app.badge_placement(area, 1.0, egui::Vec2::ZERO).is_some(),
            "and a size badge, which reads the same measurement"
        );

        // The door the user actually comes through.
        app.select_all();
        assert!(
            app.session.selection.ids().contains(&group),
            "fixture: Ctrl+A picks the empty group up too"
        );
        assert!(
            app.selection_handles(area, 1.0).is_some(),
            "Ctrl+A is the reported door and it must not disarm the chrome"
        );
    }

    /// A lone line wears no box handles, but a line in a set does (the rule is
    /// "lone", not "line"). The outline guard in `draw_canvas` is unobservable,
    /// because `line_ends` is matched first.
    #[test]
    fn a_lone_line_gets_no_selection_chrome_but_a_line_in_a_set_does() {
        let ctx = crate::theme::test_context();
        let (mut app, a, _) = app_with_two_rects(&ctx);
        app.canvas_px = (800, 600);
        let rect_area = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));

        let line = mastik_core::IdSource::new(900).mint();
        app.session
            .try_commit(Transaction(vec![Operation::CreateNode {
                id: line,
                parent: app.session.doc.first_page(),
                index: 2,
                kind: NodeKind::Line {
                    end: Point::new(120.0, 60.0),
                },
                transform: Some(Affine::translate((400.0, 0.0))),
                name: None,
            }]))
            .expect("add a line");

        app.session.selection.set_one(a);
        assert!(
            app.selection_handles(rect_area, 1.0).is_some(),
            "the control: an ordinary layer has handles, so `None` below means the \
             line rule and not a broken function"
        );

        app.session.selection.set_one(line);
        assert!(
            app.selection_handles(rect_area, 1.0).is_none(),
            "a lone line has no box, so it wears none of the box's chrome"
        );

        app.session.selection.set(vec![a, line]);
        assert!(
            app.selection_handles(rect_area, 1.0).is_some(),
            "a *set* containing a line has a union box and keeps its handles — the \
             rule is `lone_line`, not `is_line`"
        );
    }

    /// The size badge refuses a lone line on its own `lone_line` guard, separate
    /// from `selection_handles`.
    #[test]
    fn a_lone_line_gets_no_size_badge_and_a_rect_does() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, a, _) = app_with_two_rects(&ctx);
        app.canvas_px = (800, 600);
        let rect_area = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));

        let line = mastik_core::IdSource::new(900).mint();
        app.session
            .try_commit(Transaction(vec![Operation::CreateNode {
                id: line,
                parent: app.session.doc.first_page(),
                index: 2,
                kind: NodeKind::Line {
                    end: Point::new(120.0, 60.0),
                },
                transform: Some(Affine::translate((400.0, 0.0))),
                name: None,
            }]))
            .expect("add a line");

        // Did the badge paint? A real painter, because the pill lays out a galley.
        let badge = |app: &MastikApp| -> Option<()> {
            let mut out = None;
            let _ = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(rect_area),
                    ..Default::default()
                },
                |ui| out = app.draw_size_badge(ui.painter(), rect_area, 1.0, egui::Vec2::ZERO),
            );
            out
        };

        app.session.selection.set_one(a);
        assert!(
            badge(&app).is_some(),
            "the control: an ordinary layer is measured, so `None` below is the line \
             rule and not a badge that never draws"
        );

        app.session.selection.set_one(line);
        assert!(
            badge(&app).is_none(),
            "a lone line has one measurement worth quoting and it is not `W × H` — \
             the box round a diagonal is a rectangle nobody drew"
        );

        app.session.selection.set(vec![a, line]);
        assert!(
            badge(&app).is_some(),
            "and a *set* containing a line has a union box that does mean something"
        );
    }

    /// An open path — (0,0) → (100,0) → (100,100) — selected, with the Node tool
    /// armed and the pen bias on, which is what `pen_scope` asks for.
    fn app_editing_an_open_path(ctx: &egui::Context) -> (MastikApp, NodeId) {
        let (mut app, a, _) = app_with_two_rects(ctx);
        // Clear of the rects, so "nothing under the pointer" is a reachable state.
        let mut p = mastik_core::kurbo::BezPath::new();
        p.move_to((0.0, 0.0));
        p.line_to((100.0, 0.0));
        p.line_to((100.0, 100.0));
        let id = mastik_core::IdSource::new(700).mint();
        app.session
            .try_commit(Transaction(vec![Operation::CreateNode {
                id,
                parent: app.session.doc.first_page(),
                index: 2,
                kind: NodeKind::Path {
                    path: p,
                    corner_radii: Vec::new(),
                    corner_smoothing: 0.0,
                    mirror: mastik_core::symmetry::PathMirror::NONE,
                },
                transform: Some(Affine::translate((1000.0, 1000.0))),
                name: None,
            }]))
            .expect("add the path");
        app.tool = Tool::Node;
        app.pen_bias = true;
        app.session.selection.set_one(id);
        // The rects stay selectable, which the fourth case below needs.
        let _ = a;
        (app, id)
    }

    /// **The node tool edits a stretched path as drawn**: a path pinned on both
    /// edges is drawn with its points stretched, its anchors are where they are
    /// drawn, and the first edit writes the drawn points back as the stored ones
    /// in its own undo step, the insets left drawing it where it is. A nudge of
    /// nothing writes nothing.
    /// flip: `path_subpaths` reading the stored kind → fails at "the anchor where
    /// it is drawn"; `rewrite_points` comparing the stored kind → fails at "a
    /// nudge of nothing writes nothing".
    #[test]
    fn the_node_tool_edits_a_stretched_path_as_drawn() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let mut ids = mastik_core::IdSource::new(900);
        let (frame, id) = (ids.mint(), ids.mint());
        let mut p = mastik_core::kurbo::BezPath::new();
        p.move_to((0.0, 0.0));
        p.line_to((100.0, 0.0));
        p.line_to((100.0, 50.0));
        app.session
            .try_commit(Transaction(vec![
                Operation::CreateNode {
                    id: frame,
                    parent: app.session.doc.first_page(),
                    index: 0,
                    kind: NodeKind::Artboard {
                        size: mastik_core::kurbo::Size::new(300.0, 200.0),
                        corner_radii: Default::default(),
                        corner_smoothing: 0.0,
                    },
                    transform: Some(Affine::IDENTITY),
                    name: None,
                },
                Operation::CreateNode {
                    id,
                    parent: frame,
                    index: 0,
                    kind: NodeKind::Path {
                        path: p,
                        corner_radii: Vec::new(),
                        corner_smoothing: 0.0,
                        mirror: mastik_core::symmetry::PathMirror::NONE,
                    },
                    transform: Some(Affine::translate((20.0, 20.0))),
                    name: None,
                },
                Operation::SetInsets {
                    id,
                    insets: mastik_core::container::Insets {
                        left: Some(mastik_core::container::LengthPct::Px(20.0)),
                        right: Some(mastik_core::container::LengthPct::Px(80.0)),
                        ..Default::default()
                    },
                },
            ]))
            .expect("add the pinned path");
        app.tool = Tool::Node;
        app.session.selection.set_one(id);
        let (_, subs) = app.edited_subpaths(id).expect("a path");
        assert_eq!(
            subs[0].anchors[1].at,
            Point::new(220.0, 20.0),
            "the anchor where it is drawn: 100 wide stretched to 200"
        );

        let depth = app.session.history.undo_depth();
        app.points.set_one(id, (0, 2));
        app.nudge_points(Vec2::ZERO);
        assert_eq!(
            app.session.history.undo_depth(),
            depth,
            "a nudge of nothing writes nothing"
        );

        app.nudge_points(Vec2::new(0.0, 10.0));
        assert_eq!(app.session.history.undo_depth(), depth + 1, "one undo step");
        let NodeKind::Path { path, .. } = app.session.doc.get(id).unwrap().kind() else {
            panic!("still a path");
        };
        let stored: Vec<Point> = path
            .elements()
            .iter()
            .filter_map(|e| e.end_point())
            .collect();
        assert_eq!(
            stored,
            vec![
                Point::new(0.0, 0.0),
                Point::new(200.0, 0.0),
                Point::new(200.0, 60.0)
            ],
            "the drawn points written back, the nudge on the last"
        );
        let (_, subs) = app.edited_subpaths(id).expect("a path");
        let drawn: Vec<Point> = subs[0].anchors.iter().map(|a| a.at).collect();
        assert_eq!(
            drawn,
            vec![
                Point::new(20.0, 20.0),
                Point::new(220.0, 20.0),
                Point::new(220.0, 80.0)
            ],
            "drawn where it was, the nudged point moved"
        );
    }

    /// The node arrow's badge says what a press there would do with the keys
    /// held, in `node_press`'s order, and mid-drag what the drag does with the
    /// keys it still reads.
    /// flip: `node_cursor` taking Shift before the grab → fails at "Shift on a
    /// handle"; mid-drag dropping the held keys → fails at "Ctrl mid-bend".
    #[test]
    fn the_node_badge_follows_the_press_and_the_keys_a_drag_reads() {
        let ctx = crate::theme::test_context();
        let (mut app, _, _) = app_with_two_rects(&ctx);
        let mut p = mastik_core::kurbo::BezPath::new();
        p.move_to((0.0, 0.0));
        p.curve_to((30.0, -40.0), (70.0, -40.0), (100.0, 0.0));
        let id = mastik_core::IdSource::new(701).mint();
        app.session
            .try_commit(Transaction(vec![Operation::CreateNode {
                id,
                parent: app.session.doc.first_page(),
                index: 2,
                kind: NodeKind::Path {
                    path: p,
                    corner_radii: Vec::new(),
                    corner_smoothing: 0.0,
                    mirror: mastik_core::symmetry::PathMirror::NONE,
                },
                transform: Some(Affine::translate((1000.0, 1000.0))),
                name: None,
            }]))
            .expect("add the path");
        app.tool = Tool::Node;
        app.session.selection.set_one(id);
        // The first anchor selected, so its handle is drawn and can be grabbed.
        app.points.set_one(id, (0, 0));
        let at = |x: f64, y: f64| Some(Point::new(1000.0 + x, 1000.0 + y));
        let (handle, anchor, segment, empty) = (
            at(30.0, -40.0),
            at(0.0, 0.0),
            at(50.0, -30.0),
            at(-400.0, 400.0),
        );
        assert!(matches!(
            app.node_grab(handle.unwrap()),
            Some(NodeGrab::Handle(..))
        ));
        assert!(matches!(
            app.node_grab(anchor.unwrap()),
            Some(NodeGrab::Anchor(_))
        ));
        assert!(matches!(
            app.node_grab(segment.unwrap()),
            Some(NodeGrab::Segment(..))
        ));
        assert!(app.node_grab(empty.unwrap()).is_none());

        let node = |b: Badge| (egui::CursorIcon::Default, Some(Bitmap::Node(Some(b))));
        let plain = (egui::CursorIcon::Default, Some(Bitmap::Node(None)));
        let (none, shift, alt, ctrl) = (
            egui::Modifiers::NONE,
            egui::Modifiers::SHIFT,
            egui::Modifiers::ALT,
            egui::Modifiers::COMMAND,
        );
        let ctrl_shift = egui::Modifiers {
            shift: true,
            ..ctrl
        };
        for (world, mods, want, what) in [
            (handle, none, node(Badge::Dot), "a handle"),
            (handle, shift, node(Badge::Dot), "Shift on a handle"),
            (handle, alt, node(Badge::Convert), "Alt on a handle"),
            (anchor, none, node(Badge::Anchor), "an anchor"),
            (anchor, shift, node(Badge::Plus), "Shift on an anchor"),
            (anchor, ctrl, node(Badge::Convert), "Ctrl on an anchor"),
            (
                anchor,
                ctrl_shift,
                node(Badge::Convert),
                "Ctrl first on an anchor",
            ),
            (segment, none, node(Badge::Segment), "a segment"),
            (segment, shift, node(Badge::Plus), "Shift on a segment"),
            (segment, ctrl, node(Badge::Bend), "Ctrl on a segment"),
            (empty, none, plain, "empty canvas"),
            (empty, shift, node(Badge::Plus), "Shift on empty canvas"),
            (empty, alt, node(Badge::Minus), "Alt on empty canvas"),
        ] {
            assert_eq!(app.node_cursor(world, mods), want, "{what}");
        }

        // Mid-drag, wherever the pointer has got to.
        app.drag = Drag::Segment {
            id,
            at: (0, 0),
            t: 0.5,
            grab: segment.unwrap(),
        };
        assert_eq!(
            app.node_cursor(empty, none),
            node(Badge::Segment),
            "mid-move"
        );
        assert_eq!(
            app.node_cursor(empty, ctrl),
            node(Badge::Bend),
            "Ctrl mid-bend"
        );
        assert_eq!(
            app.node_cursor(empty, shift),
            node(Badge::Segment),
            "Shift mid-move"
        );
        app.drag = Drag::Handle {
            id,
            at: (0, 0),
            side: Side::Out,
        };
        assert_eq!(
            app.node_cursor(anchor, none),
            node(Badge::Dot),
            "a handle pulled"
        );
        assert_eq!(
            app.node_cursor(anchor, alt),
            node(Badge::Convert),
            "Alt mid-pull"
        );
        app.drag = Drag::Points {
            id,
            grab: anchor.unwrap(),
            anchor: (0, 0),
        };
        assert_eq!(
            app.node_cursor(segment, ctrl),
            node(Badge::Anchor),
            "an anchor moved"
        );
    }

    /// `pen_verb`'s four answers are distinct; over another layer it is `None`
    /// because a press there still switches subject.
    #[test]
    fn the_pen_bias_routes_a_press_by_what_is_under_it() {
        let ctx = crate::theme::test_context();
        let (app, _) = app_editing_an_open_path(&ctx);
        let at = |x: f64, y: f64| Point::new(1000.0 + x, 1000.0 + y);

        assert!(
            matches!(app.pen_verb(at(100.0, 100.0)), Some(PenVerb::Continue(_))),
            "an open end of this path is the smallest, most deliberate target and \
             takes the press first"
        );
        assert!(
            matches!(app.pen_verb(at(50.0, 0.0)), Some(PenVerb::Insert(..))),
            "a point along one of its segments inserts an anchor there"
        );
        assert!(
            matches!(app.pen_verb(at(-400.0, 400.0)), Some(PenVerb::NewSubpath)),
            "empty canvas starts a new run — the case the whole verb exists for"
        );
        assert!(
            app.pen_verb(Point::new(50.0, 50.0)).is_none(),
            "another layer under the pointer still means *switch subject*; a pen \
             verb here would make that unreachable while the bias is on"
        );
    }

    /// A new run drawn into an edited path leaves the path's other runs their
    /// markers; one square per anchor of the stored run.
    /// flip: `draw_points` returning whenever a pen is in flight → fails at "markers";
    /// drawing the held run too → fails at "no squares".
    #[test]
    fn a_new_run_in_a_path_edit_keeps_the_other_runs_markers() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_editing_an_open_path(&ctx);
        let at = |x: f64, y: f64| Point::new(1000.0 + x, 1000.0 + y);
        app.pen_verb_press(id, at(-400.0, 400.0), false, PenVerb::NewSubpath);
        assert!(
            app.pen
                .as_ref()
                .and_then(|p| p.editing.as_ref())
                .is_some_and(|e| e.minted && e.id == id),
            "the press started a new run in the edited path"
        );
        let squares = |app: &MastikApp| {
            ctx.run_ui(Default::default(), |ui| {
                let rect = ui.max_rect();
                let resp = ui.allocate_rect(rect, egui::Sense::hover());
                app.draw_points(ui.painter(), rect, 1.0, &resp);
            })
            .shapes
            .into_iter()
            .filter(|c| {
                matches!(&c.shape, egui::Shape::Rect(r)
                    if (r.rect.width() - POINT_PX).abs() < 0.01)
            })
            .count()
        };
        // Each square is a fill and a rim.
        assert_eq!(
            squares(&app),
            2 * 3,
            "markers on the stored run's three corners"
        );

        // Resuming the stored run hands it to the pen, whose circles it wears.
        app.pen = None;
        let Some(PenVerb::Continue(edit)) = app.pen_verb(at(100.0, 100.0)) else {
            panic!("the open end continues")
        };
        app.pen_verb_press(id, at(100.0, 100.0), false, PenVerb::Continue(edit));
        assert_eq!(squares(&app), 0, "the held run wears no squares");
    }

    /// A path drawn with a live brush, which hides its strokes, is outlined while
    /// its points are edited; a plain path is not. flip: `draw_points` without the
    /// brushed outline → fails at "outlined".
    #[test]
    fn a_brushed_path_is_outlined_while_its_points_are_edited() {
        use mastik_core::apply_brush::{Art, Mode};
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_editing_an_open_path(&ctx);
        let outlines = |app: &MastikApp| {
            ctx.run_ui(Default::default(), |ui| {
                let rect = ui.max_rect();
                let resp = ui.allocate_rect(rect, egui::Sense::hover());
                app.draw_points(ui.painter(), rect, 1.0, &resp);
            })
            .shapes
            .into_iter()
            .filter(|c| {
                matches!(&c.shape, egui::Shape::Path(p)
                    if p.stroke.color == egui::epaint::ColorMode::Solid(color::SELECT))
            })
            .count()
        };
        assert_eq!(outlines(&app), 0, "a plain path draws its own strokes");
        let page = app.session.doc.first_page();
        let rect = app.session.doc.get(page).unwrap().children()[0];
        let link = mastik_core::live_brush::BrushLink::new(rect, Mode::Art(Art::DEFAULT));
        assert!(app.session.commit(Transaction(vec![Operation::SetBrush {
            id,
            brush: Some(link),
        }])));
        assert_eq!(app.edited_path(), Some(id), "fixture: still edited");
        assert_eq!(outlines(&app), 1, "outlined");
    }

    /// Auto-scroll moves the view toward the pointer, and `autopan_total` records
    /// exactly what the camera did. A press comes first: `interact_pointer_pos` is
    /// `None` otherwise.
    #[test]
    fn reaching_the_canvas_edge_scrolls_the_view_toward_the_pointer() {
        let ctx = crate::theme::test_context();
        let (mut app, _, _) = app_with_two_rects(&ctx);
        app.canvas_px = (800, 600);
        app.drag = Drag::TextSelect;
        let area = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));

        let press = |pos: egui::Pos2, pressed: bool| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        let frame = |ctx: &egui::Context, events: Vec<egui::Event>, app: &mut MastikApp| {
            let input = egui::RawInput {
                screen_rect: Some(area),
                events,
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| {
                let resp = ui.interact(
                    area,
                    egui::Id::unique("autopan-probe"),
                    egui::Sense::click_and_drag(),
                );
                app.autopan(ui, &resp, area, 1.0);
            });
        };

        // A warm-up frame: egui resolves a press against last frame's widget rects.
        let middle = egui::pos2(400.0, 300.0);
        frame(&ctx, vec![egui::Event::PointerMoved(middle)], &mut app);
        // Middle of the canvas: in neither band.
        frame(
            &ctx,
            vec![egui::Event::PointerMoved(middle), press(middle, true)],
            &mut app,
        );
        let settled = app.session.camera.center;
        assert_eq!(
            app.autopan_total,
            Vec2::ZERO,
            "the middle of the canvas is clear of both bands — nothing to scroll"
        );

        // Now reach past the right edge with the button still down.
        for _ in 0..3 {
            frame(
                &ctx,
                vec![egui::Event::PointerMoved(egui::pos2(799.0, 300.0))],
                &mut app,
            );
        }
        let moved = app.session.camera.center - settled;
        assert!(
            moved.x > 0.0,
            "reaching right has to take the view right; a flipped sign makes the \
             canvas flee the thing being dragged toward it ({moved:?})"
        );
        assert!(
            moved.y.abs() < 1e-9,
            "the pointer was clear of the top and bottom bands ({moved:?})"
        );
        assert_eq!(
            app.autopan_total, moved,
            "the accumulator has to record exactly what the camera did, or a \
             cancel puts the view back somewhere else"
        );
    }

    /// The cursor ladder's ordering: panning over arming, arming under a live draw.
    /// Read from the `FullOutput` of real frames.
    #[test]
    fn the_cursor_ladder_puts_panning_over_arming_and_arming_under_a_live_draw() {
        let ctx = crate::theme::test_context();
        let (mut app, a, _) = app_with_two_rects(&ctx);
        app.canvas_px = (800, 600);
        let area = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
        let at = egui::pos2(400.0, 300.0);

        // Two frames per case (egui resolves hover against last frame's rects), read
        // from the `FullOutput`.
        let icon = |app: &mut MastikApp, keys: Vec<egui::Key>| {
            let mut last = egui::CursorIcon::Default;
            for _ in 0..2 {
                let input = egui::RawInput {
                    screen_rect: Some(area),
                    events: keys
                        .iter()
                        .map(|key| egui::Event::Key {
                            key: *key,
                            physical_key: None,
                            pressed: true,
                            repeat: false,
                            modifiers: Default::default(),
                        })
                        .chain(std::iter::once(egui::Event::PointerMoved(at)))
                        .collect(),
                    ..Default::default()
                };
                let out = ctx.run_ui(input, |ui| {
                    let resp = ui.interact(
                        area,
                        egui::Id::unique("cursor-probe"),
                        egui::Sense::click_and_drag(),
                    );
                    app.canvas_cursor(ui, &resp, area, 1.0);
                });
                last = out.platform_output.cursor_icon;
            }
            last
        };

        app.tool = Tool::Hand;
        assert_eq!(
            icon(&mut app, vec![]),
            egui::CursorIcon::Grab,
            "the hand tool arms a pan: an open hand"
        );

        app.tool = Tool::Rect;
        assert_eq!(
            icon(&mut app, vec![egui::Key::Space]),
            egui::CursorIcon::Grab,
            "and so does Space from any tool in normal mode"
        );

        app.drag = Drag::Pan;
        assert_eq!(
            icon(&mut app, vec![]),
            egui::CursorIcon::Grabbing,
            "a pan in hand outranks arming: a closed hand"
        );

        // `reshape_create` claims Space mid-draw, so nothing pans.
        app.drag = Drag::Create {
            id: a,
            parent: app.session.doc.first_page(),
            parent_world: Affine::IDENTITY,
            start: Point::ZERO,
            shape: Tool::Rect,
            sides: 4,
            last: Point::ZERO,
        };
        assert_eq!(
            icon(&mut app, vec![egui::Key::Space]),
            egui::CursorIcon::Crosshair,
            "Space during a create drag repositions the shape rather than panning, \
             so the cursor stays the tool's own"
        );
    }

    /// A polygon or star being drawn shows its count beside the pointer and keeps
    /// its size pill under the box.
    /// flip: `draw_create_badge` returning after the count pill → fails at "keeps the size pill".
    #[test]
    fn a_drawn_polygon_shows_its_sides_and_its_size() {
        let ctx = crate::theme::test_context();
        let (mut app, a, _) = app_with_two_rects(&ctx);
        app.canvas_px = (800, 600);
        let area = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
        let start = app.to_world(egui::pos2(200.0, 200.0), area, 1.0);
        let at = egui::pos2(360.0, 320.0);
        for (shape, sides, want) in [(Tool::Polygon, 7, "7 sides"), (Tool::Star, 5, "5 points")] {
            app.drag = Drag::Create {
                id: a,
                parent: app.session.doc.first_page(),
                parent_world: Affine::IDENTITY,
                start,
                shape,
                sides,
                last: start,
            };
            let mut texts = Vec::new();
            for events in [
                // The probe exists a frame before the press lands on it.
                vec![egui::Event::PointerMoved(egui::pos2(200.0, 200.0))],
                vec![egui::Event::PointerButton {
                    pos: egui::pos2(200.0, 200.0),
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                }],
                vec![egui::Event::PointerMoved(at)],
                vec![egui::Event::PointerMoved(at)],
            ] {
                let input = egui::RawInput {
                    screen_rect: Some(area),
                    events,
                    ..Default::default()
                };
                let out = ctx.run_ui(input, |ui| {
                    let resp = ui.interact(
                        area,
                        egui::Id::unique("badge-probe"),
                        egui::Sense::click_and_drag(),
                    );
                    let _ = app.draw_create_badge(ui, ui.painter(), area, 1.0, &resp);
                });
                texts = out
                    .shapes
                    .iter()
                    .filter_map(|c| match &c.shape {
                        egui::Shape::Text(t) => Some(t.galley.job.text.clone()),
                        _ => None,
                    })
                    .collect::<Vec<_>>();
            }
            assert!(
                texts.iter().any(|t| t == want),
                "{want} beside the pointer: {texts:?}"
            );
            assert!(
                texts.iter().any(|t| t.contains('×')),
                "keeps the size pill: {texts:?}"
            );
        }
    }

    /// A move dragged across the moved layer's own corner keeps the arrow; the
    /// same spot at rest shows the resize arrow.
    /// flip: drop the `Drag::Move` arm in `canvas_cursor` → fails at the move assert.
    #[test]
    fn a_move_shows_no_resize_cursor_over_a_handle() {
        let ctx = crate::theme::test_context();
        let (mut app, a, _) = app_with_two_rects(&ctx);
        app.canvas_px = (800, 600);
        app.session.selection.set(vec![a]);
        let area = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
        let corner = app.to_screen(Point::new(100.0, 100.0), area, 1.0);

        let icon = |app: &mut MastikApp| {
            let mut last = egui::CursorIcon::Default;
            for _ in 0..2 {
                let input = egui::RawInput {
                    screen_rect: Some(area),
                    events: vec![egui::Event::PointerMoved(corner)],
                    ..Default::default()
                };
                let out = ctx.run_ui(input, |ui| {
                    let resp = ui.interact(
                        area,
                        egui::Id::unique("cursor-probe"),
                        egui::Sense::click_and_drag(),
                    );
                    app.canvas_cursor(ui, &resp, area, 1.0);
                });
                last = out.platform_output.cursor_icon;
            }
            last
        };

        assert_eq!(
            icon(&mut app),
            egui::CursorIcon::ResizeNwSe,
            "the fixture's pointer has to sit on the corner handle"
        );
        app.drag = Drag::Move {
            anchor: Point::new(50.0, 50.0),
        };
        assert_eq!(icon(&mut app), egui::CursorIcon::Default);
    }

    /// The Select arrow's badge says what a press would do with the keys held:
    /// Shift adds anywhere, Alt duplicates over a layer and subtracts over empty
    /// canvas, Ctrl selects inside a layer and does nothing over empty canvas, and
    /// the Scale tool's own badge gives way to a modifier's.
    /// flip: `select_rest_cursor`'s Alt arm ignoring what is under the pointer →
    /// fails at "Alt over empty canvas".
    #[test]
    fn the_select_badge_follows_the_held_keys_and_what_is_under_the_pointer() {
        let ctx = crate::theme::test_context();
        let (mut app, _, _) = app_with_two_rects(&ctx);
        app.canvas_px = (800, 600);
        let area = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
        let layer = app.to_screen(Point::new(50.0, 50.0), area, 1.0);
        let empty = app.to_screen(Point::new(150.0, 50.0), area, 1.0);

        let badge = |app: &MastikApp, at: egui::Pos2, modifiers: egui::Modifiers| {
            let mut got = None;
            let input = crate::input::with_modifiers(
                egui::RawInput {
                    screen_rect: Some(area),
                    ..Default::default()
                },
                modifiers,
            );
            let _ = ctx.run_ui(input, |ui| {
                got = app.select_rest_cursor(ui, at, area, 1.0).1;
            });
            got
        };
        let over = |app: &MastikApp, at: egui::Pos2| {
            let mut got = None;
            let input = egui::RawInput {
                screen_rect: Some(area),
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| got = app.layer_under(ui, at, area, 1.0));
            got
        };
        let arrow = |b: Option<Badge>| Some(Bitmap::Arrow(b));
        let none = egui::Modifiers::NONE;
        assert!(over(&app, layer).is_some(), "the fixture's layer");
        assert!(over(&app, empty).is_none(), "and its gap");

        assert_eq!(badge(&app, layer, none), arrow(None));
        assert_eq!(
            badge(&app, empty, egui::Modifiers::SHIFT),
            arrow(Some(Badge::Plus))
        );
        assert_eq!(
            badge(&app, layer, egui::Modifiers::SHIFT),
            arrow(Some(Badge::Plus))
        );
        assert_eq!(
            badge(&app, layer, egui::Modifiers::ALT),
            arrow(Some(Badge::Duplicate))
        );
        assert_eq!(
            badge(&app, empty, egui::Modifiers::ALT),
            arrow(Some(Badge::Minus)),
            "Alt over empty canvas"
        );
        assert_eq!(
            badge(&app, layer, egui::Modifiers::COMMAND),
            arrow(Some(Badge::Deep))
        );
        assert_eq!(badge(&app, empty, egui::Modifiers::COMMAND), arrow(None));

        app.tool = Tool::Scale;
        assert_eq!(badge(&app, empty, none), arrow(Some(Badge::Scale)));
        assert_eq!(
            badge(&app, layer, egui::Modifiers::ALT),
            arrow(Some(Badge::Duplicate))
        );
    }

    /// The pen's badge: continue on an open path's end with no path in flight,
    /// close on the run's first anchor, and convert while Alt pulls a handle.
    #[test]
    fn the_pen_badge_says_what_its_press_does() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        app.tool = Tool::Pen;
        assert_eq!(
            app.pen_badge(Some(Point::new(500.0, 500.0)), false),
            None,
            "bare canvas"
        );
        app.pen = Some(PenState {
            parent: app.session.doc.first_page(),
            parent_world: Affine::IDENTITY,
            anchors: vec![
                PenAnchor::corner(Point::ZERO),
                PenAnchor::corner(Point::new(100.0, 0.0)),
                PenAnchor::corner(Point::new(100.0, 100.0)),
            ],
            shaping: false,
            editing: None,
        });
        assert_eq!(
            app.pen_badge(Some(Point::new(1.0, 1.0)), false),
            Some(Badge::Close)
        );
        assert_eq!(app.pen_badge(Some(Point::new(300.0, 300.0)), false), None);
        if let Some(pen) = app.pen.as_mut() {
            pen.shaping = true;
        }
        assert_eq!(app.pen_badge(None, true), Some(Badge::Convert));
        assert_eq!(app.pen_badge(None, false), None);
    }

    /// `cancel_gesture` is armed by each of our own witnesses without egui's
    /// `dragged_id` (which blinks on a short right-click) and is a no-op when idle.
    #[test]
    fn cancelling_needs_a_witness_and_our_two_do_not_blink() {
        let ctx = crate::theme::test_context();
        let (mut app, a, _) = app_with_two_rects(&ctx);
        assert!(
            !app.cancel_gesture(&ctx),
            "an idle app has nothing to cancel — a gate any wider than this takes \
             the right-click that removes a gradient stop"
        );

        app.drag = Drag::TextSelect;
        assert!(app.cancel_gesture(&ctx), "a canvas drag is a witness");
        assert!(matches!(app.drag, Drag::None), "and it is dropped");

        // The one that blinks is egui's; ours are tested with `dragged_id` empty.
        assert!(ctx.dragged_id().is_none(), "the fixture has no egui drag");
        app.in_flight.session_scrub = Some((a, Default::default(), Default::default()));
        assert!(
            app.cancel_gesture(&ctx),
            "a scrub previewing through the session is a witness of its own, and \
             it is the one that survives a click too short to span a frame"
        );
        assert!(app.in_flight.session_scrub.is_none(), "and it is taken");

        // Neither shows through `has_gesture_preview`: `SetExports` never reaches
        // `set_preview` and `SetGuidePosition` leaves `overrides` empty.
        app.in_flight.export_scrub = Some((crate::panels::ExportNumber::Quality, 0, 0.8));
        assert!(
            app.cancel_gesture(&ctx),
            "the export quality scrub is a witness"
        );
        app.in_flight.export_scrub = None;

        app.in_flight.guide_position_drag = Some((mastik_core::GuideAxis::Vertical, 100.0));
        assert!(
            app.cancel_gesture(&ctx),
            "and so is the inspector's guide-position field"
        );
        app.in_flight.guide_position_drag = None;

        app.layer_drag = None;
        app.session.selection.set_one(a);
        assert!(
            !app.cancel_gesture(&ctx),
            "and back to a strict no-op once every witness is gone"
        );
    }

    /// A valved field's teardown drops the gesture's preview and leaves a live
    /// text session's alone, on both the commit and the `Escape` disengage arms.
    #[test]
    fn a_valved_edit_does_not_take_a_live_text_sessions_preview_with_it() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, a, _) = app_with_two_rects(&ctx);

        let session_tx = Transaction(vec![Operation::SetOpacity {
            id: a,
            opacity: 0.5,
        }]);

        // Focused, then unfocused: `engaged` then `was_engaged`, the disengage arm.
        let drive = |app: &mut MastikApp, escape: bool, session: bool| {
            let area = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(200.0, 60.0));
            let mut id = None;
            // Frame one: focused, so the valve arms.
            let _ = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(area),
                    ..Default::default()
                },
                |ui| {
                    let r = ui.allocate_response(egui::vec2(80.0, 20.0), egui::Sense::click());
                    r.request_focus();
                    id = Some(r.id);
                    app.edit_valve(&r, Transaction(vec![]));
                },
            );
            // Re-seeded between the frames so the control case has no session preview.
            if session {
                app.session.set_session_preview(&session_tx, None);
            }
            // Frame two: focus surrendered, so `was_engaged && !engaged`.
            let events = if escape {
                vec![egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Default::default(),
                }]
            } else {
                Vec::new()
            };
            let _ = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(area),
                    events,
                    ..Default::default()
                },
                |ui| {
                    let r = ui.allocate_response(egui::vec2(80.0, 20.0), egui::Sense::click());
                    r.surrender_focus();
                    app.edit_valve(&r, Transaction(vec![]));
                },
            );
        };

        // Asserted on the ink: `display_node` is what every panel and the scene read.
        let shown = |app: &MastikApp| app.session.display_node(a).map(|n| n.opacity());

        drive(&mut app, false, true);
        assert_eq!(
            shown(&app),
            Some(0.5),
            "the commit path must leave the session's uncommitted content on the canvas"
        );

        app.session.clear_preview();
        drive(&mut app, true, true);
        assert_eq!(
            shown(&app),
            Some(0.5),
            "and so must the Escape path, which is the one where nothing else clears"
        );

        // The control: with no session preview, the teardown really does clear.
        app.session.clear_preview();
        app.session.set_preview(&session_tx);
        drive(&mut app, true, false);
        assert_eq!(
            shown(&app),
            Some(1.0),
            "a plain gesture preview is still dropped"
        );
    }

    /// A valved field engaged over a live text session previews over the session's
    /// content, and its release winds back to the session alone (a `SetOpacity`
    /// stands in for `SetText`, which needs a font).
    #[test]
    fn a_valved_edit_engaged_over_a_live_text_session_previews_over_it_not_instead_of_it() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, a, _) = app_with_two_rects(&ctx);

        let session_tx = Transaction(vec![Operation::SetOpacity {
            id: a,
            opacity: 0.5,
        }]);
        let field_tx = Transaction(vec![Operation::SetTransform {
            id: a,
            transform: Affine::translate((120.0, 0.0)),
        }]);

        let area = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(200.0, 60.0));
        // One frame of a valved field: `focused` decides `engaged`, `escape` which
        // disengage arm is taken.
        let frame = |app: &mut MastikApp, focused: bool, escape: bool, tx: Transaction| {
            let events = match escape {
                true => vec![egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Default::default(),
                }],
                false => Vec::new(),
            };
            let _ = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(area),
                    events,
                    ..Default::default()
                },
                |ui| {
                    let r = ui.allocate_response(egui::vec2(80.0, 20.0), egui::Sense::click());
                    if focused {
                        r.request_focus();
                    } else {
                        r.surrender_focus();
                    }
                    app.edit_valve(&r, tx.clone());
                },
            );
        };

        let opacity = |app: &MastikApp| app.session.display_node(a).map(|n| n.opacity());
        let x = |app: &MastikApp| {
            app.session
                .preview_local_transform(a)
                .map(|t| t.translation().x)
        };

        // The session's preview is standing, the way `preview_session` leaves it.
        app.session.set_session_preview(&session_tx, None);
        frame(&mut app, true, false, field_tx.clone());

        assert_eq!(
            opacity(&app),
            Some(0.5),
            "the live session's uncommitted content must survive a field engaging over it"
        );
        assert_eq!(
            x(&app),
            Some(120.0),
            "and the field's own preview must still show, or the fix is 'stop previewing'"
        );

        // `cancel_gesture`'s witness: the composed preview is both a session and a gesture.
        assert!(
            app.session.has_gesture_preview(),
            "a scrub over a live session is still a gesture in flight"
        );

        // Released with `Escape`: the other arm commits, which would mask a leftover override.
        frame(&mut app, false, true, field_tx.clone());
        assert_eq!(
            x(&app),
            Some(0.0),
            "an abandoned field's preview must not stand for the rest of the session"
        );
        assert_eq!(
            opacity(&app),
            Some(0.5),
            "and the session's content is still on the canvas after it"
        );
        assert!(
            !app.session.has_gesture_preview(),
            "with the gesture gone, only the session's preview is left"
        );

        // The commit arm: the session's preview survives it.
        frame(&mut app, true, false, field_tx.clone());
        frame(&mut app, false, false, field_tx);
        assert_eq!(
            x(&app),
            Some(120.0),
            "the committed field value is in the document now"
        );
        assert_eq!(
            opacity(&app),
            Some(0.5),
            "and an unrelated commit still does not take the live text off the canvas"
        );
    }

    /// A pointer far from a path does not walk its segments (counted), while one
    /// within slop of the ink still finds its segment.
    /// flip: drop the hull reject in `node_grab` → fails at the far-pointer count (1 against 0).
    #[test]
    fn a_pointer_away_from_a_path_does_not_walk_it() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut app = MastikApp::headless(&ctx);
        let mut ids = mastik_core::IdSource::new(0xA11);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let id = ids.mint();

        // Anchors 100 apart, so a pointer on the ink reaches the segment walk.
        let mut p = mastik_core::kurbo::BezPath::new();
        p.move_to(Point::new(0.0, 0.0));
        for i in 1..4096 {
            p.line_to(Point::new(i as f64 * 100.0, 0.0));
        }
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id,
            parent: root,
            index: 0,
            kind: NodeKind::Path {
                path: p,
                corner_radii: Vec::new(),
                corner_smoothing: 0.0,
                mirror: mastik_core::symmetry::PathMirror::NONE,
            },
            transform: None,
            name: None,
        }]))
        .expect("build the fixture");
        app.session.adopt_document(doc, None);
        app.session.selection.set_one(id);
        app.tool = Tool::Node;
        assert_eq!(
            app.edited_path(),
            Some(id),
            "the fixture arms the Node tool"
        );

        // On the ink, mid-path — the answer must be a segment and must not move.
        assert!(
            matches!(
                app.node_grab(Point::new(2050.0, 0.0)),
                Some(NodeGrab::Segment(..))
            ),
            "a pointer on the ink still finds its segment"
        );
        // And just off it, inside the grab slop — the case the inflation is for.
        assert!(
            matches!(
                app.node_grab(Point::new(2050.0, 1.0)),
                Some(NodeGrab::Segment(..))
            ),
            "and so does one within grabbing distance of it"
        );

        // Counted: the walk runs for a pointer near the path, not far from it.
        let walks = |at: Point| {
            let before = app.segment_walks.get();
            let _ = app.node_grab(at);
            app.segment_walks.get() - before
        };
        assert_eq!(walks(Point::new(2050.0, 0.0)), 1, "on the ink, it walks");
        assert_eq!(
            walks(Point::new(2050.0, 50_000.0)),
            0,
            "and 50,000 units away it must not"
        );
        // The far corner: outside the hull on both axes.
        assert_eq!(walks(Point::new(-50_000.0, -50_000.0)), 0);
    }

    /// A move drag walks the document once (counted by `frame_walks`), not once per
    /// selected layer, and a commit invalidates the artboard memo.
    /// flip: drop the `index.at != Some(revision)` guard → fails at the first count (20 against 0).
    #[test]
    fn a_move_drag_walks_the_document_once_however_many_layers_are_selected() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut app = MastikApp::headless(&ctx);
        let mut ids = mastik_core::IdSource::new(7);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let mut ops = Vec::new();
        let mut roots = Vec::new();
        for i in 0..20 {
            let id = ids.mint();
            roots.push(id);
            ops.push(Operation::CreateNode {
                id,
                parent: root,
                index: i,
                kind: rect(10.0, 10.0),
                transform: Some(Affine::translate((i as f64 * 20.0, 0.0))),
                name: None,
            });
        }
        doc.apply(&Transaction(ops)).expect("build the fixture");
        app.session.adopt_document(doc, None);
        app.session.selection.set(roots.clone());

        // One read to fill the memo.
        let _ = app.artboards();
        let before = app.frame_walks();
        let _ = app.leaving_their_frames(Vec2::new(5.0, 5.0));
        assert_eq!(
            app.frame_walks() - before,
            0,
            "twenty roots asked the same question twenty times and it was answered once"
        );

        // An edit invalidates the memo: a commit is when an artboard can appear, vanish or move.
        let moved = roots[0];
        app.session
            .commit(Transaction(vec![Operation::SetTransform {
                id: moved,
                transform: Affine::translate((3.0, 3.0)),
            }]));
        let _ = app.artboards();
        assert_eq!(
            app.frame_walks() - before,
            1,
            "a commit must make the next read re-walk"
        );
    }

    /// Cancelling a drag that auto-scrolled puts the view back; only the
    /// auto-scroll is undone (a zoom or wheel-pan stays).
    #[test]
    fn cancelling_a_drag_that_auto_scrolled_puts_the_view_back() {
        let ctx = crate::theme::test_context();
        let (mut app, _, _) = app_with_two_rects(&ctx);
        app.canvas_px = (800, 600);
        app.drag = Drag::TextSelect;
        let area = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
        let home = app.session.camera.center;

        let frame = |events: Vec<egui::Event>, app: &mut MastikApp| {
            let input = egui::RawInput {
                screen_rect: Some(area),
                events,
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| {
                let resp = ui.interact(
                    area,
                    egui::Id::unique("cancel-autopan-probe"),
                    egui::Sense::click_and_drag(),
                );
                app.autopan(ui, &resp, area, 1.0);
            });
        };
        let middle = egui::pos2(400.0, 300.0);
        frame(vec![egui::Event::PointerMoved(middle)], &mut app);
        frame(
            vec![
                egui::Event::PointerMoved(middle),
                egui::Event::PointerButton {
                    pos: middle,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: Default::default(),
                },
            ],
            &mut app,
        );
        for _ in 0..3 {
            frame(
                vec![egui::Event::PointerMoved(egui::pos2(799.0, 300.0))],
                &mut app,
            );
        }
        assert!(
            app.autopan_total.x > 0.0,
            "the fixture has to have actually scrolled: {:?}",
            app.autopan_total
        );

        assert!(app.cancel_gesture(&ctx), "the drag is a witness");
        assert_eq!(
            app.session.camera.center, home,
            "the view goes home with the layer"
        );
        assert_eq!(
            app.autopan_total,
            Vec2::ZERO,
            "and the accumulator is spent, or the next cancel moves the view again"
        );
    }

    /// An arrow key reaches the caret or the keymap and never both: `text_mode_input`
    /// moves the caret on a plain arrow and leaves an Alt-arrow for the nudge.
    #[test]
    fn an_arrow_key_reaches_the_caret_or_the_keymap_but_never_both() {
        let ctx = crate::theme::test_context();
        let (mut app, _, _) = app_with_two_rects(&ctx);
        app.canvas_px = (800, 600);
        let area = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));

        let text = mastik_core::IdSource::new(800).mint();
        app.session
            .try_commit(Transaction(vec![Operation::CreateNode {
                id: text,
                parent: app.session.doc.first_page(),
                index: 2,
                kind: {
                    // The app's own authoring default.
                    let parts = crate::fonts::FontService::default_text_parts();
                    mastik_core::NodeKind::Text {
                        content: "hello world".into(),
                        style: Box::new(parts.style),
                        spans: parts.spans,
                        para_spans: parts.para_spans,
                        paragraph: parts.paragraph,
                        block: parts.block,
                        sizing: parts.sizing,
                        on_path: None,
                        on_path_flip: false,
                        on_path_offset: 0.0,
                    }
                },
                transform: Some(Affine::translate((400.0, 400.0))),
                name: None,
            }]))
            .expect("add the text node");
        // No world point: it selects all, so the caret has room to move.
        app.begin_edit_text(Some(text), None);

        let caret = |app: &MastikApp| {
            app.text
                .as_ref()
                .expect("the session is live")
                .editor
                .selected_range()
                .end
        };
        let arrow = |app: &mut MastikApp, alt: bool| {
            let modifiers = egui::Modifiers {
                alt,
                ..Default::default()
            };
            let input = crate::input::with_modifiers(
                egui::RawInput {
                    screen_rect: Some(area),
                    events: vec![egui::Event::Key {
                        key: egui::Key::ArrowLeft,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers,
                    }],
                    ..Default::default()
                },
                modifiers,
            );
            let _ = ctx.run_ui(input, |ui| {
                let resp = ui.interact(
                    area,
                    egui::Id::unique("arrow-probe"),
                    egui::Sense::click_and_drag(),
                );
                app.text_mode_input(ui, &resp, area, 1.0);
            });
        };

        let start = caret(&app);
        assert!(
            start > 0,
            "select-all leaves the caret with room to move left"
        );

        arrow(&mut app, true);
        assert_eq!(
            caret(&app),
            start,
            "Alt+← belongs to the keymap — it nudges the layer, and the caret must \
             not move with it"
        );

        arrow(&mut app, false);
        assert!(
            caret(&app) < start,
            "and a plain ← is the caret's, or the text field reads as dead"
        );
    }

    /// `Ctrl+Shift+C` centres the paragraph without writing the clipboard; the bare
    /// `Ctrl+C` control still copies.
    /// flip: drop `&& !shift` from the two arms → fails at the first assertion.
    #[test]
    fn ctrl_shift_c_centres_the_paragraph_without_copying() {
        let ctx = crate::theme::test_context();
        let (mut app, _, _) = app_with_two_rects(&ctx);
        app.canvas_px = (800, 600);
        let area = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));

        let text = mastik_core::IdSource::new(801).mint();
        app.session
            .try_commit(Transaction(vec![Operation::CreateNode {
                id: text,
                parent: app.session.doc.first_page(),
                index: 2,
                kind: {
                    let parts = crate::fonts::FontService::default_text_parts();
                    mastik_core::NodeKind::Text {
                        content: "hello world".into(),
                        style: Box::new(parts.style),
                        spans: parts.spans,
                        para_spans: parts.para_spans,
                        paragraph: parts.paragraph,
                        block: parts.block,
                        sizing: parts.sizing,
                        on_path: None,
                        on_path_flip: false,
                        on_path_offset: 0.0,
                    }
                },
                transform: Some(Affine::translate((400.0, 400.0))),
                name: None,
            }]))
            .expect("add the text node");
        // Selects all, so there is something for a copy to take.
        app.begin_edit_text(Some(text), None);
        assert!(
            !app.text
                .as_ref()
                .expect("the session is live")
                .editor
                .selected_text()
                .is_empty(),
            "fixture: the selection must be non-empty, or a copy would write \
             nothing whatever the guard says"
        );

        // `egui_winit` turns the chord into `Event::Copy`, so only the frame's modifiers show the shift.
        let copy_under = |app: &mut MastikApp, shift: bool| {
            let modifiers = egui::Modifiers {
                command: true,
                shift,
                ..Default::default()
            };
            let input = crate::input::with_modifiers(
                egui::RawInput {
                    screen_rect: Some(area),
                    events: vec![egui::Event::Copy],
                    ..Default::default()
                },
                modifiers,
            );
            let out = ctx.run_ui(input, |ui| {
                let resp = ui.interact(
                    area,
                    egui::Id::unique("copy-probe"),
                    egui::Sense::click_and_drag(),
                );
                app.text_mode_input(ui, &resp, area, 1.0);
            });
            out.platform_output.commands.len()
        };

        assert_eq!(
            copy_under(&mut app, true),
            0,
            "Ctrl+Shift+C is centre-align — it must not also write the clipboard"
        );
        assert_eq!(
            copy_under(&mut app, false),
            1,
            "control: a bare Ctrl+C still copies out of a text session, which is \
             the thing D217 added and the plausible wrong fix would remove"
        );
    }

    /// Drawing the inspector commits and previews nothing, over a layer with paint.
    #[test]
    fn laying_out_the_inspector_commits_nothing_and_previews_nothing() {
        let ctx = crate::theme::test_context();
        let (mut app, a, _) = app_with_two_rects(&ctx);
        app.session
            .try_commit(Transaction(vec![
                Operation::SetFills {
                    id: a,
                    fills: mastik_core::keyed_by_position([mastik_core::Fill {
                        brush: mastik_core::Brush::Solid(mastik_core::peniko::Color::WHITE).into(),
                        visible: true,
                    }]),
                },
                Operation::SetStrokes {
                    id: a,
                    strokes: mastik_core::keyed_by_position([
                        mastik_core::Stroke {
                            width: 2.0,
                            ..Default::default()
                        },
                        mastik_core::Stroke {
                            width: 4.0,
                            ..Default::default()
                        },
                    ]),
                },
            ]))
            .expect("give it paint to draw");
        app.session.selection.set_one(a);

        let before = app.session.revision();
        for _ in 0..2 {
            let _ = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::pos2(0.0, 0.0),
                        egui::vec2(280.0, 900.0),
                    )),
                    ..Default::default()
                },
                |ui| app.inspector_ui(ui),
            );
        }
        assert_eq!(
            app.session.revision(),
            before,
            "no pointer touched anything, so nothing may have been committed"
        );
        assert!(
            !app.session.has_gesture_preview(),
            "and nothing may be left previewing — a preview outliving the frame that \
             made it is the snapshot every later write is then built from"
        );
    }

    /// A slot preview shows exactly the paint the later commit lands on.
    #[test]
    fn previewing_a_slot_shows_exactly_what_committing_it_will_do() {
        use crate::panels::paint::PaintSlot;
        let ctx = crate::theme::test_context();
        let (mut app, a, _) = app_with_two_rects(&ctx);
        app.session
            .try_commit(Transaction(vec![Operation::SetFills {
                id: a,
                fills: mastik_core::keyed_by_position([mastik_core::Fill {
                    brush: mastik_core::Brush::Solid(mastik_core::peniko::Color::WHITE).into(),
                    visible: true,
                }]),
            }]))
            .expect("a fill to edit");
        let red = mastik_core::Brush::Solid(mastik_core::peniko::Color::from_rgb8(255, 0, 0));
        let shown = |app: &MastikApp| {
            app.session
                .display_node(a)
                .map(|n| n.paint().fills[0].brush.clone())
        };

        let before = app.session.revision();
        assert!(
            app.preview_slot(a, PaintSlot::Fill(0), red.clone()),
            "a fill slot is previewable"
        );
        assert_eq!(
            app.session.revision(),
            before,
            "a preview is not a commit — this is the whole of the distinction"
        );
        let previewed = shown(&app);
        assert_eq!(
            previewed,
            Some(red.clone().into()),
            "and the panel reads it back through the override, or the drag shows \
             the old colour"
        );

        app.write_slot(a, PaintSlot::Fill(0), red.clone());
        assert_ne!(app.session.revision(), before, "a write *is* a commit");
        assert_eq!(
            shown(&app),
            previewed,
            "and it lands on the colour the preview promised"
        );
    }

    /// `write_slot`, `preview_slot` and `valve_slot` each divert a character-scoped slot
    /// onto the type's own `TextStyle::color`; the last needs a real drag.
    #[test]
    fn a_character_scoped_slot_is_diverted_onto_the_types_own_colour() {
        use crate::panels::paint::PaintSlot;
        let ctx = crate::theme::test_context();
        let (mut app, _, _) = app_with_two_rects(&ctx);
        let parts = crate::fonts::FontService::default_text_parts();
        let text = mastik_core::IdSource::new(810).mint();
        app.session
            .try_commit(Transaction(vec![Operation::CreateNode {
                id: text,
                parent: app.session.doc.first_page(),
                index: 2,
                kind: mastik_core::NodeKind::Text {
                    content: "hello".into(),
                    style: Box::new(parts.style),
                    spans: parts.spans,
                    para_spans: parts.para_spans,
                    paragraph: parts.paragraph,
                    block: parts.block,
                    sizing: parts.sizing,
                    on_path: None,
                    on_path_flip: false,
                    on_path_offset: 0.0,
                },
                transform: None,
                name: None,
            }]))
            .expect("a text node");
        assert!(
            app.session
                .doc
                .get(text)
                .is_some_and(|n| n.paint().fills.is_empty()),
            "the fixture starts with no fills, or the assertions below prove nothing"
        );

        let blue = mastik_core::peniko::Color::from_rgb8(0, 0, 255);
        let brush = mastik_core::Brush::Solid(blue);
        let colour = |app: &MastikApp| match app.session.display_node(text).map(|n| n.kind()) {
            Some(mastik_core::NodeKind::Text { style, .. }) => style.color,
            _ => None,
        };
        let fills = |app: &MastikApp| app.session.doc.get(text).map(|n| n.paint().fills.len());

        app.write_slot(text, PaintSlot::TextColor, brush.clone());
        assert_eq!(
            colour(&app),
            Some(blue),
            "`write_slot` has to divert a text colour onto the type's own style"
        );
        assert_eq!(fills(&app), Some(0), "and never onto the fill list");

        // A fresh node, so the commit above cannot stand in for the preview.
        let (mut app, _, _) = app_with_two_rects(&ctx);
        let parts = crate::fonts::FontService::default_text_parts();
        let second = mastik_core::IdSource::new(811).mint();
        app.session
            .try_commit(Transaction(vec![Operation::CreateNode {
                id: second,
                parent: app.session.doc.first_page(),
                index: 2,
                kind: mastik_core::NodeKind::Text {
                    content: "hello".into(),
                    style: Box::new(parts.style),
                    spans: parts.spans,
                    para_spans: parts.para_spans,
                    paragraph: parts.paragraph,
                    block: parts.block,
                    sizing: parts.sizing,
                    on_path: None,
                    on_path_flip: false,
                    on_path_offset: 0.0,
                },
                transform: None,
                name: None,
            }]))
            .expect("a second text node");
        let before = app.session.revision();
        let _ = app.preview_slot(second, PaintSlot::TextColor, brush);
        let previewed = match app.session.display_node(second).map(|n| n.kind()) {
            Some(mastik_core::NodeKind::Text { style, .. }) => style.color,
            _ => None,
        };
        assert_eq!(
            previewed,
            Some(blue),
            "`preview_slot` diverts it the same way and shows the same colour"
        );
        assert_eq!(
            app.session.revision(),
            before,
            "and it is still a preview — the commit is owed at the end of the \
             session, not the end of the drag (§9.3)"
        );

        let area = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(400.0, 400.0));
        let third = mastik_core::IdSource::new(812).mint();
        let parts = crate::fonts::FontService::default_text_parts();
        app.session
            .try_commit(Transaction(vec![Operation::CreateNode {
                id: third,
                parent: app.session.doc.first_page(),
                index: 3,
                kind: mastik_core::NodeKind::Text {
                    content: "hello".into(),
                    style: Box::new(parts.style),
                    spans: parts.spans,
                    para_spans: parts.para_spans,
                    paragraph: parts.paragraph,
                    block: parts.block,
                    sizing: parts.sizing,
                    on_path: None,
                    on_path_flip: false,
                    on_path_offset: 0.0,
                },
                transform: None,
                name: None,
            }]))
            .expect("a third text node");
        let green = mastik_core::peniko::Color::from_rgb8(0, 255, 0);
        let mut dragged = false;
        for (i, pos) in [
            egui::pos2(100.0, 100.0),
            egui::pos2(100.0, 100.0),
            egui::pos2(180.0, 100.0),
        ]
        .into_iter()
        .enumerate()
        {
            let mut events = vec![egui::Event::PointerMoved(pos)];
            if i == 1 {
                events.push(egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: Default::default(),
                });
            }
            let _ = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(area),
                    events,
                    ..Default::default()
                },
                |ui| {
                    let resp = ui.interact(
                        area,
                        egui::Id::unique("valve-probe"),
                        egui::Sense::click_and_drag(),
                    );
                    dragged |= resp.dragged();
                    app.valve_slot(
                        &resp,
                        third,
                        PaintSlot::TextColor,
                        mastik_core::Brush::Solid(green),
                    );
                },
            );
        }
        assert!(
            dragged,
            "the fixture has to reach a real drag, or this proves nothing"
        );
        assert_eq!(
            match app.session.display_node(third).map(|n| n.kind()) {
                Some(mastik_core::NodeKind::Text { style, .. }) => style.color,
                _ => None,
            },
            Some(green),
            "`valve_slot` diverts a character-scoped slot too — all three do, which \
             is the whole of what `char_scoped` is for"
        );
    }

    /// Both rects selected and turned 60° about their centre, the orientation kept on the selection.
    fn app_with_a_turned_pair(ctx: &egui::Context) -> MastikApp {
        let (mut app, a, b) = app_with_two_rects(ctx);
        app.session.selection.set(vec![a, b]);
        let union = app
            .session
            .resolved
            .world_bounds(a)
            .unwrap()
            .union(app.session.resolved.world_bounds(b).unwrap());
        let pivot = union.center();
        let at = pivot + Vec2::new(100.0 * 0.5, 100.0 * 3f64.sqrt() / 2.0);
        let (tx, turn) = app.rotate_tx(Target::Selection, pivot, 0.0, at, false);
        app.session.try_commit(tx).expect("the turn commits");
        app.session.selection.set_frame(turn);
        app
    }

    /// The world position of a corner of the box the handles are drawn on
    /// (`frame * box corner`, as `selection_handles` places it).
    fn drawn_corner(app: &MastikApp, handle: Handle) -> Point {
        let (frame, b) = app.selection_frame_box().expect("an oriented box");
        let (ux, uy) = handle.unit();
        frame * Point::new(b.x0 + b.width() * ux, b.y0 + b.height() * uy)
    }

    /// Dragging a turned set's corner puts that corner on the pointer and holds the
    /// opposite corner still; the unturned pass is the control.
    /// flip: `resize_tx`'s Selection arm measures the upright world-bounds union → fails at the first assertion (turned pass).
    #[test]
    fn a_turned_set_resizes_about_the_box_its_handles_are_drawn_on() {
        let ctx = crate::theme::test_context();
        for turned in [false, true] {
            let mut app = match turned {
                true => app_with_a_turned_pair(&ctx),
                false => {
                    let (mut app, a, b) = app_with_two_rects(&ctx);
                    app.session.selection.set(vec![a, b]);
                    app
                }
            };
            let (frame, _) = app.selection_frame_box().expect("an oriented box");
            let grabbed = drawn_corner(&app, Handle::TopLeft);
            let held = drawn_corner(&app, Handle::BottomRight);
            let pointer = grabbed + (frame * Point::new(-40.0, 0.0) - frame * Point::ZERO);

            let tx = app.resize_tx(
                Target::Selection,
                Handle::TopLeft,
                pointer,
                tools::Resize::geometry(false, false),
            );
            app.session.try_commit(tx).expect("the resize commits");

            let now = drawn_corner(&app, Handle::TopLeft);
            let still = drawn_corner(&app, Handle::BottomRight);
            let which = if turned { "turned" } else { "upright" };
            assert!(
                (now - pointer).hypot() < 1e-9,
                "the {which} set's dragged corner landed {:.4} units from the \
                 pointer: drawn at {grabbed:?}, dragged to {pointer:?}, ended at \
                 {now:?}",
                (now - pointer).hypot()
            );
            assert!(
                (still - held).hypot() < 1e-9,
                "the {which} set's anchored corner moved {:.4} units — a resize \
                 holds the corner opposite the one being dragged: {held:?} → \
                 {still:?}",
                (still - held).hypot()
            );
        }
    }

    /// A guide does not take a press over a lone line's endpoint, and `chrome_claims` agrees
    /// with `begin_select_drag` along the line.
    /// flip: `chrome_claims` reduced to the `handles.armed` term → fails at the endpoint assertion.
    #[test]
    fn a_guide_does_not_steal_a_press_the_chrome_claims() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let mut ids = mastik_core::IdSource::new(1);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let line = ids.mint();
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id: line,
            parent: root,
            index: 0,
            kind: NodeKind::Line {
                end: Point::new(200.0, 0.0),
            },
            transform: Some(Affine::translate((100.0, 100.0))),
            name: None,
        }]))
        .expect("a lone line");
        app.session.adopt_document(doc, None);
        app.session.selection.set(vec![line]);
        app.canvas_px = (800, 600);
        let area = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));

        assert!(
            app.selection_handles(area, 1.0).is_none(),
            "the fixture has to be a lone line, or this is about something else"
        );
        let (_, start, _) = app.line_ends(area, 1.0).expect("its endpoints are drawn");
        assert!(
            app.chrome_claims(start, area, 1.0, &None),
            "the endpoint the cursor offers a Grab for has to be claimed"
        );
        assert!(
            !app.chrome_claims(egui::pos2(700.0, 500.0), area, 1.0, &None),
            "and empty canvas is not — a predicate that always says yes would \
             pass everything above"
        );

        let _ = ctx.run_ui(Default::default(), |ui| {
            for k in 0..=40 {
                let at = egui::pos2(start.x + k as f32 * 5.0, start.y);
                let predicted = app.chrome_claims(at, area, 1.0, &None);
                app.drag = Drag::None;
                app.begin_select_drag(ui, at, area, 1.0, &None, false);
                let claimed = matches!(
                    app.drag,
                    Drag::Pivot { .. }
                        | Drag::LineEnd { .. }
                        | Drag::RailOffset { .. }
                        | Drag::Resize { .. }
                        | Drag::Rotate { .. }
                        | Drag::Skew { .. }
                        | Drag::Spacing { .. }
                );
                assert_eq!(
                    predicted, claimed,
                    "at {at:?} the guide gate and the press ladder disagree: \
                     chrome_claims said {predicted}, the ladder claimed {claimed}"
                );
            }
        });
    }

    /// A selected row's spacing bands are claimed by `chrome_claims` exactly where
    /// `begin_select_drag` starts a band drag, swept across a gap, an item and the padding.
    /// flip: `chrome_claims` without its `spacing_at` term → the sweep fails at the first band point.
    #[test]
    fn a_guide_does_not_steal_a_press_a_spacing_band_claims() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut app = MastikApp::headless(&ctx);
        let mut ids = mastik_core::IdSource::new(1);
        let root = ids.mint();
        let row = ids.mint();
        let mut ops = vec![Operation::CreateNode {
            id: row,
            parent: root,
            index: 0,
            kind: NodeKind::Artboard {
                size: Size::new(400.0, 200.0),
                corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((100.0, 100.0))),
            name: None,
        }];
        for i in 0..3 {
            ops.push(Operation::CreateNode {
                id: ids.mint(),
                parent: row,
                index: i,
                kind: NodeKind::Rect {
                    size: Size::new(40.0, 30.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            });
        }
        ops.push(Operation::SetDisplay {
            id: row,
            display: Some(mastik_core::container::Display::Flex(
                mastik_core::container::Flex {
                    column_gap: 10.0,
                    padding: [20.0; 4],
                    ..Default::default()
                },
            )),
        });
        let mut doc = Document::new(root);
        doc.apply(&Transaction(ops)).expect("a row");
        app.session.adopt_document(doc, None);
        app.session.selection.set(vec![row]);
        app.canvas_px = (800, 600);
        let area = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
        let handles = app.selection_handles(area, 1.0);
        let at_world = |app: &MastikApp, x: f64, y: f64| app.to_screen(Point::new(x, y), area, 1.0);
        let gap = at_world(&app, 165.0, 135.0);
        assert!(
            app.spacing_at(gap, area, 1.0).is_some(),
            "the fixture: a band at the gap"
        );
        let _ = ctx.run_ui(Default::default(), |ui| {
            for k in 0..=60 {
                let at = at_world(&app, 100.0 + f64::from(k) * 5.0, 135.0);
                // `spacing_at` answers only with no drag in flight.
                app.drag = Drag::None;
                let predicted = app.chrome_claims(at, area, 1.0, &handles);
                app.begin_select_drag(ui, at, area, 1.0, &handles, false);
                let claimed = matches!(
                    app.drag,
                    Drag::Resize { .. }
                        | Drag::Rotate { .. }
                        | Drag::Skew { .. }
                        | Drag::Spacing { .. }
                );
                assert_eq!(
                    predicted, claimed,
                    "at {at:?} the guide gate and the press disagree"
                );
            }
        });
    }

    /// A turned set's handles snap along the frame's axes, not the world's: at 60°
    /// the Left side travels on both world axes, upright on x alone.
    /// flip: `resize_axes`' Selection arm returns `Affine::IDENTITY` → the turned assertion fails.
    #[test]
    fn a_turned_sets_snap_axes_are_its_own() {
        let ctx = crate::theme::test_context();
        let (mut upright, a, b) = app_with_two_rects(&ctx);
        upright.session.selection.set(vec![a, b]);
        assert_eq!(
            upright.resize_axes(Target::Selection, Handle::Left),
            (true, false),
            "an upright set's Left side travels on x alone"
        );

        let turned = app_with_a_turned_pair(&ctx);
        assert_eq!(
            turned.resize_axes(Target::Selection, Handle::Left),
            (true, true),
            "a 60°-turned set's Left side travels on both world axes"
        );
    }
}

#[cfg(test)]
mod size_badge_lock_tests {
    //! Which lock the size pill reports: `query::is_effectively_locked`, not `Node::locked`,
    //! measured as the pill's width (the padlock reserves `LOCK_PT + LOCK_GAP`).

    use super::*;
    use mastik_core::kurbo::Size;

    /// A 120 × 80 rect inside a group, nothing locked yet.
    fn app_with_a_grouped_rect(ctx: &egui::Context) -> (MastikApp, NodeId, NodeId) {
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(1);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let (group, rect) = (ids.mint(), ids.mint());
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id: group,
                parent: root,
                index: 0,
                kind: NodeKind::Group,
                transform: None,
                name: None,
            },
            Operation::CreateNode {
                id: rect,
                parent: group,
                index: 0,
                kind: NodeKind::Rect {
                    size: Size::new(120.0, 80.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: Some(Affine::translate((200.0, 150.0))),
                name: None,
            },
        ]))
        .expect("build the fixture");
        app.session.adopt_document(doc, None);
        app.session.selection.set_one(rect);
        (app, group, rect)
    }

    /// The width of the pill's ground, the only filled polygon the badge draws in
    /// `color::BADGE`; asserts the badge drew at all first.
    fn pill_width(app: &MastikApp, ctx: &egui::Context) -> f32 {
        let view = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let mut drawn = false;
        let out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(view),
                ..Default::default()
            },
            |ui| {
                drawn = app
                    .draw_size_badge(ui.painter(), view, 1.0, egui::Vec2::ZERO)
                    .is_some();
            },
        );
        assert!(
            drawn,
            "no badge was drawn — the fixture is not in the state this test assumes"
        );
        out.shapes
            .into_iter()
            .find_map(|c| match c.shape {
                egui::Shape::Path(p) if p.fill == color::BADGE => {
                    Some(egui::Rect::from_points(&p.points).width())
                }
                _ => None,
            })
            .expect("the pill's ground is a filled polygon in `color::BADGE`")
    }

    /// A layer inside a locked group wears the padlock, as one locked itself does.
    /// flip: the badge reads `n.locked()` → fails at the third (grouped) assertion; the first two only set the scale.
    #[test]
    fn the_padlock_follows_the_effective_lock_not_the_nodes_own_flag() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});

        let (mut app, group, rect) = app_with_a_grouped_rect(&ctx);
        let free = pill_width(&app, &ctx);

        let lock = |app: &mut MastikApp, id, locked| {
            app.session
                .try_commit(Transaction(vec![Operation::SetLocked { id, locked }]))
                .expect("set the lock");
        };

        lock(&mut app, rect, true);
        let own = pill_width(&app, &ctx);
        // `10.0 + 5.0` is `LOCK_PT + LOCK_GAP` copied: both are local to `paint_size_pill`.
        assert_eq!(
            own - free,
            10.0 + 5.0,
            "a directly locked layer's pill is {own} against {free} free, and the \
             padlock is worth `LOCK_PT + LOCK_GAP` — so the badge is not drawing \
             the lock the way `paint_size_pill` says it does"
        );

        lock(&mut app, rect, false);
        lock(&mut app, group, true);
        assert_eq!(
            pill_width(&app, &ctx),
            own,
            "a layer inside a locked group got the unlocked pill: its box will not \
             drag and the one thing on the canvas that says why is silent"
        );
    }
}

#[cfg(test)]
mod baseline_overlay_tests {
    //! A selected text node's baselines are drawn, one per line, and the switch turns them off.

    use super::*;

    /// A text node at (400, 400) holding `lines` lines, selected.
    fn app_with_text(ctx: &egui::Context, body: &str) -> (MastikApp, NodeId) {
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(1);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let text = ids.mint();
        let parts = crate::fonts::FontService::default_text_parts();
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id: text,
            parent: root,
            index: 0,
            kind: NodeKind::Text {
                content: body.into(),
                style: Box::new(parts.style),
                spans: parts.spans,
                para_spans: parts.para_spans,
                paragraph: parts.paragraph,
                block: parts.block,
                sizing: parts.sizing,
                on_path: None,
                on_path_flip: false,
                on_path_offset: 0.0,
            },
            transform: Some(Affine::translate((400.0, 400.0))),
            name: None,
        }]))
        .expect("build the fixture");
        app.session.adopt_document(doc, None);
        app.session.selection.set_one(text);
        app.canvas_px = (800, 600);
        (app, text)
    }

    /// The horizontal hairlines the overlay drew, by their y.
    fn drawn(app: &MastikApp, ctx: &egui::Context) -> Vec<f32> {
        let view = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(view),
                ..Default::default()
            },
            |ui| {
                app.draw_text_baselines(ui.painter(), view, 1.0, egui::Vec2::ZERO);
            },
        );
        out.shapes
            .into_iter()
            .filter_map(|c| match c.shape {
                egui::Shape::LineSegment { points, .. } => Some(points[0].y),
                _ => None,
            })
            .collect()
    }

    /// One hairline is drawn per baseline of the layout (counted against
    /// `layout.baselines`, not a literal), and the switch turns them off.
    /// flip: draw `box_.min_y()` instead of the baseline → the distinct-count assertion fails.
    #[test]
    fn a_selected_text_node_draws_one_hairline_per_baseline() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let (mut app, text) = app_with_text(&ctx, "a\nb\nc");

        let want = app
            .session
            .preview_text_layout(text)
            .expect("the fixture is a text node")
            .baselines
            .len();
        assert!(
            want > 1,
            "the fixture has {want} baseline(s); a one-per-line claim needs more \
             than one line to be about anything"
        );

        let ys = drawn(&app, &ctx);
        assert_eq!(ys.len(), want, "one hairline per baseline, got {ys:?}");
        let mut distinct = ys.clone();
        distinct.sort_by(|a, b| a.partial_cmp(b).expect("finite"));
        distinct.dedup();
        assert_eq!(
            distinct.len(),
            want,
            "the hairlines are stacked on one y, so they are being drawn at the \
             box rather than at each baseline: {ys:?}"
        );

        app.snap_baselines = false;
        assert!(
            drawn(&app, &ctx).is_empty(),
            "the switch is off and the overlay drew anyway"
        );
    }

    /// `baseline_lines` skips a rotated node and a hidden one, and keeps a half-turn (still horizontal).
    #[test]
    fn a_rotated_or_hidden_text_node_offers_no_baselines_but_a_half_turn_does() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let (mut app, text) = app_with_text(&ctx, "a\nb");
        let view = app.session.camera.viewport(app.canvas_px).view;

        let upright = app.baseline_lines(&[], view).len();
        assert!(
            upright >= 2,
            "the fixture offers {upright} baselines; the exclusions below are only \
             about something if the unrotated case offers some"
        );

        let turn = |app: &mut MastikApp, radians: f64| {
            app.session
                .try_commit(Transaction(vec![Operation::SetTransform {
                    id: text,
                    transform: Affine::translate((400.0, 400.0)) * Affine::rotate(radians),
                }]))
                .expect("rotate it");
        };

        turn(&mut app, std::f64::consts::FRAC_PI_4);
        assert!(
            app.baseline_lines(&[], view).is_empty(),
            "a 45° text node offered snap targets; its baselines are slanted and \
             every y here is an axis-aligned coordinate"
        );

        turn(&mut app, std::f64::consts::PI);
        assert_eq!(
            app.baseline_lines(&[], view).len(),
            upright,
            "a half-turn's baselines are still horizontal and were refused anyway \
             — the predicate has become an is-it-unrotated test"
        );

        turn(&mut app, 0.0);
        app.session
            .try_commit(Transaction(vec![Operation::SetVisible {
                id: text,
                visible: false,
            }]))
            .expect("hide it");
        assert!(
            app.baseline_lines(&[], view).is_empty(),
            "a hidden text node offered snap targets"
        );
    }

    /// `baseline_lines` excludes everything being transformed, so a moving group
    /// does not snap to the baseline of the text inside it.
    /// flip: delete the `is_inside_any` clause → fails at the first assertion.
    #[test]
    fn a_moving_group_does_not_snap_to_the_baseline_of_the_text_inside_it() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let (mut app, text) = app_with_text(&ctx, "a\nb");
        let view = app.session.camera.viewport(app.canvas_px).view;

        let group = app.session.ids.mint();
        let root = app.session.doc.first_page();
        app.session
            .try_commit(Transaction(vec![
                Operation::CreateNode {
                    id: group,
                    parent: root,
                    index: 0,
                    kind: NodeKind::Group,
                    transform: None,
                    name: None,
                },
                Operation::Reparent {
                    id: text,
                    new_parent: group,
                    index: 0,
                },
            ]))
            .expect("wrap the text in a group");

        assert!(
            !app.baseline_lines(&[], view).is_empty(),
            "fixture: with nothing moving the text still offers baselines, or the \
             assertion below is about a function that has stopped working"
        );
        assert!(
            app.baseline_lines(&[text], view).is_empty(),
            "control: the direct exclusion was always right"
        );
        assert!(
            app.baseline_lines(&[group], view).is_empty(),
            "and a group carrying the text must not be offered its baselines — \
             the drag would be pulled back to where its own text used to be"
        );
        assert!(
            app.snapping(&[group]).baselines.is_empty(),
            "`snapping` hands the gesture the same answer"
        );
    }

    /// The switch empties the snap source, not only the overlay (`snapping`'s guard).
    #[test]
    fn the_switch_empties_the_snap_source_and_not_only_the_overlay() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let (mut app, _) = app_with_text(&ctx, "a\nb");

        assert!(
            !app.snapping(&[]).baselines.is_empty(),
            "the fixture: with the switch on, baselines reach `Snapping`"
        );
        app.snap_baselines = false;
        assert!(
            app.snapping(&[]).baselines.is_empty(),
            "the switch is off and baselines still reached the snap source, so a \
             drag goes on being pulled by lines that are no longer drawn"
        );
        assert!(
            !app.snapping(&[]).targets.is_empty(),
            "turning baselines off took the shape targets with it"
        );
    }

    /// The node being dragged does not offer its own baselines, or it would snap to
    /// itself (`snap::targets` excludes `moving` for the same reason).
    #[test]
    fn the_moving_node_is_excluded_from_its_own_baselines() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let (app, text) = app_with_text(&ctx, "a\nb");
        let view = app.session.camera.viewport(app.canvas_px).view;

        assert!(
            !app.baseline_lines(&[], view).is_empty(),
            "the fixture: it offers baselines when it is not the one moving"
        );
        assert!(
            app.baseline_lines(&[text], view).is_empty(),
            "the node being dragged offered its own baselines as targets, so it \
             snaps to itself"
        );
    }

    /// Nothing is drawn for a selection that is not text (`preview_text_layout`
    /// returns `None`).
    #[test]
    fn a_shape_selection_draws_no_baselines() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let (mut app, _) = app_with_text(&ctx, "a\nb");

        let rect = mastik_core::IdSource::new(900).mint();
        app.session
            .try_commit(Transaction(vec![Operation::CreateNode {
                id: rect,
                parent: app.session.doc.first_page(),
                index: 1,
                kind: NodeKind::Rect {
                    size: mastik_core::kurbo::Size::new(50.0, 50.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            }]))
            .expect("add a rect");
        app.session.selection.set_one(rect);
        assert!(
            drawn(&app, &ctx).is_empty(),
            "a rectangle has no baselines and the overlay found some"
        );
    }
}

/// Sliding type along its rail: the handle, a grab on it, and the offset a drag
/// writes. The bend itself is tested in `mastik_core::text`.
#[cfg(test)]
mod rail_drag_tests {
    use super::*;

    /// One text node on a closed 200-unit ring at the origin, so world and local coincide.
    fn app_on_a_ring(ctx: &egui::Context) -> (MastikApp, NodeId) {
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(3);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let text = ids.mint();
        let ring = mastik_core::geometry::local_path(&NodeKind::Ellipse {
            size: mastik_core::kurbo::Size::new(200.0, 200.0),
            arc: mastik_core::EllipseArc::default(),
        })
        .expect("an ellipse has an outline");
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id: text,
            parent: root,
            index: 0,
            kind: NodeKind::Text {
                content: "AROUND".into(),
                style: Box::new(mastik_core::TextStyle {
                    font_family: "Inter".into(),
                    font_size: 16.0,
                    ..Default::default()
                }),
                spans: Default::default(),
                para_spans: Default::default(),
                paragraph: Default::default(),
                block: Default::default(),
                sizing: mastik_core::TextSizing::Auto,
                on_path: Some(Box::new(ring)),
                on_path_flip: false,
                on_path_offset: 0.0,
            },
            transform: None,
            name: None,
        }]))
        .expect("build the fixture");
        app.session.adopt_document(doc, None);
        app.session.selection.set_one(text);
        (app, text)
    }

    fn context() -> egui::Context {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        ctx
    }

    fn area() -> egui::Rect {
        egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0))
    }

    /// The offset a drag to `world` would write.
    fn dragged_to(app: &MastikApp, id: NodeId, world: Point) -> f64 {
        match app.rail_offset_tx(id, world).0.as_slice() {
            [
                Operation::SetGeometry {
                    geometry: mastik_core::GeometryPatch::TextPathOffset(v),
                    ..
                },
            ] => *v,
            other => panic!("expected one offset patch, got {other:?}"),
        }
    }

    /// The handle is drawn where the type starts and moves with it (it reads the
    /// preview layout).
    #[test]
    fn the_handle_sits_where_the_type_starts() {
        let ctx = context();
        let (mut app, id) = app_on_a_ring(&ctx);

        let at_zero = app
            .rail_handle(area(), 1.0)
            .expect("a railed node has one")
            .1;
        let layout = app.session.resolved.text_layout(id).expect("a layout");
        let first = layout.runs[0].glyphs[0];
        let glyph = app.to_screen(
            Point::new(f64::from(first.x), f64::from(first.y)),
            area(),
            1.0,
        );
        assert!(
            at_zero.distance(glyph) < 1.0,
            "the handle is on the type it moves: {at_zero:?} against {glyph:?}"
        );

        app.session.commit(Transaction(vec![Operation::SetGeometry {
            id,
            geometry: mastik_core::GeometryPatch::TextPathOffset(0.25),
        }]));
        let moved = app.rail_handle(area(), 1.0).expect("still railed").1;
        assert!(
            moved.distance(at_zero) > 50.0,
            "a quarter of the way round a 200-unit ring is a long way: {moved:?} \
             against {at_zero:?}"
        );
    }

    /// A drag writes the offset that puts the start under the pointer; a press without
    /// moving, and a drag back to the origin from a committed 0.25, write back what they began with.
    #[test]
    fn a_drag_puts_the_start_under_the_pointer_and_returns_it() {
        let ctx = context();
        let (mut app, id) = app_on_a_ring(&ctx);

        let handle = app.rail_handle(area(), 1.0).expect("a handle").1;
        let still = app.to_world(handle, area(), 1.0);
        assert!(
            dragged_to(&app, id, still).abs() < 0.02,
            "a press that does not move must not move the text: {}",
            dragged_to(&app, id, still)
        );

        // kurbo starts an ellipse at its rightmost point and runs clockwise: the bottom is a quarter round.
        let quarter = dragged_to(&app, id, Point::new(100.0, 200.0));
        assert!(
            (quarter - 0.25).abs() < 0.02,
            "dragging to the ring's bottom puts the start a quarter round: {quarter}"
        );

        app.session.commit(Transaction(vec![Operation::SetGeometry {
            id,
            geometry: mastik_core::GeometryPatch::TextPathOffset(0.25),
        }]));
        let back = dragged_to(&app, id, Point::new(200.0, 100.0));
        assert!(
            back.abs() < 0.02,
            "dragging back to the rail's start returns to where it began: {back}"
        );
    }

    /// A drag on a centred railed node keeps its offset inside one lap (the SVG writer
    /// emits `startOffset`); centred is the fixture, since with `Start` the normalisation is unreachable.
    #[test]
    fn a_drag_on_a_centred_node_stays_inside_one_lap() {
        let ctx = context();
        let (mut app, id) = app_on_a_ring(&ctx);
        app.session
            .commit(Transaction(vec![Operation::SetParagraphStyle {
                id,
                paragraph: mastik_core::ParagraphStyle {
                    align: mastik_core::TextAlign::Center,
                    ..Default::default()
                },
                spans: None,
            }]));

        let at_seam = dragged_to(&app, id, Point::new(200.0, 100.0));
        assert!(
            (0.0..1.0).contains(&at_seam),
            "an offset on a loop stays inside one lap: {at_seam}"
        );
        assert!(
            at_seam > 0.5,
            "and it is the near side of the seam rather than a small positive: \
             {at_seam}"
        );
    }

    /// A grab has to land on the handle, which outranks the box handles at the
    /// press, so a generous radius would take over drags meant to move the layer.
    #[test]
    fn only_a_grab_on_the_handle_is_a_grab() {
        let ctx = context();
        let (app, id) = app_on_a_ring(&ctx);
        let handle = app.rail_handle(area(), 1.0).expect("a handle").1;

        assert_eq!(app.grab_rail_handle(handle, area(), 1.0), Some(id));
        assert_eq!(
            app.grab_rail_handle(handle + egui::vec2(HANDLE_PICK_PX * 3.0, 0.0), area(), 1.0),
            None,
            "three grab radii away is not a grab"
        );
    }

    /// An ordinary text node offers no handle at all (the control).
    #[test]
    fn a_node_with_no_rail_has_no_handle() {
        let ctx = context();
        let (mut app, id) = app_on_a_ring(&ctx);
        app.session.commit(Transaction(vec![Operation::SetGeometry {
            id,
            geometry: mastik_core::GeometryPatch::TextPath(None),
        }]));
        assert!(app.rail_handle(area(), 1.0).is_none());
    }

    /// The stroked path shapes `draw_text_rails` put on the painter.
    fn rails_drawn(app: &MastikApp, ctx: &egui::Context) -> usize {
        let view = area();
        let out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(view),
                ..Default::default()
            },
            |ui| {
                app.draw_text_rails(ui.painter(), view, 1.0, egui::Vec2::ZERO);
            },
        );
        out.shapes
            .into_iter()
            .filter(|c| matches!(c.shape, egui::Shape::Path(_)))
            .count()
    }

    /// The node being edited gets one rail, not two: `draw_text_rails` chains the
    /// live session's id onto the selection, which `begin_edit_text` has just set.
    /// flip: drop the `.filter(…)` from `live` → fails at the second assertion (2 against 1).
    #[test]
    fn the_edited_nodes_rail_is_drawn_once() {
        let ctx = context();
        let (mut app, id) = app_on_a_ring(&ctx);

        assert_eq!(rails_drawn(&app, &ctx), 1, "selected only: one rail");

        app.begin_edit_text(Some(id), None);
        assert!(
            app.session.selection.contains(id),
            "the fixture must reach the state: begin_edit_text selects the node it opens on"
        );
        assert_eq!(
            rails_drawn(&app, &ctx),
            1,
            "selected and being edited is still one rail, not two coats of the same stroke"
        );
    }
}

#[cfg(test)]
mod paste_placement_tests {
    //! Where a paste lands and whose child it is, via `paste_placement`, a `&self` function
    //! because the paste commands read the clipboard and cannot be driven headlessly.

    use super::*;
    use mastik_core::kurbo::Size;

    /// A 200×150 frame at world (100, 100) with one 40×40 rect inside it.
    fn app_with_a_frame(ctx: &egui::Context) -> (MastikApp, NodeId, NodeId) {
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(1);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let (frame, inside) = (ids.mint(), ids.mint());
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id: frame,
                parent: root,
                index: 0,
                kind: NodeKind::Artboard {
                    size: Size::new(200.0, 150.0),
                    corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: Some(Affine::translate((100.0, 100.0))),
                name: Some("Board".into()),
            },
            Operation::CreateNode {
                id: inside,
                parent: frame,
                index: 0,
                kind: NodeKind::Rect {
                    size: Size::new(40.0, 40.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            },
        ]))
        .expect("build the fixture");
        app.session.adopt_document(doc, None);
        app.canvas_px = (800, 600);
        (app, frame, inside)
    }

    /// A pointer beats the selection; without one the selected frame decides, and a shape
    /// inside a frame hands back that frame.
    #[test]
    fn a_paste_takes_the_pointer_then_the_selected_frames_centre_then_the_view() {
        let ctx = crate::theme::test_context();
        let (mut app, frame, inside) = app_with_a_frame(&ctx);
        let frame_centre = Point::new(200.0, 175.0);

        app.session.selection.set(vec![frame]);
        let (centre, _, _) = app.paste_placement(Some(Point::new(7.0, 9.0)));
        assert_eq!(
            centre,
            Point::new(7.0, 9.0),
            "a paste aimed at a place goes to that place"
        );

        let (centre, parent, _) = app.paste_placement(None);
        assert_eq!(centre, frame_centre, "the selected frame's centre");
        assert_eq!(parent, frame, "and the paste is its child");

        app.session.selection.set(vec![inside]);
        let (centre, parent, _) = app.paste_placement(None);
        assert_eq!(
            centre, frame_centre,
            "a shape selected inside a frame takes THAT FRAME's centre — \
             paste_frame walks up to the enclosing artboard (§15 D221)"
        );
        assert_eq!(parent, frame, "and the frame is still the parent");

        app.session.selection.clear();
        let (centre, _, _) = app.paste_placement(None);
        assert_eq!(
            centre,
            app.viewport_centre(),
            "a paste with no pointer and no frame lands in the middle of the view"
        );
    }

    /// A rotated frame takes a layer drawn inside its true rectangle, and a
    /// corner of its axis-aligned bounds outside that rectangle is open canvas.
    ///
    /// flip: `target_artboard` testing `world_bounds` → fails at "the corner
    /// outside the rectangle".
    #[test]
    fn creation_in_a_rotated_frames_corner_lands_on_the_page() {
        let ctx = crate::theme::test_context();
        let (mut app, frame, _) = app_with_a_frame(&ctx);
        let turned = Affine::translate((200.0, 175.0))
            * Affine::rotate(std::f64::consts::FRAC_PI_4)
            * Affine::translate((-100.0, -75.0));
        assert!(app.commit_edit(Transaction(vec![Operation::SetTransform {
            id: frame,
            transform: turned,
        }])));
        let bounds = app.session.resolved.world_bounds(frame).expect("bounds");
        let corner = Point::new(bounds.x0 + 2.0, bounds.y0 + 2.0);
        assert!(
            bounds.contains(corner),
            "the fixture's corner is in the bounds"
        );
        assert_eq!(
            app.draw_target(Point::new(200.0, 175.0)).0,
            frame,
            "the frame's centre is inside it"
        );
        assert_eq!(
            app.draw_target(corner).0,
            app.session.page,
            "the corner outside the rectangle"
        );
    }
}

#[cfg(test)]
mod locked_picture_tests {
    //! A locked picture refuses crop (`edited_image`) and replacement (`image_drop_target`),
    //! guarded separately: the layers panel can bypass `begin_image_edit`.

    use super::*;
    use mastik_core::kurbo::Size;
    use mastik_core::{Fill, image_brush};

    /// A 100×100 rect carrying one picture fill, selected, not yet locked.
    pub(super) fn app_with_a_picture(ctx: &egui::Context) -> (MastikApp, NodeId) {
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(1);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let rect = ids.mint();
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id: rect,
                parent: root,
                index: 0,
                kind: NodeKind::Rect {
                    size: Size::new(100.0, 100.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            },
            Operation::SetFills {
                id: rect,
                fills: mastik_core::keyed_by_position([Fill {
                    brush: image_brush(mastik_core::ImageId("a-photo".into())).into(),
                    visible: true,
                }]),
            },
        ]))
        .expect("build the fixture");
        app.session.adopt_document(doc, None);
        app.session.selection.set_one(rect);
        (app, rect)
    }

    /// A locked picture is neither croppable nor replaceable; unlocked, both doors
    /// answer `Some` (the control).
    /// flip: remove either guard → fails at its own assertion (crop or drop), the other stays green.
    #[test]
    fn a_locked_picture_is_neither_croppable_nor_replaceable() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});

        let (mut app, rect) = app_with_a_picture(&ctx);
        app.tool = Tool::ImageEdit;

        assert_eq!(
            app.edited_image(),
            Some((rect, 0)),
            "control: an unlocked picture is croppable"
        );
        assert_eq!(
            app.image_drop_target(Some(Point::new(50.0, 50.0))),
            Some((rect, 0)),
            "control: and its fill is a drop target"
        );
        assert_eq!(
            app.image_drop_target(None),
            Some((rect, 0)),
            "control: the paste arm too, which is addressed by the selection alone"
        );

        app.session.commit(Transaction(vec![Operation::SetLocked {
            id: rect,
            locked: true,
        }]));
        assert!(
            mastik_core::is_effectively_locked(&app.session.doc, rect),
            "fixture: the lock is on"
        );
        assert_eq!(
            app.session.selection.ids(),
            [rect],
            "fixture: and the selection survived it, which is what makes this reachable"
        );

        assert_eq!(
            app.edited_image(),
            None,
            "a locked picture is not croppable — §5.5a: a crop is a resize"
        );
        assert_eq!(
            app.image_drop_target(Some(Point::new(50.0, 50.0))),
            None,
            "and a drop may not replace it"
        );
        assert_eq!(
            app.image_drop_target(None),
            None,
            "nor the paste chord, which is the same funnel by a different arm"
        );
    }
}

#[cfg(test)]
mod duotone_slot_tests {
    //! The image card's duotone ends are colours of the picture's own fill.

    use super::locked_picture_tests::app_with_a_picture;
    use super::*;
    use crate::panels::PaintSlot;
    use mastik_core::{Brush, DuotoneEnd, peniko::Color};

    /// A duotone end writes the image fill's adjustment, opaque, and reads back
    /// from it; the other end and the picture are left as they were.
    /// flip: route `slot_transaction`'s `Duotone` arm through `DuotoneEnd::Dark`
    /// → fails at "the light end took the colour".
    #[test]
    fn a_duotone_end_is_the_image_fills_own_colour() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let (mut app, rect) = app_with_a_picture(&ctx);
        app.tool = Tool::ImageEdit;
        assert_eq!(
            app.edited_image(),
            Some((rect, 0)),
            "fixture: editing the picture"
        );

        let slot = PaintSlot::Duotone(0, DuotoneEnd::Light);
        let red = Color::from_rgb8(200, 10, 10);
        app.write_slot(rect, slot, Brush::Solid(red.with_alpha(0.5)));

        let fill = app.slot_brush(rect, PaintSlot::Fill(0)).expect("the fill");
        let img = crate::panels::paint::image_of(&fill).expect("still a picture");
        assert_eq!(
            img.adjust.duotone_light, red,
            "the light end took the colour"
        );
        assert_eq!(
            img.adjust.duotone_dark,
            mastik_core::DUOTONE_DARK,
            "the dark end is untouched"
        );
        assert_eq!(img.id.0, "a-photo", "the picture is the same picture");
        assert_eq!(app.slot_brush(rect, slot), Some(Brush::Solid(red)));
        assert!(
            app.slot_brush(rect, PaintSlot::Duotone(1, DuotoneEnd::Dark))
                .is_none(),
            "a fill that is not there has no duotone"
        );
    }
}

#[cfg(test)]
mod locked_path_verb_tests {
    //! A locked path refuses `reverse_subpaths` on both its doors: `edited_path`
    //! (the node tool's path) and the `or_else` fallback for a single selected `Path`.

    use super::*;

    /// A three-anchor open path, selected, not yet locked.
    fn app_with_a_path(ctx: &egui::Context) -> (MastikApp, NodeId) {
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(7);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let id = ids.mint();
        let mut p = mastik_core::kurbo::BezPath::new();
        p.move_to((0.0, 0.0));
        p.line_to((40.0, 0.0));
        p.line_to((40.0, 30.0));
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id,
            parent: root,
            index: 0,
            kind: NodeKind::Path {
                path: p,
                corner_radii: Vec::new(),
                corner_smoothing: 0.0,
                mirror: mastik_core::symmetry::PathMirror::NONE,
            },
            transform: None,
            name: None,
        }]))
        .expect("build the fixture");
        app.session.adopt_document(doc, None);
        app.session.selection.set_one(id);
        (app, id)
    }

    fn stored(app: &MastikApp, id: NodeId) -> String {
        let NodeKind::Path { path, .. } = app.session.doc.get(id).expect("a live node").kind()
        else {
            panic!("a Path");
        };
        path.to_svg()
    }

    /// `Shift+D` on a locked, merely selected path changes nothing and spends no
    /// undo step; the `Select` tool is the fixture because `Node` reaches the first door.
    /// flip: remove the lock check from the `or_else` arm → fails at "a locked path is not reversed".
    #[test]
    fn a_locked_path_is_not_reversed_by_the_selection_door() {
        let ctx = crate::theme::test_context();

        let (mut app, id) = app_with_a_path(&ctx);
        app.tool = Tool::Select;
        let before = stored(&app, id);
        app.reverse_subpaths();
        assert_ne!(
            stored(&app, id),
            before,
            "control: the verb reverses an unlocked selected path"
        );

        let (mut app, id) = app_with_a_path(&ctx);
        app.tool = Tool::Select;
        app.session
            .try_commit(Transaction(vec![Operation::SetLocked { id, locked: true }]))
            .expect("locking commits");
        assert_eq!(
            app.edited_path(),
            None,
            "fixture: the first door already refuses, so this is only about the second"
        );
        let before = stored(&app, id);
        let depth = app.session.history.undo_depth();
        app.reverse_subpaths();
        assert_eq!(stored(&app, id), before, "a locked path is not reversed");
        assert_eq!(
            app.session.history.undo_depth(),
            depth,
            "and no undo step is spent on it"
        );
    }

    /// Reversing a one-run path swaps each stroke's ends with it, in the same undo
    /// step, so an arrow still points the way it did.
    /// flip: `reverse_subpaths` without its stroke swap → fails at "the ends swap".
    #[test]
    fn reversing_a_path_swaps_its_strokes_ends() {
        use mastik_core::Marker;
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_a_path(&ctx);
        app.tool = Tool::Select;
        app.session
            .try_commit(Transaction(vec![Operation::SetStrokes {
                id,
                strokes: mastik_core::keyed_by_position([mastik_core::Stroke {
                    end: Marker::Arrow,
                    ..Default::default()
                }]),
            }]))
            .expect("an arrow");
        let depth = app.session.history.undo_depth();
        app.reverse_subpaths();
        let s = &app.session.doc.get(id).unwrap().paint().strokes[0];
        assert_eq!(
            (s.start, s.end),
            (Marker::Arrow, Marker::None),
            "the ends swap"
        );
        assert_eq!(app.session.history.undo_depth(), depth + 1, "in one step");
    }

    /// Reversing a one-run path mirrors a width profile with it, even with
    /// bare ends: a taper at the start is still at the same end of the line.
    /// flip: `reverse_subpaths` without `WidthProfile::reversed` → fails at
    /// "the taper stays put".
    #[test]
    fn reversing_a_path_mirrors_its_width_profile() {
        use mastik_core::profile::Preset;
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_a_path(&ctx);
        app.tool = Tool::Select;
        app.session
            .try_commit(Transaction(vec![Operation::SetStrokes {
                id,
                strokes: mastik_core::keyed_by_position([mastik_core::Stroke {
                    profile: Some(Preset::TaperStart.profile()),
                    ..Default::default()
                }]),
            }]))
            .expect("a taper");
        app.reverse_subpaths();
        let s = &app.session.doc.get(id).unwrap().paint().strokes[0];
        assert_eq!(
            s.profile.as_ref().and_then(|p| p.preset()),
            Some(Preset::TaperEnd),
            "the taper stays put"
        );
    }
}

#[cfg(test)]
mod empty_text_session_tests {
    //! Which text nodes an empty close removes: only a node the session created,
    //! not any node whose original content was already empty.

    use super::*;

    fn text_kind() -> NodeKind {
        let parts = mastik_core::TextParts::default();
        NodeKind::Text {
            content: "hello".into(),
            style: Box::new(parts.style.clone()),
            spans: parts.spans.clone(),
            para_spans: parts.para_spans.clone(),
            paragraph: parts.paragraph.clone(),
            block: parts.block,
            sizing: parts.sizing,
            on_path: None,
            on_path_flip: false,
            on_path_offset: 0.0,
        }
    }

    fn app_with_a_text(ctx: &egui::Context) -> (MastikApp, NodeId) {
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(0x7E);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let id = ids.mint();
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id,
            parent: root,
            index: 0,
            kind: text_kind(),
            transform: None,
            name: None,
        }]))
        .expect("build the fixture");
        app.session.adopt_document(doc, None);
        app.session.selection.set_one(id);
        (app, id)
    }

    fn content_of(app: &MastikApp, id: NodeId) -> Option<String> {
        let NodeKind::Text { content, .. } = app.session.doc.get(id)?.kind() else {
            return None;
        };
        Some(content.clone())
    }

    /// A layer emptied in an earlier session survives an open-and-close with nothing
    /// typed; a node created by the session and left empty is still removed (the control).
    /// flip: `session.created` back to `session.original.0.is_empty()` → fails at "the layer survives a second session that typed nothing".
    #[test]
    fn a_layer_emptied_in_an_earlier_session_is_not_deleted_by_opening_it() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_a_text(&ctx);

        app.begin_edit_text(Some(id), None);
        {
            let s = app.text.as_mut().expect("a session");
            s.editor.select_all();
            s.editor.backspace();
        }
        app.finish_text_edit();
        assert_eq!(
            content_of(&app, id).as_deref(),
            Some(""),
            "session 1: emptying a layer leaves it in the document"
        );
        let depth = app.session.history.undo_depth();
        assert!(depth >= 1, "session 1: and it is an edit, not a no-op");

        app.begin_edit_text(Some(id), None);
        app.finish_text_edit();
        assert_eq!(
            content_of(&app, id).as_deref(),
            Some(""),
            "the layer survives a second session that typed nothing"
        );
        assert_eq!(
            app.session.history.undo_depth(),
            depth,
            "and no undo step is spent"
        );

        let mut app = MastikApp::headless(&ctx);
        let mut ids = mastik_core::IdSource::new(0x7F);
        let root = ids.mint();
        app.session.adopt_document(Document::new(root), None);
        app.session.ids = ids;
        app.tool = Tool::Text;
        app.begin_text(Point::new(10.0, 10.0));
        let made = app.text.as_ref().expect("a session on a new node").id;
        assert!(
            app.text.as_ref().is_some_and(|s| s.created),
            "control fixture: the Text tool's click creates the node it opens"
        );
        app.finish_text_edit();
        assert!(
            app.session.doc.get(made).is_none(),
            "control: a node created and left empty is still removed"
        );
    }

    /// The Text tool's click starts a layer in the Settings default font, and in
    /// Inter once that font is known to be missing.
    /// flip: `begin_text` back on `FontService::default_text_parts` → fails at "in
    /// the default font".
    #[test]
    fn a_new_text_layer_starts_in_the_default_font() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let mut ids = mastik_core::IdSource::new(0x7E);
        let root = ids.mint();
        app.session.adopt_document(Document::new(root), None);
        app.session.ids = ids;
        app.prefs.default_font = "Gone Sans".into();
        app.tool = Tool::Text;
        let family_of = |app: &MastikApp, id| match app.session.doc.get(id).map(|n| n.kind()) {
            Some(NodeKind::Text { style, .. }) => style.font_family.clone(),
            _ => panic!("not a text node"),
        };

        app.begin_text(Point::new(10.0, 10.0));
        let made = app.text.as_ref().expect("a session on a new node").id;
        // Pending: the inert service's sources have not landed.
        assert_eq!(family_of(&app, made), "Gone Sans", "in the default font");
        app.finish_text_edit();

        app.fonts.settle_for_test();
        app.begin_text(Point::new(40.0, 40.0));
        let made = app.text.as_ref().expect("a session on a new node").id;
        assert_eq!(
            family_of(&app, made),
            "Inter",
            "a default font nothing lists falls back to Inter"
        );
    }
}

#[cfg(test)]
mod boolean_outline_tests {
    //! The hover and key-layer ring over a boolean traces its silhouette on the
    //! page, not every operand's outline.

    use super::*;

    /// A boolean of two 100×100 rects, the second offset by `offset`. `Subtract` at `(50, 50)`
    /// gives an L, whose silhouette bends inside its bounding box.
    fn app_with_boolean(
        ctx: &egui::Context,
        op: mastik_core::BoolOp,
        offset: (f64, f64),
    ) -> (MastikApp, NodeId, NodeId) {
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(0xB0);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let b = ids.mint();
        let (a1, a2) = (ids.mint(), ids.mint());
        let rect = || NodeKind::Rect {
            size: mastik_core::kurbo::Size::new(100.0, 100.0),
            corner_radii: Default::default(),
            corner_smoothing: 0.0,
        };
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id: b,
                parent: root,
                index: 0,
                kind: NodeKind::Boolean { op },
                transform: None,
                name: None,
            },
            Operation::CreateNode {
                id: a1,
                parent: b,
                index: 0,
                kind: rect(),
                transform: None,
                name: None,
            },
            Operation::CreateNode {
                id: a2,
                parent: b,
                index: 1,
                kind: rect(),
                transform: Some(Affine::translate(offset)),
                name: None,
            },
        ]))
        .expect("build the fixture");
        app.session.adopt_document(doc, None);
        app.canvas_px = (800, 600);
        (app, b, a1)
    }

    /// Every point `stroke_outlines` painted for `id`, in screen space, with its
    /// bounding box and how many shapes it took to draw it.
    fn traced(
        app: &MastikApp,
        ctx: &egui::Context,
        id: NodeId,
    ) -> (egui::Rect, usize, Vec<egui::Pos2>) {
        let view = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(view),
                ..Default::default()
            },
            |ui| {
                let stroke = egui::Stroke::new(3.0, egui::Color32::RED);
                app.stroke_outlines(
                    ui.painter(),
                    id,
                    view,
                    1.0,
                    stroke,
                    app.outline_view(stroke),
                );
            },
        );
        let mut bbox = egui::Rect::NOTHING;
        let mut n = 0;
        let mut pts = Vec::new();
        for c in out.shapes {
            let egui::Shape::Path(p) = c.shape else {
                continue;
            };
            n += 1;
            for pt in p.points {
                bbox.extend_with(pt);
                pts.push(pt);
            }
        }
        (bbox, n, pts)
    }

    /// A boolean is traced by its silhouette, not its operands or its box: the box catches
    /// operand outlines, the shape count operands left underneath, the bend a `match` arm
    /// tracing the selection quad.
    #[test]
    fn a_booleans_outline_is_its_own_silhouette_and_not_its_operands() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let (app, b, a1) = app_with_boolean(&ctx, mastik_core::BoolOp::Subtract, (50.0, 50.0));

        let view = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let path = app
            .session
            .resolved
            .boolean_path(b)
            .expect("the fixture's boolean resolves to a shape")
            .clone();
        let want = mastik_core::kurbo::Shape::bounding_box(&path);
        // The fixture: an L whose box is the first rect's, bitten out at (50, 50).
        assert!(
            (want.x0).abs() < 1e-6
                && (want.y0).abs() < 1e-6
                && (want.x1 - 100.0).abs() < 1e-6
                && (want.y1 - 100.0).abs() < 1e-6,
            "the subtract keeps the first rect's box: {want:?}"
        );
        let corner = |x, y| app.to_screen(Point::new(x, y), view, 1.0);
        let (lo, hi) = (corner(want.x0, want.y0), corner(want.x1, want.y1));
        let bend = corner(50.0, 50.0);

        let (got, shapes, pts) = traced(&app, &ctx, b);
        assert!(
            (got.min.x - lo.x).abs() < 0.5
                && (got.min.y - lo.y).abs() < 0.5
                && (got.max.x - hi.x).abs() < 0.5
                && (got.max.y - hi.y).abs() < 0.5,
            "traced {got:?}, the silhouette is {lo:?}–{hi:?}"
        );
        assert_eq!(shapes, 1, "one outline, not one per operand");
        assert!(
            pts.iter()
                .any(|p| (p.x - bend.x).abs() < 0.5 && (p.y - bend.y).abs() < 0.5),
            "the ring bends where the shape bends — a quad has no point at \
             {bend:?}, and traced {pts:?}"
        );

        let rb =
            mastik_core::local_box(&app.session.doc, &app.session.resolved, a1).expect("a box");
        let (rlo, rhi) = (corner(rb.x0, rb.y0), corner(rb.x1, rb.y1));
        let (rgot, rshapes, _) = traced(&app, &ctx, a1);
        assert!(
            (rgot.min.x - rlo.x).abs() < 0.5 && (rgot.max.x - rhi.x).abs() < 0.5,
            "the control is exact: traced {rgot:?}, wanted {rlo:?}–{rhi:?}"
        );
        assert_eq!(rshapes, 1);
    }

    /// A boolean with no derived outline is traced by its box, as text is, not by its operands.
    #[test]
    fn a_boolean_with_no_result_is_traced_by_its_box_and_not_by_its_operands() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let (app, b, _) = app_with_boolean(&ctx, mastik_core::BoolOp::Intersect, (500.0, 0.0));
        assert!(
            app.session
                .resolved
                .boolean_path(b)
                .is_none_or(|p| p.is_empty()),
            "two disjoint rects intersect to nothing"
        );

        let (_, shapes, pts) = traced(&app, &ctx, b);
        assert_eq!(
            shapes, 1,
            "one mark for the container, not one per operand: {pts:?}"
        );
        assert_eq!(pts.len(), 4, "and it is the box: {pts:?}");
    }
}

#[cfg(test)]
mod outline_reject_tests {
    //! What the hover ring traces of a group, and refuses to: what is off screen and
    //! what is switched off.
    //! Asserts shape counts rather than timings.

    use super::*;

    /// A group of `n` 100×100 rects in a row, translated by `at`; `hidden` indexes children switched off.
    fn app_with_row(
        ctx: &egui::Context,
        n: usize,
        at: (f64, f64),
        hidden: &[usize],
    ) -> (MastikApp, NodeId) {
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(0xC0);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let group = ids.mint();
        let mut ops = vec![Operation::CreateNode {
            id: group,
            parent: root,
            index: 0,
            kind: NodeKind::Group,
            transform: Some(Affine::translate(at)),
            name: None,
        }];
        for i in 0..n {
            let child = ids.mint();
            ops.push(Operation::CreateNode {
                id: child,
                parent: group,
                index: i,
                kind: NodeKind::Rect {
                    size: mastik_core::kurbo::Size::new(100.0, 100.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: Some(Affine::translate((i as f64 * 200.0, 0.0))),
                name: None,
            });
            if hidden.contains(&i) {
                ops.push(Operation::SetVisible {
                    id: child,
                    visible: false,
                });
            }
        }
        doc.apply(&Transaction(ops)).expect("build the fixture");
        app.session.adopt_document(doc, None);
        app.canvas_px = (800, 600);
        (app, group)
    }

    /// Every path shape `stroke_outlines` paints for `id`, and their bounding box.
    fn traced(app: &MastikApp, ctx: &egui::Context, id: NodeId) -> (usize, egui::Rect) {
        let view = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(view),
                ..Default::default()
            },
            |ui| {
                let stroke = egui::Stroke::new(3.0, egui::Color32::RED);
                app.stroke_outlines(
                    ui.painter(),
                    id,
                    view,
                    1.0,
                    stroke,
                    app.outline_view(stroke),
                );
            },
        );
        let mut bbox = egui::Rect::NOTHING;
        let mut n = 0;
        for c in out.shapes {
            if let egui::Shape::Path(p) = c.shape {
                n += 1;
                for pt in p.points {
                    bbox.extend_with(pt);
                }
            }
        }
        (n, bbox)
    }

    /// A group is one ring, its box round its children, and an off-screen group none.
    /// The `outline_view` padding (a box ending at the view edge) is not covered here.
    /// flip: `stroke_outlines` without its `NodeKind::Group` box arm → fails at "one ring".
    #[test]
    fn a_group_off_screen_is_not_traced_and_one_on_screen_still_is() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});

        let (app, group) = app_with_row(&ctx, 3, (0.0, 0.0), &[]);
        let (on_screen, bbox) = traced(&app, &ctx, group);
        assert_eq!(
            on_screen, 1,
            "one ring: the group's box, not a mark per rect"
        );
        assert!(
            bbox.min.x < 10.0 && bbox.max.x > 490.0,
            "round all three rects, where they were put: {bbox:?}"
        );

        let (app, group) = app_with_row(&ctx, 3, (1e6, 1e6), &[]);
        let (off_screen, _) = traced(&app, &ctx, group);
        assert_eq!(
            off_screen, 0,
            "a group a million units away paints no ring and pays for no path"
        );
    }

    /// A hidden child is not traced on its own but stays inside its group's ring, as
    /// in the selection's box; a hidden group, via `display_node`, is no ring.
    #[test]
    fn a_hidden_child_is_not_traced() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});

        let (app, group) = app_with_row(&ctx, 2, (0.0, 0.0), &[1]);
        let child = app.session.doc.get(group).expect("the group").children()[1];
        assert_eq!(traced(&app, &ctx, child).0, 0, "a hidden child is no ring");
        let (n, bbox) = traced(&app, &ctx, group);
        assert_eq!(n, 1, "the group is one ring");
        assert!(
            bbox.max.x > 290.0,
            "round the hidden child too, as the selection box is: {bbox:?}"
        );

        let (mut app, group) = app_with_row(&ctx, 2, (0.0, 0.0), &[]);
        app.session
            .doc
            .apply(&Transaction(vec![Operation::SetVisible {
                id: group,
                visible: false,
            }]))
            .expect("hide the group");
        assert_eq!(traced(&app, &ctx, group).0, 0, "a hidden group is no ring");
    }
}

#[cfg(test)]
mod rotated_click_away_tests {
    //! A click ending a text session on a rotated node: `text_mode_input` tests the node's
    //! own local rectangle, as the I-beam does, not its upright world bounds.

    use super::*;
    use crate::app::MastikApp;

    /// A `"Hello world"` text node under the root, rotated by `deg` about its own
    /// origin, with a live session open on it.
    fn app_with_rotated_text(ctx: &egui::Context, deg: f64) -> (MastikApp, NodeId) {
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(23);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let id = ids.mint();
        let parts = crate::fonts::FontService::default_text_parts();
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id,
            parent: root,
            index: 0,
            kind: NodeKind::Text {
                content: "Hello world".into(),
                style: Box::new(parts.style),
                spans: parts.spans,
                para_spans: parts.para_spans,
                paragraph: parts.paragraph,
                block: parts.block,
                sizing: parts.sizing,
                on_path: None,
                on_path_flip: false,
                on_path_offset: 0.0,
            },
            transform: Some(Affine::rotate(deg.to_radians())),
            name: None,
        }]))
        .expect("the fixture's text node");
        app.session.adopt_document(doc, None);
        app.session.selection.set_one(id);
        app.begin_edit_text(Some(id), None);
        assert!(app.text.is_some(), "the fixture: a session is live");
        (app, id)
    }

    /// The screen rect and scale every sweep below reads through.
    const RECT: egui::Rect = egui::Rect {
        min: egui::Pos2::ZERO,
        max: egui::Pos2::new(800.0, 600.0),
    };
    const PPP: f32 = 1.0;

    /// The `preview_world_bounds` box and `over_edited_text` disagree under rotation and
    /// agree upright (the control against a predicate that is never true).
    #[test]
    fn the_world_box_and_the_local_box_disagree_only_when_the_node_is_rotated() {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});

        let count = |deg: f64| {
            let (app, id) = app_with_rotated_text(&ctx, deg);
            let aabb = app
                .session
                .preview_world_bounds(id)
                .expect("the node has a world box");
            let (mut disagree, mut inside_only, mut ibeam_only) = (0, 0, 0);
            for i in 0..120 {
                for j in 0..120 {
                    let w = Point::new(
                        aabb.x0 + aabb.width() * f64::from(i) / 119.0,
                        aabb.y0 + aabb.height() * f64::from(j) / 119.0,
                    );
                    let p = app.to_screen(w, RECT, PPP);
                    let old = aabb.contains(app.to_world(p, RECT, PPP));
                    let now = app.over_edited_text(p, RECT, PPP);
                    if old != now {
                        disagree += 1;
                        if old {
                            inside_only += 1;
                        } else {
                            ibeam_only += 1;
                        }
                    }
                }
            }
            (disagree, inside_only, ibeam_only)
        };

        let (upright, _, _) = count(0.0);
        assert_eq!(
            upright, 0,
            "upright, the two boxes are the same box and nothing may disagree"
        );

        let (rotated, click_only, ibeam_only) = count(45.0);
        assert!(
            rotated > 1000,
            "at 45° the world box strictly contains the local one, so a large \
             minority of the sweep must disagree: {rotated} of 14400"
        );
        assert_eq!(
            ibeam_only, 0,
            "and every disagreement is the same way round — the click said inside \
             where the cursor said outside, never the reverse"
        );
        assert_eq!(click_only, rotated, "which is the same statement, counted");
    }

    /// A click in the corner between the two boxes ends the session, driven through
    /// `canvas_ui`; a click in the middle of the letters is the control.
    #[test]
    fn a_click_between_the_two_boxes_ends_the_session() {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});

        let (mut app, id) = app_with_rotated_text(&ctx, 45.0);
        frame(&ctx, &mut app, Vec::new());
        let rect = app.canvas_rect;
        assert!(rect.width() > 1.0, "the fixture: the canvas was laid out");

        let aabb = app
            .session
            .preview_world_bounds(id)
            .expect("the node has a world box");
        app.session.camera.center = aabb.center();

        let corner = Point::new(
            aabb.x0 + aabb.width() * 0.02,
            aabb.y0 + aabb.height() * 0.02,
        );
        assert!(aabb.contains(corner), "the fixture: inside the upright box");
        let at = app.to_screen(corner, rect, PPP);
        assert!(
            rect.contains(at),
            "the fixture: and the point is on the canvas, or no click is delivered \
             at all and the control below cannot say so"
        );
        assert!(
            !app.over_edited_text(at, rect, PPP),
            "the fixture: and outside the letters, so the pointer is not an I-beam"
        );

        let middle = app.to_screen(aabb.center(), rect, PPP);
        click(&ctx, &mut app, middle);
        assert!(
            app.text.is_some(),
            "the control: a click inside the letters keeps the session"
        );

        click(&ctx, &mut app, at);
        assert!(
            app.text.is_none(),
            "a click outside the letters ends the session"
        );
    }

    /// One frame of the whole canvas, with `events` delivered to it.
    fn frame(ctx: &egui::Context, app: &mut MastikApp, events: Vec<egui::Event>) {
        let _ = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(RECT),
                events,
                ..Default::default()
            },
            |ui| {
                app.canvas_ui(ui);
            },
        );
    }

    /// Press and release the primary button at `at`, across the separate frames egui needs.
    fn click(ctx: &egui::Context, app: &mut MastikApp, at: egui::Pos2) {
        let button = |pressed: bool| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        frame(ctx, app, vec![egui::Event::PointerMoved(at)]);
        frame(ctx, app, vec![button(true)]);
        frame(ctx, app, vec![button(false)]);
        frame(ctx, app, Vec::new());
    }
}

#[cfg(test)]
mod tool_switch_drops_the_drag_tests {
    //! Changing tool mid-drag abandons the gesture.

    use super::*;
    use crate::app::MastikApp;
    use crate::canvas::headless_app_tests::app_with_two_rects;

    /// A live crop-resize with a gesture preview behind it, built by hand to keep crop mechanics out.
    fn mid_crop_drag(ctx: &egui::Context) -> (MastikApp, NodeId) {
        let (mut app, a, _b) = app_with_two_rects(ctx);
        let frame = KRect::new(0.0, 0.0, 100.0, 100.0);
        app.drag = Drag::CropResize {
            id: a,
            fill: 0,
            handle: Handle::BottomRight,
            frame,
            start: frame,
            limit: frame,
            grab_world: Point::new(100.0, 100.0),
        };
        app.session
            .set_preview(&Transaction(vec![Operation::SetTransform {
                id: a,
                transform: Affine::translate((5.0, 0.0)),
            }]));
        (app, a)
    }

    /// A tool switch mid-drag leaves neither a live `Drag`, its preview, nor an Alt-clone.
    /// The Escape ladder's ordering (`cancel_gesture` before `choose_tool`) is asserted nowhere.
    #[test]
    fn changing_tool_mid_drag_drops_the_drag_and_its_preview() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);

        let (mut app, _a) = mid_crop_drag(&ctx);
        assert!(
            !app.drag.is_none() && app.session.has_gesture_preview(),
            "the fixture is a drag in flight with a preview up, or this test is \
             about nothing"
        );

        app.choose_tool(Tool::Select);
        assert!(
            app.drag.is_none(),
            "a tool switch must not leave a drag armed — the release then arrives \
             for a gesture the user has left"
        );
        assert!(
            !app.session.has_gesture_preview(),
            "and it must not leave the last frame's preview on the canvas, under \
             chrome that has already come back"
        );
        assert!(
            app.alt_clone.is_none(),
            "nor the copy an Alt-drag was carrying: finish_drag clears that on its \
             no-pointer arm and at the end of Drag::Move, and a Drag::None with a \
             pointer position reaches neither, so a stale one is what the next \
             Alt-drag silently inserts"
        );
    }
}

#[cfg(test)]
mod autopan_ownership_tests {
    //! A gesture's auto-scroll (`autopan_total`, which `cancel_gesture` subtracts) is
    //! cleared at both ends of a drag under every tool.

    use super::*;
    use crate::app::MastikApp;
    use crate::canvas::headless_app_tests::app_with_two_rects;

    const AREA: egui::Rect = egui::Rect {
        min: egui::Pos2::ZERO,
        max: egui::Pos2::new(800.0, 600.0),
    };
    /// A leftover no rounding can produce.
    const LEFTOVER: Vec2 = Vec2::new(300.0, 0.0);

    fn button(pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        }
    }

    /// One frame through `normal_mode_input`, on a response over the whole area.
    fn frame(ctx: &egui::Context, app: &mut MastikApp, events: Vec<egui::Event>) {
        let input = egui::RawInput {
            screen_rect: Some(AREA),
            events,
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| {
            let resp = ui.interact(
                AREA,
                egui::Id::unique("autopan-ownership-probe"),
                egui::Sense::click_and_drag(),
            );
            app.normal_mode_input(ui, &resp, AREA, 1.0);
        });
    }

    /// Every tool clears `autopan_total` when a drag starts and again when it ends;
    /// `Select` and `Rect` are the controls. Both edges are asserted so a press-only fix fails.
    #[test]
    fn every_tool_clears_the_autopan_total_at_both_ends_of_a_drag() {
        let ctx = crate::theme::test_context();
        for tool in [
            Tool::Select,
            Tool::Rect,
            Tool::Node,
            Tool::Pen,
            Tool::ImageEdit,
        ] {
            let (mut app, _, _) = app_with_two_rects(&ctx);
            app.canvas_px = (800, 600);
            app.tool = tool;

            let middle = egui::pos2(400.0, 300.0);
            let over = egui::pos2(460.0, 300.0);
            // egui assigns a press to a widget only after a warm-up frame.
            frame(&ctx, &mut app, vec![egui::Event::PointerMoved(middle)]);
            frame(
                &ctx,
                &mut app,
                vec![egui::Event::PointerMoved(middle), button(middle, true)],
            );

            app.autopan_total = LEFTOVER;
            frame(&ctx, &mut app, vec![egui::Event::PointerMoved(over)]);
            assert_eq!(
                app.autopan_total,
                Vec2::ZERO,
                "{tool:?} clears on the press"
            );

            app.autopan_total = LEFTOVER;
            frame(&ctx, &mut app, vec![button(over, false)]);
            assert_eq!(
                app.autopan_total,
                Vec2::ZERO,
                "{tool:?} clears on the release — the half the reported failure is \
                 about, since nothing presses on the canvas between the drag that \
                 scrolled and the cancel that spends it"
            );
        }
    }
}

#[cfg(test)]
mod select_drag_tests {
    use super::*;
    use crate::app::MastikApp;
    use crate::canvas::headless_app_tests::app_with_two_rects;

    const AREA: egui::Rect = egui::Rect {
        min: egui::Pos2::ZERO,
        max: egui::Pos2::new(800.0, 600.0),
    };
    const ALT_SHIFT: egui::Modifiers = egui::Modifiers {
        alt: true,
        shift: true,
        ..egui::Modifiers::NONE
    };

    /// One frame through `normal_mode_input` with `ALT_SHIFT` held.
    fn frame(ctx: &egui::Context, app: &mut MastikApp, events: Vec<egui::Event>) {
        frame_with(ctx, app, ALT_SHIFT, events);
    }

    fn frame_with(
        ctx: &egui::Context,
        app: &mut MastikApp,
        modifiers: egui::Modifiers,
        events: Vec<egui::Event>,
    ) {
        let input = crate::input::with_modifiers(
            egui::RawInput {
                screen_rect: Some(AREA),
                events,
                ..Default::default()
            },
            modifiers,
        );
        let _ = ctx.run_ui(input, |ui| {
            let resp = ui.interact(
                AREA,
                egui::Id::unique("alt-shift-probe"),
                egui::Sense::click_and_drag(),
            );
            app.normal_mode_input(ui, &resp, AREA, 1.0);
        });
    }

    /// An Alt+Shift drag on a selected layer leaves a copy, moved along one axis only.
    /// flip: restore the Alt+Shift early return in `begin_select_drag` → fails at the count.
    #[test]
    fn an_alt_shift_drag_duplicates_along_one_axis() {
        let ctx = crate::theme::test_context();
        let (mut app, a, b) = app_with_two_rects(&ctx);
        app.canvas_px = (800, 600);
        app.session.selection.set(vec![a]);
        let root = app.session.doc.first_page();
        let press = app.to_screen(Point::new(50.0, 50.0), AREA, 1.0);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: ALT_SHIFT,
        };

        frame(&ctx, &mut app, vec![egui::Event::PointerMoved(press)]);
        frame(
            &ctx,
            &mut app,
            vec![egui::Event::PointerMoved(press), button(press, true)],
        );
        let to = press + egui::vec2(60.0, 10.0);
        for step in [press + egui::vec2(30.0, 5.0), to, to] {
            frame(&ctx, &mut app, vec![egui::Event::PointerMoved(step)]);
        }
        frame(&ctx, &mut app, vec![button(to, false)]);

        let children = app.session.doc.get(root).unwrap().children().to_vec();
        assert_eq!(children.len(), 3, "the drag has to leave a copy");
        let copy = *children.iter().find(|&&c| c != a && c != b).unwrap();
        let moved = app.session.doc.get(copy).unwrap().transform().translation();
        assert_eq!(moved.y, 0.0, "Shift locks the copy to the horizontal");
        assert!(moved.x > 0.0, "and it travels along it ({moved:?})");
        assert_eq!(
            app.session.doc.get(a).unwrap().transform().translation(),
            Vec2::ZERO,
            "the original stays put"
        );
    }

    /// An Alt-drag copy dragged past its original takes the row's gap: the original
    /// stays put, so it is a spacing neighbour like any other layer.
    /// flip: `snapped_move` leaving the selection out of the targets during an Alt-drag
    /// → fails at "the row's gap".
    #[test]
    fn an_alt_drag_copy_takes_the_gap_of_the_row_it_extends() {
        let ctx = crate::theme::test_context();
        // `a` at 0..100 and `b` at 200..300: a gap of 100.
        let (mut app, a, b) = app_with_two_rects(&ctx);
        app.canvas_px = (800, 600);
        app.session.selection.set(vec![b]);
        let root = app.session.doc.first_page();
        let at = |app: &MastikApp, x, y| app.to_screen(Point::new(x, y), AREA, 1.0);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: ALT_SHIFT,
        };

        // The move's anchor is where the drag clears egui's threshold, so the drag
        // starts with a step past it; from there, 202 to the right is 2 past where
        // the row's gap puts the copy.
        let press = at(&app, 250.0, 50.0);
        let start = at(&app, 258.0, 50.0);
        let to = at(&app, 460.0, 50.0);
        frame(&ctx, &mut app, vec![egui::Event::PointerMoved(press)]);
        frame(
            &ctx,
            &mut app,
            vec![egui::Event::PointerMoved(press), button(press, true)],
        );
        for step in [start, to, to] {
            frame(&ctx, &mut app, vec![egui::Event::PointerMoved(step)]);
        }
        frame(&ctx, &mut app, vec![button(to, false)]);

        let children = app.session.doc.get(root).unwrap().children().to_vec();
        assert_eq!(children.len(), 3, "the drag has to leave a copy");
        let copy = *children.iter().find(|&&c| c != a && c != b).unwrap();
        let left = app.session.resolved.world_bounds(copy).unwrap().min_x();
        assert!(
            (left - 400.0).abs() < 1e-9,
            "the copy takes the row's gap, 100 past `b`, not {left}"
        );
    }

    /// A row whose first box is off-screen still lends its gap to a box moved past
    /// its end.
    /// flip: `snapped_move` leaving `beyond` empty → fails at "off-screen".
    #[test]
    fn a_gap_copied_from_off_screen_still_snaps() {
        let ctx = crate::theme::test_context();
        // `a` at 0..100 and `b` at 200..300: a gap of 100.
        let (mut app, a, b) = app_with_two_rects(&ctx);
        app.canvas_px = (800, 600);
        let root = app.session.doc.first_page();
        let c = app.session.ids.mint();
        let kind = app.session.doc.get(b).unwrap().kind().clone();
        assert!(app.session.commit(Transaction(vec![Operation::CreateNode {
            id: c,
            parent: root,
            index: 2,
            kind,
            transform: Some(Affine::translate((500.0, 0.0))),
            name: None,
        }])));
        app.session.selection.set(vec![c]);
        // The view spans x 150..950, so `a` is off-screen and `b` and `c` are not.
        app.session.camera.zoom = 1.0;
        app.session.camera.center = Point::new(550.0, 50.0);
        let view = app.session.camera.viewport(app.canvas_px).view;
        let a_box = app.session.resolved.world_bounds(a).unwrap();
        assert!(
            a_box.max_x() < view.min_x(),
            "`a` must be off-screen: {view:?}"
        );

        // 3 past where the row's gap puts `c`'s left edge, 400.
        let (delta, _) = app.snapped_move(Vec2::new(-97.0, 0.0), false);
        assert!(
            (delta.x + 100.0).abs() < 1e-9,
            "the gap set off-screen is the one taken, not {delta:?}"
        );
    }

    /// While the Align card aligns by visual centre, a moved triangle snaps its
    /// centroid onto a neighbour's centre; with the toggle off it does not.
    /// flip: `snapped_move` leaving `Snapping::visual` empty → fails at "by its centroid".
    #[test]
    fn a_move_snaps_by_the_visual_centre_while_the_toggle_is_on() {
        let ctx = crate::theme::test_context();
        // `a` at 0..100 and `b` at 200..300, centre 250.
        let (mut app, _, _) = app_with_two_rects(&ctx);
        app.canvas_px = (800, 600);
        app.session.camera.zoom = 1.0;
        app.session.camera.center = Point::new(350.0, 50.0);
        let root = app.session.doc.first_page();
        let play = app.session.ids.mint();
        let mut path = mastik_core::kurbo::BezPath::new();
        path.move_to((0.0, 0.0));
        path.line_to((90.0, 50.0));
        path.line_to((0.0, 100.0));
        path.close_path();
        assert!(app.session.commit(Transaction(vec![
            Operation::CreateNode {
                id: play,
                parent: root,
                index: 2,
                kind: NodeKind::Path {
                    path,
                    corner_radii: Vec::new(),
                    corner_smoothing: 0.0,
                    mirror: mastik_core::symmetry::PathMirror::NONE,
                },
                transform: Some(Affine::translate((500.0, 0.0))),
                name: None,
            },
            Operation::SetFills {
                id: play,
                fills: mastik_core::keyed_by_position([mastik_core::Fill {
                    brush: mastik_core::Brush::Solid(mastik_core::peniko::Color::BLACK).into(),
                    visible: true,
                }]),
            },
        ])));
        app.session.selection.set(vec![play]);
        let centre =
            mastik_core::centroid::visual_centre(&app.session.doc, &app.session.resolved, play)
                .expect("a centre")
                .at();
        assert!(
            (centre.x - 530.0).abs() < 1e-6,
            "a third in from the flat side: {centre:?}"
        );

        // The box lands at 217..307, every feature 7 or more from `b`'s; the
        // centroid at 247 is 3 short of its centre.
        let raw = Vec2::new(-283.0, 0.0);
        assert_eq!(app.snapped_move(raw, false).0.x, -283.0, "off, by its box");
        app.align_visual = true;
        let (delta, marks) = app.snapped_move(raw, false);
        assert!((delta.x + 280.0).abs() < 1e-6, "by its centroid: {delta:?}");
        assert!(
            marks.guides.iter().any(|g| (g.at - 250.0).abs() < 1e-6),
            "the line on the centre: {:?}",
            marks.guides
        );
    }

    /// A set's origin placed at its top-left corner snaps there, is what the
    /// rotate ring, a quarter turn and a flip turn the set about, stays on that
    /// world point through each, and goes when the selection changes.
    /// flip: `rotate_selection_quarter` ignoring `selection_pivot_world` → fails at
    /// "turned about the corner"; `flip` ignoring it → fails at "mirrored about the
    /// corner"; `keep_selection_pivot` a no-op → fails at "the origin stays put
    /// through a flip" (a turn keeps the fraction by itself).
    #[test]
    fn a_sets_placed_origin_is_what_it_turns_and_mirrors_about() {
        let ctx = crate::theme::test_context();
        // `a` at 0..100 and `b` at 200..300, both 0..100 down: the set's box is 0..300.
        let (mut app, a, b) = app_with_two_rects(&ctx);
        app.canvas_px = (800, 600);
        app.session.camera.zoom = 1.0;
        app.session.camera.center = Point::new(150.0, 50.0);
        app.session.selection.set(vec![a, b]);
        app.show_pivot = true;
        assert_eq!(app.pivot_target(), Some(Target::Selection));
        assert_eq!(
            app.set_pivot_at(Point::new(150.0, 50.0)),
            None,
            "the centre clears"
        );
        let corner = app.set_pivot_at(Point::new(2.0, -1.0));
        assert_eq!(corner, Some(Vec2::ZERO), "snapped to the top-left");
        app.session.selection.set_pivot(corner);
        let h = app.selection_handles(AREA, 1.0).expect("the set's handles");
        assert!(
            h.pivot.distance(Point::ZERO) < 1e-9,
            "the ring turns about it: {:?}",
            h.pivot
        );

        let union = |app: &MastikApp| {
            [a, b]
                .iter()
                .filter_map(|id| app.session.resolved.world_bounds(*id))
                .reduce(|p, q| p.union(q))
                .unwrap()
        };
        let stays = |app: &MastikApp, why: &str| {
            let p = app.selection_pivot_world().expect("still placed");
            assert!(
                p.distance(Point::ZERO) < 1e-6,
                "the origin stays put {why}: {p:?}"
            );
        };
        app.rotate_selection_quarter(std::f64::consts::FRAC_PI_2);
        let u = union(&app);
        assert!(
            (u.x0 + 100.0).abs() < 1e-6 && u.x1.abs() < 1e-6 && (u.y1 - 300.0).abs() < 1e-6,
            "turned about the corner: {u:?}"
        );
        stays(&app, "through a quarter turn");
        app.rotate_selection_quarter(-std::f64::consts::FRAC_PI_2);

        app.flip(mastik_core::build::Axis::X);
        let u = union(&app);
        assert!(
            (u.x0 + 300.0).abs() < 1e-6 && u.x1.abs() < 1e-6,
            "mirrored about the corner: {u:?}"
        );
        stays(&app, "through a flip");

        app.session.selection.set(vec![a, b]);
        assert_eq!(
            app.session.selection.pivot(),
            None,
            "a new selection, a new origin"
        );
    }

    /// Undoing a flip or a quarter turn about a set's placed origin puts the origin
    /// (and the turned frame) back where the step found them, and redo brings the
    /// step's own back. flip: `undo` not calling `rewind_turn` → fails at "after
    /// undoing the flip".
    #[test]
    fn undoing_a_turn_about_a_sets_origin_keeps_the_origin() {
        let ctx = crate::theme::test_context();
        let (mut app, a, b) = app_with_two_rects(&ctx);
        app.session.selection.set(vec![a, b]);
        app.session.selection.set_pivot(Some(Vec2::ZERO));
        let at = |app: &MastikApp| app.selection_pivot_world().expect("still placed");
        assert!(
            at(&app).distance(Point::ZERO) < 1e-6,
            "placed: {:?}",
            at(&app)
        );

        app.flip(mastik_core::build::Axis::X);
        assert_eq!(
            app.session.selection.pivot(),
            Some(Vec2::new(1.0, 0.0)),
            "re-stored"
        );
        app.undo();
        assert!(
            at(&app).distance(Point::ZERO) < 1e-6,
            "the origin is on its corner after undoing the flip: {:?}",
            at(&app)
        );
        app.redo();
        assert_eq!(
            app.session.selection.pivot(),
            Some(Vec2::new(1.0, 0.0)),
            "redo"
        );
        app.undo();

        app.rotate_selection_quarter(std::f64::consts::FRAC_PI_2);
        app.undo();
        assert_eq!(
            app.session.selection.frame(),
            Affine::IDENTITY,
            "the frame upright again"
        );
        assert!(
            at(&app).distance(Point::ZERO) < 1e-6,
            "after undoing the turn: {:?}",
            at(&app)
        );
    }

    /// A set turned or leaned on the canvas stands upright again after undo, and a
    /// History jump puts back only what the steps it crosses filed.
    /// flip: `finish_drag`'s rotate arm without `note_selection_turn` → fails at
    /// "the ring's turn undone"; `jump_history` forgetting every turn → fails at
    /// "a jump past a fill keeps the frame".
    #[test]
    fn a_canvas_turn_of_a_set_is_undone_with_its_frame() {
        let ctx = crate::theme::test_context();
        let (mut app, a, b) = app_with_two_rects(&ctx);
        app.session.selection.set(vec![a, b]);
        let union = app
            .session
            .resolved
            .world_bounds(a)
            .unwrap()
            .union(app.session.resolved.world_bounds(b).unwrap());
        let pivot = union.center();
        app.drag = Drag::Rotate {
            target: Target::Selection,
            pivot,
            start: 0.0,
            turn: Affine::IDENTITY,
        };
        app.finish_drag(Some(pivot + Vec2::new(50.0, 80.0)), false, false);
        let turned = app.session.selection.frame();
        assert!(turned != Affine::IDENTITY, "the fixture turns the set");
        app.undo();
        assert_eq!(
            app.session.selection.frame(),
            Affine::IDENTITY,
            "the ring's turn undone"
        );
        app.redo();
        assert_eq!(app.session.selection.frame(), turned, "and redone");

        let press = Point::new(union.center().x, union.min_y());
        app.drag = Drag::Skew {
            target: Target::Selection,
            handle: Handle::Top,
            press,
            lean: Affine::IDENTITY,
        };
        app.finish_drag(Some(Point::new(press.x + 60.0, press.y)), false, false);
        let leaned = app.session.selection.frame();
        app.undo();
        assert_eq!(app.session.selection.frame(), turned, "the lean undone");
        app.redo();
        assert_eq!(app.session.selection.frame(), leaned);

        let fill = |app: &mut MastikApp, rgb| {
            assert!(app.session.commit(Transaction(vec![Operation::SetFills {
                id: a,
                fills: mastik_core::keyed_by_position([mastik_core::Fill {
                    brush: mastik_core::Brush::Solid(Color::from_rgb8(rgb, 0, 0)).into(),
                    visible: true,
                }]),
            }])));
        };
        fill(&mut app, 10);
        let first_fill = app.session.history.last_serial();
        fill(&mut app, 20);
        app.jump_history(Some(first_fill));
        assert_eq!(
            app.session.selection.frame(),
            leaned,
            "a jump past a fill keeps the frame"
        );
        app.jump_history(None);
        assert_eq!(
            app.session.selection.frame(),
            Affine::IDENTITY,
            "to the start"
        );
        app.jump_history(Some(first_fill));
        assert_eq!(
            app.session.selection.frame(),
            leaned,
            "and back across both"
        );
    }

    /// A marquee selects while it is dragged, drops a layer the band leaves, holds
    /// a Shift toggle steady across frames, and a cancel restores the selection it
    /// started from.
    /// flip: make `update_drag`'s `Drag::Marquee` arm a no-op → fails at "mid-drag".
    #[test]
    fn a_marquee_selects_live_and_a_cancel_puts_the_selection_back() {
        let ctx = crate::theme::test_context();
        let (mut app, a, b) = app_with_two_rects(&ctx);
        app.canvas_px = (800, 600);
        let at = |app: &MastikApp, x, y| app.to_screen(Point::new(x, y), AREA, 1.0);
        let button = |pos, pressed, modifiers| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers,
        };
        let none = egui::Modifiers::NONE;
        let ids = |app: &MastikApp| {
            let mut v = app.session.selection.ids().to_vec();
            v.sort();
            v
        };
        let both = {
            let mut v = vec![a, b];
            v.sort();
            v
        };

        // Clear of the rulers: the world origin 200 into the canvas.
        app.session.camera.center -= Vec2::new(200.0, 200.0);
        let start = at(&app, -20.0, -20.0);
        frame_with(&ctx, &mut app, none, vec![egui::Event::PointerMoved(start)]);
        frame_with(
            &ctx,
            &mut app,
            none,
            vec![egui::Event::PointerMoved(start), button(start, true, none)],
        );
        for p in [at(&app, 60.0, 50.0), at(&app, 150.0, 50.0)] {
            frame_with(&ctx, &mut app, none, vec![egui::Event::PointerMoved(p)]);
        }
        assert!(
            matches!(app.drag, Drag::Marquee { .. }),
            "the fixture's press has to start a marquee"
        );
        assert_eq!(ids(&app), vec![a], "mid-drag, the band has already taken a");
        let over_b = at(&app, 250.0, 50.0);
        frame_with(
            &ctx,
            &mut app,
            none,
            vec![egui::Event::PointerMoved(over_b)],
        );
        assert_eq!(ids(&app), both, "reaching b takes it too");
        let back = at(&app, 150.0, 50.0);
        frame_with(&ctx, &mut app, none, vec![egui::Event::PointerMoved(back)]);
        assert_eq!(ids(&app), vec![a], "and pulling back lets b go");
        frame_with(&ctx, &mut app, none, vec![button(back, false, none)]);
        assert_eq!(ids(&app), vec![a], "the release keeps what the band showed");

        // Shift toggles against the press-time selection, the same answer every frame.
        let shift = egui::Modifiers::SHIFT;
        app.gesture_cancelled = false;
        frame_with(
            &ctx,
            &mut app,
            shift,
            vec![egui::Event::PointerMoved(start)],
        );
        frame_with(
            &ctx,
            &mut app,
            shift,
            vec![egui::Event::PointerMoved(start), button(start, true, shift)],
        );
        for p in [at(&app, 60.0, 50.0), over_b, over_b, over_b] {
            frame_with(&ctx, &mut app, shift, vec![egui::Event::PointerMoved(p)]);
        }
        assert_eq!(
            ids(&app),
            vec![b],
            "a toggled off and b on, and they stay so"
        );

        assert!(app.cancel_gesture(&ctx));
        assert_eq!(
            ids(&app),
            vec![a],
            "a cancel restores the press-time selection"
        );
    }

    /// Press, move through `path` and stay at its last point, with `modifiers` held;
    /// the button stays down.
    fn drag_through(
        ctx: &egui::Context,
        app: &mut MastikApp,
        modifiers: egui::Modifiers,
        path: &[Point],
    ) {
        let at = |app: &MastikApp, p: Point| app.to_screen(p, AREA, 1.0);
        let start = at(app, path[0]);
        let press = egui::Event::PointerButton {
            pos: start,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers,
        };
        frame_with(ctx, app, modifiers, vec![egui::Event::PointerMoved(start)]);
        frame_with(
            ctx,
            app,
            modifiers,
            vec![egui::Event::PointerMoved(start), press],
        );
        for p in &path[1..] {
            let p = at(app, *p);
            frame_with(ctx, app, modifiers, vec![egui::Event::PointerMoved(p)]);
        }
    }

    /// A lasso takes what its loop goes round, mid-drag, where a box from its press
    /// to the pointer would take nothing.
    /// flip: `apply_marquee` ignoring `lasso` → fails at "the loop took a".
    #[test]
    fn a_lasso_selects_what_its_loop_goes_round() {
        let ctx = crate::theme::test_context();
        let (mut app, a, _) = app_with_two_rects(&ctx);
        app.canvas_px = (800, 600);
        app.session.camera.center -= Vec2::new(200.0, 200.0);
        app.lasso = true;
        // Round a only, ending straight below the press: the box would have no width.
        let round_a = [
            Point::new(-20.0, -20.0),
            Point::new(60.0, -20.0),
            Point::new(150.0, -20.0),
            Point::new(150.0, 150.0),
            Point::new(60.0, 150.0),
            Point::new(-20.0, 150.0),
        ];
        drag_through(&ctx, &mut app, egui::Modifiers::NONE, &round_a);
        let Drag::Marquee {
            lasso: Some(trail), ..
        } = &app.drag
        else {
            panic!("the press has to start a lasso");
        };
        assert!(trail.len() >= 4, "the loop took the moves: {trail:?}");
        assert_eq!(app.session.selection.ids(), &[a], "the loop took a");
    }

    /// In the node tool a marquee selects anchors as it is dragged, and a cancel
    /// puts the points back; a lasso takes only the anchors inside its loop.
    /// flip: `node_input` applying the point marquee only on release → fails at
    /// "mid-drag".
    #[test]
    fn a_point_marquee_selects_live_and_a_lasso_takes_what_it_rounds() {
        let ctx = crate::theme::test_context();
        let (mut app, _, _) = app_with_two_rects(&ctx);
        app.canvas_px = (800, 600);
        app.session.camera.center -= Vec2::new(200.0, 200.0);
        let root = app.session.doc.first_page();
        let id = app.session.ids.mint();
        let mut p = mastik_core::kurbo::BezPath::new();
        p.move_to((0.0, 300.0));
        p.line_to((40.0, 300.0));
        p.line_to((40.0, 330.0));
        assert!(app.session.commit(Transaction(vec![Operation::CreateNode {
            id,
            parent: root,
            index: 2,
            kind: NodeKind::Path {
                path: p,
                corner_radii: Vec::new(),
                corner_smoothing: 0.0,
                mirror: mastik_core::symmetry::PathMirror::NONE,
            },
            transform: None,
            name: None,
        }])));
        app.session.selection.set_one(id);
        app.choose_tool(Tool::Node);
        let picked = |app: &MastikApp| app.points.on(id).collect::<Vec<_>>();

        drag_through(
            &ctx,
            &mut app,
            egui::Modifiers::NONE,
            &[Point::new(-10.0, 290.0), Point::new(10.0, 310.0)],
        );
        assert!(
            matches!(app.drag, Drag::Marquee { .. }),
            "the press has to start a marquee"
        );
        assert_eq!(picked(&app), vec![(0, 0)], "mid-drag");
        let wider = app.to_screen(Point::new(50.0, 310.0), AREA, 1.0);
        frame_with(
            &ctx,
            &mut app,
            egui::Modifiers::NONE,
            vec![egui::Event::PointerMoved(wider)],
        );
        assert_eq!(picked(&app), vec![(0, 0), (0, 1)]);
        assert!(app.cancel_gesture(&ctx));
        assert!(picked(&app).is_empty(), "a cancel puts the points back");

        app.lasso = true;
        app.gesture_cancelled = false;
        // Round the two right-hand anchors, ending straight below the press.
        drag_through(
            &ctx,
            &mut app,
            egui::Modifiers::NONE,
            &[
                Point::new(30.0, 290.0),
                Point::new(50.0, 290.0),
                Point::new(50.0, 340.0),
                Point::new(30.0, 340.0),
            ],
        );
        assert_eq!(picked(&app), vec![(0, 1), (0, 2)]);
    }
}

#[cfg(test)]
mod session_rebase_tests {
    //! One editing session is one undo step, even when something outside it writes to the
    //! node: `TextSession::original` is re-based with the editor.

    use super::*;
    use crate::app::MastikApp;

    /// A headless app holding one text node reading `"hello"`, selected.
    fn app_with_text(ctx: &egui::Context) -> (MastikApp, NodeId) {
        crate::theme::install(ctx);
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(0x7E5);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let id = ids.mint();
        let parts = crate::fonts::FontService::default_text_parts();
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id,
            parent: root,
            index: 0,
            kind: NodeKind::Text {
                content: "hello".into(),
                style: Box::new(parts.style),
                spans: parts.spans,
                para_spans: parts.para_spans,
                paragraph: parts.paragraph,
                block: parts.block,
                sizing: parts.sizing,
                on_path: None,
                on_path_flip: false,
                on_path_offset: 0.0,
            },
            transform: None,
            name: None,
        }]))
        .expect("the fixture's text node");
        app.session.adopt_document(doc, None);
        app.session.selection.set_one(id);
        (app, id)
    }

    /// The Type panel's character write as `char_attrs_tx` builds it, committed and handed
    /// to `text_session_restyled_after`.
    fn panel_sets_a_character_size(app: &mut MastikApp, id: NodeId, range: std::ops::Range<usize>) {
        let style = match app.session.doc.get(id).map(|n| n.kind()) {
            Some(NodeKind::Text { style, .. }) => (**style).clone(),
            _ => panic!("the fixture is a text node"),
        };
        let mut spans = CharSpans::default();
        // 40, not the default 24: `Spans::set` stores nothing for a default value and the commit is absorbed.
        spans.set(range, mastik_core::CharAttr::Size(40.0), &style);
        let tx = Transaction(vec![
            Operation::SetTextStyle {
                id,
                style,
                spans: None,
            },
            Operation::SetTextSpans { id, spans },
        ]);
        assert!(
            app.session.commit(tx.clone()),
            "the fixture: the panel's own commit must land"
        );
        app.text_session_restyled_after(&tx);
    }

    /// A styling click under a live session is one undo step, not two; the undo-depth
    /// assertion is a control (the `changes_nothing` guard refuses the duplicate commit).
    /// flip: remove `s.original = stored;` → fails at "the session told the user it had updated something it had not".
    #[test]
    fn a_styling_click_under_a_live_session_is_one_undo_step() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_text(&ctx);
        app.begin_edit_text(Some(id), None);
        let opened = app
            .text
            .as_ref()
            .expect("the session is live")
            .original
            .clone();
        assert!(
            !app.text.as_ref().unwrap().changed(),
            "the control: a session that has just opened has changed nothing"
        );

        let depth0 = app.session.history.undo_depth();
        panel_sets_a_character_size(&mut app, id, 0..2);
        let depth1 = app.session.history.undo_depth();
        assert_eq!(
            depth1,
            depth0 + 1,
            "the fixture: the panel's write must be an undo step of its own"
        );
        let stored_spans = match app.session.doc.get(id).map(|n| n.kind()) {
            Some(NodeKind::Text { spans, .. }) => spans.clone(),
            _ => panic!("the fixture is a text node"),
        };
        assert_ne!(
            stored_spans, opened.1,
            "the fixture: the panel must have written spans the session did not \
             open with, or `changed()` answers no for the wrong reason"
        );

        let changed = app.text.as_ref().unwrap().changed();
        app.finish_text_edit();

        assert_ne!(
            app.session.status().text,
            "Text updated",
            "the session told the user it had updated something it had not"
        );
        assert_eq!(
            app.session.history.undo_depth(),
            depth1,
            "the session committed a second step over the panel's"
        );
        assert!(!changed, "the session reported a change it did not make");
    }

    /// Typed text still commits after an outside restyle: re-basing `original` onto the
    /// editor would make `changed()` answer no and Escape would throw the text away.
    /// flip: re-base `original` onto the editor's fields → fails at "the typed text was thrown away".
    #[test]
    fn typed_text_survives_an_outside_restyle() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_text(&ctx);
        app.begin_edit_text(Some(id), None);
        app.text
            .as_mut()
            .expect("the session is live")
            .editor
            .insert("goodbye");
        assert_eq!(
            app.text.as_ref().unwrap().editor.content(),
            "goodbye",
            "the fixture: the session holds uncommitted content"
        );

        panel_sets_a_character_size(&mut app, id, 0..2);
        let changed = app.text.as_ref().unwrap().changed();
        app.finish_text_edit();

        let content = match app.session.doc.get(id).map(|n| n.kind()) {
            Some(NodeKind::Text { content, .. }) => content.clone(),
            _ => panic!("the text node survived"),
        };
        assert_eq!(content, "goodbye", "the typed text was thrown away");
        assert!(
            changed,
            "the session forgot it was holding uncommitted text"
        );
    }
}

#[cfg(test)]
mod session_preview_shape_tests {
    //! A keystroke shapes the edited node once; the preview reuses the editor's layout.
    //! Counted with `mastik_core::text::shapes()`.

    use super::*;
    use crate::app::MastikApp;

    /// A headless app with one text node open for editing, caret at the end.
    fn app_editing_text(ctx: &egui::Context) -> (MastikApp, NodeId) {
        crate::theme::install(ctx);
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(0xA4E);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let id = ids.mint();
        let parts = crate::fonts::FontService::default_text_parts();
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id,
            parent: root,
            index: 0,
            kind: NodeKind::Text {
                content: "hello world".into(),
                style: Box::new(parts.style),
                spans: parts.spans,
                para_spans: parts.para_spans,
                paragraph: parts.paragraph,
                block: parts.block,
                sizing: parts.sizing,
                on_path: None,
                on_path_flip: false,
                on_path_offset: 0.0,
            },
            transform: None,
            name: None,
        }]))
        .expect("the fixture's text node");
        app.session.adopt_document(doc, None);
        app.session.selection.set_one(id);
        app.begin_edit_text(Some(id), None);
        let editor = &mut app.text.as_mut().expect("a live session").editor;
        editor.move_line_end(false);
        (app, id)
    }

    /// Typing one character shapes once and the preview shapes nothing; the editor's count
    /// and the preview's existence guard against a vacuous zero.
    /// flip: `preview_session` passes `None` for the layout → fails at "the preview re-shaped what the editor had just shaped".
    #[test]
    fn a_keystroke_shapes_the_node_once() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_editing_text(&ctx);

        let at = mastik_core::text::shapes();
        app.text
            .as_mut()
            .expect("a live session")
            .editor
            .insert("x");
        let by_the_editor = mastik_core::text::shapes() - at;
        assert_eq!(
            by_the_editor, 1,
            "the fixture: the keystroke itself must shape exactly once"
        );

        let at = mastik_core::text::shapes();
        app.preview_session();
        assert_eq!(
            mastik_core::text::shapes() - at,
            0,
            "the preview re-shaped what the editor had just shaped"
        );

        assert!(
            app.session.has_gesture_preview() || app.session.preview_text_layout(id).is_some(),
            "the fixture: a preview must actually have been built, or `0` is the \
             count of a build that did not happen"
        );
        let laid = app
            .session
            .preview_text_layout(id)
            .expect("the preview carries the session's layout");
        assert!(
            laid.size.width > 0.0,
            "and it is a real layout rather than an empty stand-in"
        );
    }

    /// Control: a caller with no layout in hand still gets a shaped preview.
    #[test]
    fn a_preview_with_nothing_prepared_still_shapes() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_editing_text(&ctx);
        let tx = Transaction(vec![Operation::SetText {
            id,
            content: "hello world and then some".into(),
            spans: Default::default(),
            para_spans: Default::default(),
        }]);

        let at = mastik_core::text::shapes();
        app.session.set_session_preview(&tx, None);
        assert_eq!(
            mastik_core::text::shapes() - at,
            1,
            "the control: with nothing prepared the preview must shape it itself"
        );
    }
}

#[cfg(test)]
mod point_box_snap_tests {
    //! A point box's side handles snap the axis they travel along.

    use super::*;
    use crate::app::MastikApp;

    /// A side handle draws no guide for the axis it cannot move; asserts guides, not position.
    /// flip: `snapped_point_box` passes `(true, true)` → fails at the `Right` case (two guides).
    #[test]
    fn a_side_handle_snaps_one_axis_and_a_corner_snaps_both() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut app = MastikApp::headless(&ctx);

        let mut ids = mastik_core::IdSource::new(0x5A1);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let id = ids.mint();
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id,
            parent: root,
            index: 0,
            kind: NodeKind::Rect {
                size: mastik_core::kurbo::Size::new(100.0, 100.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: None,
        }]))
        .expect("a rect");
        // Not a ruler guide: `snap_point` emits no `Guide` mark for those.
        let target = ids.mint();
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id: target,
            parent: root,
            index: 1,
            kind: NodeKind::Rect {
                size: mastik_core::kurbo::Size::new(100.0, 100.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(mastik_core::kurbo::Affine::translate((300.0, 300.0))),
            name: None,
        }]))
        .expect("something to snap to");
        app.session.adopt_document(doc, None);
        app.canvas_px = (1200, 1200);
        app.session.camera.center = Point::new(300.0, 300.0);

        let grab = Point::new(100.0, 100.0);
        let world = Point::new(300.4, 300.4);
        let axes_of = |handle| {
            let (_, guides) = app.snapped_point_box(id, handle, grab, world);
            let mut on: Vec<crate::measure::Axis> = guides.iter().map(|g| g.axis).collect();
            on.sort_by_key(|a| format!("{a:?}"));
            on.dedup();
            on
        };

        assert_eq!(
            axes_of(Handle::Right),
            vec![crate::measure::Axis::Vertical],
            "a right handle travels along x only, so only the vertical guide is its"
        );
        assert_eq!(
            axes_of(Handle::Bottom),
            vec![crate::measure::Axis::Horizontal],
            "and a bottom handle along y only"
        );
        assert_eq!(
            axes_of(Handle::BottomRight).len(),
            2,
            "a corner still snaps both"
        );
    }
}

#[cfg(test)]
mod zero_travel_release_tests {
    //! A gesture that ends where it began is no undo step, in every arm of `finish_drag`.
    //! Three mechanisms guard the arms: `Move` has its own epsilon, `Skew` and `Rotate` emit
    //! nothing for a zero drag, `Resize`, `LineEnd` and `RailOffset` fall to `commit_inner`'s
    //! `changes_nothing`. The outcome is asserted, not the route.

    use super::*;
    use mastik_core::kurbo::Size;

    /// Builds one row's app and names the node the gesture acts on.
    type Fixture<'a> = Box<dyn Fn() -> (MastikApp, NodeId) + 'a>;
    /// Builds one row's gesture, given that node.
    type Gesture = Box<dyn Fn(NodeId) -> Drag>;
    /// `(arm name, fixture, gesture, the world point it is released at)`.
    type Case<'a> = (&'static str, Fixture<'a>, Gesture, Point);

    /// A headless app holding one 100 × 60 rect at the origin, selected.
    fn app_with_rect(ctx: &egui::Context) -> (MastikApp, NodeId) {
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(0x2E80);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let id = ids.mint();
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id,
            parent: root,
            index: 0,
            kind: NodeKind::Rect {
                size: Size::new(100.0, 60.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: None,
        }]))
        .expect("a rect");
        app.session.adopt_document(doc, None);
        app.session.selection.set_one(id);
        app.canvas_px = (1200, 1200);
        app.session.camera.zoom = 1.0;
        (app, id)
    }

    /// A selected 400 × 200 frame at the origin laid out as a row (padding 20, gap 10) of
    /// two 40 × 30 rects: the gap band is at x 60–70.
    fn app_with_a_laid_frame(ctx: &egui::Context) -> (MastikApp, NodeId) {
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(0x2E83);
        let root = ids.mint();
        let row = ids.mint();
        let mut ops = vec![Operation::CreateNode {
            id: row,
            parent: root,
            index: 0,
            kind: NodeKind::Artboard {
                size: Size::new(400.0, 200.0),
                corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: None,
        }];
        for i in 0..2 {
            ops.push(Operation::CreateNode {
                id: ids.mint(),
                parent: row,
                index: i,
                kind: NodeKind::Rect {
                    size: Size::new(40.0, 30.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            });
        }
        ops.push(Operation::SetDisplay {
            id: row,
            display: Some(mastik_core::container::Display::Flex(
                mastik_core::container::Flex {
                    column_gap: 10.0,
                    padding: [20.0; 4],
                    ..Default::default()
                },
            )),
        });
        let mut doc = Document::new(root);
        doc.apply(&Transaction(ops)).expect("a laid frame");
        app.session.adopt_document(doc, None);
        app.session.selection.set_one(row);
        app.canvas_px = (1200, 1200);
        app.session.camera.zoom = 1.0;
        (app, row)
    }

    /// A headless app holding one line from (0, 0) to (100, 0), selected.
    fn app_with_line(ctx: &egui::Context) -> (MastikApp, NodeId) {
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(0x2E81);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let id = ids.mint();
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id,
            parent: root,
            index: 0,
            kind: NodeKind::Line {
                end: Point::new(100.0, 0.0),
            },
            transform: None,
            name: None,
        }]))
        .expect("a line");
        app.session.adopt_document(doc, None);
        app.session.selection.set_one(id);
        app.canvas_px = (1200, 1200);
        app.session.camera.zoom = 1.0;
        (app, id)
    }

    /// A headless app holding one text node railed to a 200-unit ring, selected.
    fn app_on_a_ring(ctx: &egui::Context) -> (MastikApp, NodeId) {
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(0x2E82);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let id = ids.mint();
        let ring = mastik_core::geometry::local_path(&NodeKind::Ellipse {
            size: Size::new(200.0, 200.0),
            arc: mastik_core::EllipseArc::default(),
        })
        .expect("an ellipse has an outline");
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id,
            parent: root,
            index: 0,
            kind: NodeKind::Text {
                content: "AROUND".into(),
                style: Box::new(mastik_core::TextStyle {
                    font_family: "Inter".into(),
                    font_size: 16.0,
                    ..Default::default()
                }),
                spans: Default::default(),
                para_spans: Default::default(),
                paragraph: Default::default(),
                block: Default::default(),
                sizing: mastik_core::TextSizing::Auto,
                on_path: Some(Box::new(ring)),
                on_path_flip: false,
                on_path_offset: 0.0,
            },
            transform: None,
            name: None,
        }]))
        .expect("a railed text node");
        app.session.adopt_document(doc, None);
        app.session.selection.set_one(id);
        app.canvas_px = (1200, 1200);
        app.session.camera.zoom = 1.0;
        (app, id)
    }

    /// Every committing arm of `finish_drag`, released where pressed, leaves the undo depth alone.
    /// flip: disable the `changes_nothing` guard in `session::commit_inner` → fails with
    /// `["Resize", "LineEnd", "RailOffset"]`.
    #[test]
    fn no_committing_drag_arm_spends_an_undo_step_on_a_zero_travel_release() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});

        let cases: Vec<Case<'_>> = vec![
            (
                "Move",
                Box::new(|| app_with_rect(&ctx)) as Fixture<'_>,
                Box::new(|_id: NodeId| Drag::Move {
                    anchor: Point::new(50.0, 30.0),
                }) as Gesture,
                Point::new(50.0, 30.0),
            ),
            (
                "Resize",
                Box::new(|| app_with_rect(&ctx)),
                Box::new(|id: NodeId| Drag::Resize {
                    target: Target::Layer(id),
                    handle: Handle::BottomRight,
                }),
                Point::new(100.0, 60.0),
            ),
            (
                "Rotate",
                Box::new(|| app_with_rect(&ctx)),
                Box::new(|id: NodeId| Drag::Rotate {
                    target: Target::Layer(id),
                    pivot: Point::new(50.0, 30.0),
                    start: 0.0,
                    turn: Affine::IDENTITY,
                }),
                Point::new(150.0, 30.0),
            ),
            (
                "Skew",
                Box::new(|| app_with_rect(&ctx)),
                Box::new(|id: NodeId| Drag::Skew {
                    target: Target::Layer(id),
                    handle: Handle::Right,
                    press: Point::new(100.0, 30.0),
                    lean: Affine::IDENTITY,
                }),
                Point::new(100.0, 30.0),
            ),
            (
                "LineEnd",
                Box::new(|| app_with_line(&ctx)),
                Box::new(|id: NodeId| Drag::LineEnd {
                    id,
                    which: LineEnd::End,
                }),
                Point::new(100.0, 0.0),
            ),
            (
                "RailOffset",
                Box::new(|| app_on_a_ring(&ctx)),
                Box::new(|id: NodeId| Drag::RailOffset { id }),
                // `geometry::local_path` opens an ellipse at `MoveTo((200, 100))`.
                Point::new(200.0, 100.0),
            ),
            (
                "Spacing",
                Box::new(|| app_with_a_laid_frame(&ctx)),
                Box::new(|id: NodeId| Drag::Spacing {
                    id,
                    band: crate::spacing::BandKind::ColumnGap,
                    anchor: Point::new(65.0, 35.0),
                    base: 10.0,
                }),
                Point::new(65.0, 35.0),
            ),
        ];

        let mut spent: Vec<&str> = Vec::new();
        for (name, build, gesture, release) in cases {
            let (mut app, id) = build();
            let before = app.session.history.undo_depth();
            let kind_before = app.session.doc.get(id).map(|n| n.kind().clone());
            let tf_before = app.session.doc.get(id).map(|n| n.transform());

            app.drag = gesture(id);
            app.finish_drag(Some(release), false, false);

            assert_eq!(
                app.session.doc.get(id).map(|n| n.kind().clone()),
                kind_before,
                "{name}: the fixture must reach the state — a zero-travel release \
                 has to leave the node alone, or this row is measuring a real edit"
            );
            assert_eq!(
                app.session.doc.get(id).map(|n| n.transform()),
                tf_before,
                "{name}: and its transform too"
            );

            if app.session.history.undo_depth() != before {
                spent.push(name);
            }
        }
        assert!(
            spent.is_empty(),
            "these arms spent an undo step on a gesture that ended where it began: \
             {spent:?}"
        );
    }
}

#[cfg(test)]
mod pick_policy_tests {
    //! The click-to-select policy, as a table.
    use super::*;

    fn n(i: u64) -> NodeId {
        NodeId::from_wire(&format!("1:{i}")).expect("a well-formed id")
    }

    /// All five arms of the click policy; `Ctrl` alone is asserted against a deep chain
    /// because an empty one answers the leaf everywhere.
    /// flip: widen `ctrl && !alt` to `ctrl` → fails at the `Ctrl+Alt` two-group assertion.
    #[test]
    fn the_five_arms_of_the_click_policy() {
        let leaf = n(9);
        let (outer, inner) = (n(1), n(2));

        for (ctrl, alt) in [(false, false), (true, false), (true, true), (false, true)] {
            assert_eq!(
                pick_from_chain(ctrl, alt, &[], leaf),
                leaf,
                "ctrl={ctrl} alt={alt}: with no group above it the leaf is the \
                 whole story"
            );
        }

        assert_eq!(
            pick_from_chain(true, false, &[outer, inner], leaf),
            leaf,
            "Ctrl reaches past every group to the layer itself"
        );

        assert_eq!(
            pick_from_chain(true, true, &[outer, inner], leaf),
            inner,
            "Ctrl+Alt steps one level in, not all the way — that is how a deep \
             tree is walked without losing your place"
        );
        assert_eq!(
            pick_from_chain(true, true, &[outer], leaf),
            leaf,
            "and with a single group one level in is the leaf"
        );

        assert_eq!(
            pick_from_chain(false, false, &[outer, inner], leaf),
            outer,
            "a plain click on something in a group selects the group"
        );
        assert_eq!(
            pick_from_chain(false, true, &[outer, inner], leaf),
            outer,
            "and Alt alone is not a pick modifier — it belongs to the drag"
        );
    }

    /// Root, two sibling groups, one rect in each; returns the app, groups and rects.
    fn two_groups(ctx: &egui::Context) -> (MastikApp, [NodeId; 2], [NodeId; 2]) {
        use mastik_core::{Document, IdSource, Operation, Transaction};
        let mut app = MastikApp::headless(ctx);
        let mut ids = IdSource::new(0x91C);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let groups = [ids.mint(), ids.mint()];
        let leaves = [ids.mint(), ids.mint()];
        let mut ops = Vec::new();
        for (i, g) in groups.iter().enumerate() {
            ops.push(Operation::CreateNode {
                id: *g,
                parent: root,
                index: i,
                kind: mastik_core::NodeKind::Group,
                transform: None,
                name: None,
            });
            ops.push(Operation::CreateNode {
                id: leaves[i],
                parent: *g,
                index: 0,
                kind: mastik_core::NodeKind::Rect {
                    size: mastik_core::kurbo::Size::new(10.0, 10.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            });
        }
        doc.apply(&Transaction(ops)).expect("two groups");
        app.session.adopt_document(doc, None);
        (app, groups, leaves)
    }

    /// One frame, delivering `modifiers`, returning what the click picked.
    fn pick(app: &mut MastikApp, ctx: &egui::Context, leaf: NodeId, ctrl: bool) -> NodeId {
        let input = crate::input::with_modifiers(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::pos2(0.0, 0.0),
                    egui::vec2(800.0, 600.0),
                )),
                ..Default::default()
            },
            egui::Modifiers {
                ctrl,
                command: ctrl,
                ..Default::default()
            },
        );
        let mut picked = leaf;
        let _ = ctx.run_ui(input, |ui| picked = app.pick_for_click(leaf, ui));
        picked
    }

    /// Clicking outside the entered group ends the isolation and picks by the normal
    /// rule in the same click; the click that stays inside is the control.
    /// flip: delete the `entered_group = None` guard → fails at the scope assertion.
    #[test]
    fn a_click_outside_the_entered_group_leaves_it() {
        let ctx = crate::theme::test_context();
        let (mut app, groups, leaves) = two_groups(&ctx);
        app.entered_group = Some(groups[0]);

        let picked = pick(&mut app, &ctx, leaves[0], false);
        assert_eq!(
            app.entered_group,
            Some(groups[0]),
            "a click inside the entered group stays inside it"
        );
        assert_eq!(picked, leaves[0], "and picks the layer, not the group");

        let picked = pick(&mut app, &ctx, leaves[1], false);
        assert_eq!(app.entered_group, None, "the click left the group");
        assert_eq!(
            picked, groups[1],
            "and it selected the other group, not the layer inside it — the \
             guard runs before the chain is built so the same click does both"
        );
    }

    /// `Ctrl` reaching into a group also enters it, as a double-click does; the plain
    /// click is the control.
    /// flip: `pick_for_click`'s enter condition replaced with `false` → fails at "and Ctrl enters the group it reached into".
    #[test]
    fn a_ctrl_click_into_a_group_enters_it_and_a_plain_one_does_not() {
        let ctx = crate::theme::test_context();
        let (mut app, groups, leaves) = two_groups(&ctx);

        let picked = pick(&mut app, &ctx, leaves[0], false);
        assert_eq!(picked, groups[0], "control: a plain click takes the group");
        assert_eq!(app.entered_group, None, "and enters nothing");

        let picked = pick(&mut app, &ctx, leaves[0], true);
        assert_eq!(picked, leaves[0], "Ctrl reaches the layer inside");
        assert_eq!(
            app.entered_group,
            Some(groups[0]),
            "and Ctrl enters the group it reached into"
        );
    }
}

#[cfg(test)]
mod marquee_selectability_tests {
    //! What a rubber band may pick up. The halves of `selectable` differ on purpose: the
    //! lock is effective (a layer in a locked group is refused, as a click is), visibility
    //! is the node's own flag (`context-menus.md` §5.9).

    use super::*;
    use mastik_core::kurbo::Size;
    use mastik_core::{Document, IdSource, Operation, Transaction};

    /// A 10×10 rect under `parent`, at `index`, offset so the three do not overlap.
    fn rect(doc: &mut Document, ids: &mut IdSource, parent: NodeId, index: usize) -> NodeId {
        let id = ids.mint();
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id,
            parent,
            index,
            kind: NodeKind::Rect {
                size: Size::new(10.0, 10.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((20.0 * index as f64, 0.0))),
            name: None,
        }]))
        .expect("a rect");
        id
    }

    /// A plain, a locked and a hidden rect under one artboard, in a headless app.
    fn fixture(ctx: &egui::Context) -> (MastikApp, NodeId, NodeId, NodeId) {
        let mut app = MastikApp::headless(ctx);
        let mut ids = IdSource::new(0x5A11);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let board = ids.mint();
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id: board,
            parent: root,
            index: 0,
            kind: NodeKind::Artboard {
                size: Size::new(200.0, 200.0),
                corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::IDENTITY),
            name: None,
        }]))
        .expect("an artboard");

        let plain = rect(&mut doc, &mut ids, board, 0);
        let locked = rect(&mut doc, &mut ids, board, 1);
        let hidden = rect(&mut doc, &mut ids, board, 2);
        doc.apply(&Transaction(vec![
            Operation::SetLocked {
                id: locked,
                locked: true,
            },
            Operation::SetVisible {
                id: hidden,
                visible: false,
            },
        ]))
        .expect("lock one and hide one");
        app.session.adopt_document(doc, None);
        (app, plain, locked, hidden)
    }

    /// A band over all three picks the plain layer only. `may_select_in_bulk` is the lock
    /// rule shared with `select_all`; the visibility term is `apply_marquee`'s alone.
    /// flip: `may_select_in_bulk` returns `true` → fails at the set equality.
    #[test]
    fn a_marquee_takes_neither_a_locked_layer_nor_a_hidden_one() {
        let ctx = crate::theme::test_context();
        let (mut app, plain, locked, hidden) = fixture(&ctx);

        assert!(
            mastik_core::query::is_effectively_locked(&app.session.doc, locked),
            "the fixture's locked layer really is locked"
        );
        assert!(
            !app.session.doc.get(hidden).expect("still there").visible(),
            "and its hidden layer really is hidden"
        );

        // Short of the board's far corner, which would take the board whole.
        app.apply_marquee(
            Point::new(-50.0, -50.0),
            Point::new(150.0, 150.0),
            MarqueeMode::Replace,
            &Default::default(),
            None,
        );
        let got = app.session.selection.ids().to_vec();

        assert_eq!(got, vec![plain], "only the plain layer is picked up");
        assert!(
            !got.contains(&locked),
            "a locked layer is refused by the band exactly as it is by a click \
             (§15 D321) — the filter is `marquee_candidates`' since D746"
        );
        assert!(
            !got.contains(&hidden),
            "and a hidden one is refused by `apply_marquee`'s own visibility \
             term, which is the node's flag and stays here"
        );
    }

    /// `Shift` toggles what the band covers against the selection, `Alt` takes it away,
    /// and a bare band replaces; the modifiers map to modes in that order.
    /// flip: `Toggle` resolved as an add → fails at `{a, c}`.
    #[test]
    fn a_marquee_toggles_with_shift_and_subtracts_with_alt() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let mut ids = IdSource::new(0x5A12);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let board = ids.mint();
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id: board,
            parent: root,
            index: 0,
            kind: NodeKind::Artboard {
                size: Size::new(200.0, 200.0),
                corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::IDENTITY),
            name: None,
        }]))
        .expect("an artboard");
        // Ten wide, at x = 0, 20 and 40.
        let [a, b, c] = [0, 1, 2].map(|i| rect(&mut doc, &mut ids, board, i));
        app.session.adopt_document(doc, None);
        let band = |app: &mut MastikApp, x0: f64, x1: f64, mode| {
            let base = app.session.selection.clone();
            app.apply_marquee(
                Point::new(x0, -5.0),
                Point::new(x1, 15.0),
                mode,
                &base,
                None,
            );
            let mut got = app.session.selection.ids().to_vec();
            got.sort();
            got
        };
        let sorted = |mut v: Vec<NodeId>| {
            v.sort();
            v
        };
        app.session.selection.set(vec![a, b]);
        assert_eq!(
            band(&mut app, 15.0, 55.0, MarqueeMode::Toggle),
            sorted(vec![a, c])
        );
        assert_eq!(band(&mut app, -5.0, 12.0, MarqueeMode::Subtract), vec![c]);
        assert_eq!(band(&mut app, -5.0, 12.0, MarqueeMode::Replace), vec![a]);
        assert_eq!(MarqueeMode::from_modifiers(true, true), MarqueeMode::Toggle);
        assert_eq!(
            MarqueeMode::from_modifiers(false, true),
            MarqueeMode::Subtract
        );
        assert_eq!(
            MarqueeMode::from_modifiers(false, false),
            MarqueeMode::Replace
        );
    }

    /// A 100-wide artboard holding rect `a` at x = 0 and rect `b` at x = 150,
    /// past its edge, the board clipping when `clip`.
    fn board_and_two(ctx: &egui::Context, clip: bool) -> (MastikApp, NodeId, NodeId, NodeId) {
        let mut app = MastikApp::headless(ctx);
        let mut ids = IdSource::new(0x5A13);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let board = ids.mint();
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id: board,
                parent: root,
                index: 0,
                kind: NodeKind::Artboard {
                    size: Size::new(100.0, 100.0),
                    corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: Some(Affine::IDENTITY),
                name: None,
            },
            Operation::SetClip { id: board, clip },
        ]))
        .expect("an artboard");
        let a = rect(&mut doc, &mut ids, board, 0);
        let b = ids.mint();
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id: b,
            parent: board,
            index: 1,
            kind: NodeKind::Rect {
                size: Size::new(10.0, 10.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((150.0, 0.0))),
            name: None,
        }]))
        .expect("a rect past the board's edge");
        app.session.adopt_document(doc, None);
        (app, board, a, b)
    }

    /// A band holding a page frame whole takes the frame, not its contents;
    /// one short of its corner takes the contents as before.
    /// flip: `frames_held_whole` answering nothing → fails at "the frame itself".
    #[test]
    fn a_marquee_holding_a_frame_whole_takes_the_frame() {
        let ctx = crate::theme::test_context();
        let (mut app, board, a, _) = board_and_two(&ctx, true);
        let band = |app: &mut MastikApp, end: f64| {
            app.apply_marquee(
                Point::new(-10.0, -10.0),
                Point::new(end, end),
                MarqueeMode::Replace,
                &Default::default(),
                None,
            );
            app.session.selection.ids().to_vec()
        };
        assert_eq!(band(&mut app, 90.0), vec![a], "short of the corner");
        assert_eq!(band(&mut app, 110.0), vec![board], "the frame itself");
    }

    /// A lasso round a page frame's four corners takes the frame; an Alt band
    /// holding the frame whole takes off the layers selected inside it, and a
    /// Shift band toggles them, rather than acting on the frame; with the frame
    /// itself selected, both act on the frame.
    /// flip: `apply_marquee` taking frames whole in every mode → fails at "Alt
    /// takes the layer off"; keeping no frame whole in those modes → fails at
    /// "Alt takes the selected frame off".
    #[test]
    fn a_shift_or_alt_band_round_a_frame_acts_on_its_layers() {
        let ctx = crate::theme::test_context();
        let (mut app, board, a, _) = board_and_two(&ctx, true);
        let ring = [
            Point::new(-10.0, -10.0),
            Point::new(110.0, -10.0),
            Point::new(110.0, 110.0),
            Point::new(-10.0, 110.0),
        ];
        app.apply_marquee(
            ring[0],
            ring[2],
            MarqueeMode::Replace,
            &Default::default(),
            Some(&ring),
        );
        assert_eq!(app.session.selection.ids(), [board], "the lasso's frame");

        let mut base = crate::session::Selection::default();
        base.set(vec![a]);
        let band = |app: &mut MastikApp, mode| {
            app.apply_marquee(
                Point::new(-10.0, -10.0),
                Point::new(110.0, 110.0),
                mode,
                &base,
                None,
            );
            app.session.selection.ids().to_vec()
        };
        assert!(
            band(&mut app, MarqueeMode::Subtract).is_empty(),
            "Alt takes the layer off"
        );
        assert!(
            !band(&mut app, MarqueeMode::Toggle).contains(&board),
            "Shift toggles the layers, not the frame"
        );

        // With the frame itself selected, the band acts on the frame.
        let mut held = crate::session::Selection::default();
        held.set(vec![board]);
        let band = |app: &mut MastikApp, mode| {
            app.apply_marquee(
                Point::new(-10.0, -10.0),
                Point::new(110.0, 110.0),
                mode,
                &held,
                None,
            );
            app.session.selection.ids().to_vec()
        };
        assert!(
            band(&mut app, MarqueeMode::Subtract).is_empty(),
            "Alt takes the selected frame off"
        );
        assert!(
            band(&mut app, MarqueeMode::Toggle).is_empty(),
            "Shift toggles the selected frame, not its layers beside it"
        );
    }

    /// A clipping frame's layer past its edge is neither hit nor marqueed
    /// there; with the clip off it is both, as it shows.
    /// flip: `hit_test` without its `clipped_away` filter → fails at "not hit
    /// where it is clipped"; `apply_marquee` ignoring `clip_box` → fails at
    /// "nor marqueed".
    #[test]
    fn a_layer_a_frame_clips_away_is_neither_hit_nor_marqueed() {
        let ctx = crate::theme::test_context();
        for clip in [true, false] {
            let (mut app, _, _, b) = board_and_two(&ctx, clip);
            let hits = mastik_core::hit_test(
                &app.session.resolved,
                &app.session.doc,
                app.session.page,
                Point::new(155.0, 5.0),
                0.0,
            );
            assert_eq!(
                hits.contains(&b),
                !clip,
                "not hit where it is clipped ({clip})"
            );
            app.apply_marquee(
                Point::new(140.0, -5.0),
                Point::new(170.0, 15.0),
                MarqueeMode::Replace,
                &Default::default(),
                None,
            );
            let got = app.session.selection.ids().to_vec();
            assert_eq!(got.contains(&b), !clip, "nor marqueed ({clip})");
        }
    }

    /// A Shift or Alt band keeps the key layer while it stays selected, as
    /// Shift-click does.
    ///
    /// flip: `apply_marquee` not restoring `base`'s key → fails at "a Shift band
    /// keeps the key".
    #[test]
    fn a_shift_or_alt_marquee_keeps_the_key_layer() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let mut ids = IdSource::new(0x5A13);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let board = ids.mint();
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id: board,
            parent: root,
            index: 0,
            kind: NodeKind::Artboard {
                size: Size::new(200.0, 200.0),
                corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::IDENTITY),
            name: None,
        }]))
        .expect("an artboard");
        // Ten wide, at x = 0, 20 and 40.
        let [a, b, c] = [0, 1, 2].map(|i| rect(&mut doc, &mut ids, board, i));
        app.session.adopt_document(doc, None);
        let band = |app: &mut MastikApp, x0: f64, x1: f64, mode| {
            let base = app.session.selection.clone();
            app.apply_marquee(
                Point::new(x0, -5.0),
                Point::new(x1, 15.0),
                mode,
                &base,
                None,
            );
            app.session.selection.key()
        };
        app.session.selection.set(vec![a, b]);
        app.session.selection.set_key(b);
        assert_eq!(
            band(&mut app, 35.0, 55.0, MarqueeMode::Toggle),
            Some(b),
            "a Shift band keeps the key"
        );
        assert!(app.session.selection.contains(c), "fixture: c added");
        assert_eq!(
            band(&mut app, 35.0, 55.0, MarqueeMode::Subtract),
            Some(b),
            "an Alt band keeps it"
        );
        assert_eq!(
            band(&mut app, 15.0, 25.0, MarqueeMode::Subtract),
            None,
            "until it is the layer taken away"
        );
    }
}

#[cfg(test)]
mod frame_edge_tests {
    //! An occupied frame is picked on its edge from every door (`context-menus.md` §2, C5).

    use super::*;
    use mastik_core::kurbo::Size;
    use mastik_core::{Document, IdSource, Operation, Transaction};

    /// A 200×200 frame at the origin holding one 10×10 rect, so it is occupied.
    fn fixture(ctx: &egui::Context) -> (MastikApp, NodeId, NodeId) {
        let mut app = MastikApp::headless(ctx);
        let mut ids = IdSource::new(0xED9E);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let board = ids.mint();
        let inside = ids.mint();
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id: board,
                parent: root,
                index: 0,
                kind: NodeKind::Artboard {
                    size: Size::new(200.0, 200.0),
                    corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: Some(Affine::IDENTITY),
                name: None,
            },
            Operation::CreateNode {
                id: inside,
                parent: board,
                index: 0,
                kind: NodeKind::Rect {
                    size: Size::new(10.0, 10.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: Some(Affine::translate((90.0, 90.0))),
                name: None,
            },
        ]))
        .expect("a frame with something in it");
        app.session.adopt_document(doc, None);
        (app, board, inside)
    }

    /// An occupied frame's border answers, its middle does not (`pick_leaf` skips it so a
    /// marquee can cross its contents), and its contents win their own pixels.
    /// flip: drop the `!…inflate(-slop)` term → fails at "the middle of a frame is not the frame".
    /// Dropping the `is_occupied_frame` term does not bite: this fixture's frame is occupied.
    #[test]
    fn a_frames_edge_is_pickable_and_its_middle_is_not() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (app, board, inside) = fixture(&ctx);
        assert!(
            app.is_occupied_frame(board),
            "the fixture must reach the state: an *empty* frame is a different rule"
        );
        let slop = app.pick_slop();
        assert!(
            slop > 0.0 && slop < 50.0,
            "the fixture must reach the state: a usable band at this zoom, got {slop}"
        );
        // Wider than a line's pick: six points either side is still the edge, ten in is not.
        let pt = 1.0 / app.points_per_world();
        for (at, what) in [
            (
                Point::new(100.0, 6.0 * pt),
                "six points inside the top border",
            ),
            (Point::new(100.0, -6.0 * pt), "six points outside it"),
        ] {
            assert_eq!(app.frame_edge_at(at), Some(board), "{what} is the edge");
        }
        assert_eq!(
            app.frame_edge_at(Point::new(100.0, 10.0 * pt)),
            None,
            "ten points inside is the interior"
        );

        for (at, what) in [
            (Point::new(100.0, slop / 2.0), "just inside the top border"),
            (Point::new(100.0, -slop / 2.0), "just outside it"),
            (Point::new(slop / 2.0, 100.0), "the left border"),
            (Point::new(200.0 - slop / 2.0, 100.0), "the right border"),
        ] {
            assert_eq!(
                app.frame_edge_at(at),
                Some(board),
                "{what} is the frame's edge"
            );
        }

        assert_eq!(
            app.frame_edge_at(Point::new(100.0, 100.0)),
            None,
            "the middle of a frame is not the frame — which is what `pick_leaf` \
             skipping an occupied frame exists for, and what widening the chain \
             with `selected_frame_at` would have broken"
        );
        assert_eq!(
            app.frame_edge_at(Point::new(-50.0, -50.0)),
            None,
            "and neither is empty canvas well outside it"
        );

        assert_eq!(
            app.pick_leaf(Point::new(95.0, 95.0)),
            Some(inside),
            "control: the rect inside the frame is picked as itself"
        );
    }

    /// The frame edge is reached through the `pick_at_pointer` chain, not just `frame_edge_at`;
    /// the point comes from `to_screen` so `frame_label_at` cannot answer first.
    /// flip: delete the `.or_else(|| self.frame_edge_at(world))` link → fails at "the border is reached through the chain".
    #[test]
    fn a_frames_edge_is_reached_through_the_shipped_chain() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (app, board, inside) = fixture(&ctx);
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
        let slop = app.pick_slop();

        let _ = ctx.run_ui(Default::default(), |ui| {
            let edge = Point::new(100.0, slop / 2.0);
            assert_eq!(
                app.pick_at_pointer(ui, app.to_screen(edge, rect, 1.0), edge, rect, 1.0),
                Some(board),
                "the border is reached through the chain, not just through the \
                 helper"
            );
            let middle = Point::new(150.0, 150.0);
            assert_eq!(
                app.pick_at_pointer(ui, app.to_screen(middle, rect, 1.0), middle, rect, 1.0),
                None,
                "control: the interior is still not the frame, so the link did \
                 not widen into `selected_frame_at`'s answer"
            );
            let over = Point::new(95.0, 95.0);
            assert_eq!(
                app.pick_at_pointer(ui, app.to_screen(over, rect, 1.0), over, rect, 1.0),
                Some(inside),
                "control: contents still win their own pixels"
            );
        });
    }

    /// A locked or hidden frame is not selectable by its border (`Selection::set_one`
    /// filters nothing); each case first asserts the border answers.
    /// flip: delete the lock term, keep `shown_visible` → fails on the locked case only.
    #[test]
    fn a_locked_or_hidden_frames_edge_is_not_pickable() {
        for (what, op) in [
            ("locked", |id| Operation::SetLocked { id, locked: true }),
            ("hidden", |id| Operation::SetVisible { id, visible: false }),
        ] as [(&str, fn(NodeId) -> Operation); 2]
        {
            let ctx = crate::theme::test_context();
            crate::theme::install(&ctx);
            let (mut app, board, _inside) = fixture(&ctx);
            let slop = app.pick_slop();
            let edge = Point::new(100.0, slop / 2.0);
            assert_eq!(
                app.frame_edge_at(edge),
                Some(board),
                "control ({what}): the fixture must reach the band before the \
                 flag is set, or this test passes for the wrong reason"
            );
            app.session
                .commit(Transaction(vec![op(board)]))
                .then_some(())
                .expect("the flag is settable");
            assert_eq!(
                app.frame_edge_at(edge),
                None,
                "a {what} frame is not selectable by its border"
            );
        }
    }

    /// A press on the border grabs the frame as a click selects it, and keeps
    /// `entered_group`; the frame starts unselected, or `selected_frame_at` would answer.
    /// flip: delete the fourth link of `begin_select_drag` → fails at the drag-arm assertion.
    #[test]
    fn a_press_on_a_frames_edge_grabs_it_rather_than_starting_a_marquee() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, board, _inside) = fixture(&ctx);
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
        let slop = app.pick_slop();
        let edge = Point::new(100.0, slop / 2.0);
        assert!(
            !app.session.selection.contains(board),
            "the fixture must reach the state: with the frame already selected, \
             `selected_frame_at` answers and there is nothing to show"
        );
        app.entered_group = Some(board);

        let screen = app.to_screen(edge, rect, 1.0);
        let _ = ctx.run_ui(Default::default(), |ui| {
            app.begin_select_drag(ui, screen, rect, 1.0, &None, false);
        });

        assert!(
            matches!(app.drag, Drag::Move { .. }),
            "a press on the border grabs the frame rather than starting a marquee"
        );
        assert!(
            app.session.selection.contains(board),
            "and selects it, like the click does"
        );
        assert_eq!(
            app.entered_group,
            Some(board),
            "and does not clear the entered group, which only the marquee arm does"
        );
    }

    /// A drag pressed on a layer with Ctrl held draws a marquee, leaving the
    /// layer unselected; without Ctrl the same press moves it.
    /// flip: `begin_select_drag` not reading Ctrl → fails at "a marquee".
    #[test]
    fn a_ctrl_drag_on_a_layer_draws_a_marquee() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, _, inside) = fixture(&ctx);
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
        let screen = app.to_screen(Point::new(95.0, 95.0), rect, 1.0);
        let press = |app: &mut MastikApp, modifiers: egui::Modifiers| {
            app.drag = Drag::None;
            app.session.selection.clear();
            let input = crate::input::with_modifiers(egui::RawInput::default(), modifiers);
            let _ = ctx.run_ui(input, |ui| {
                app.begin_select_drag(ui, screen, rect, 1.0, &None, false);
            });
        };
        press(&mut app, egui::Modifiers::NONE);
        assert!(
            matches!(app.drag, Drag::Move { .. }) && app.session.selection.contains(inside),
            "fixture: a plain press grabs the layer"
        );
        press(&mut app, egui::Modifiers::COMMAND);
        assert!(matches!(app.drag, Drag::Marquee { .. }), "a marquee");
        assert!(app.session.selection.is_empty(), "the layer is not grabbed");
    }

    /// A drag pressed on a layer inside a selected page frame moves the frame,
    /// the layer left unselected.
    /// flip: `begin_select_drag` asking `pick_leaf` before `selected_frame_at`
    /// → fails at "the frame stays the selection".
    #[test]
    fn a_drag_over_a_selected_frames_layer_moves_the_frame() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, board, inside) = fixture(&ctx);
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
        let screen = app.to_screen(Point::new(95.0, 95.0), rect, 1.0);
        assert!(
            app.pick_leaf(Point::new(95.0, 95.0)) == Some(inside),
            "fixture: the press lands on the layer"
        );
        app.session.selection.set_one(board);
        let _ = ctx.run_ui(Default::default(), |ui| {
            app.begin_select_drag(ui, screen, rect, 1.0, &None, false);
        });
        assert!(matches!(app.drag, Drag::Move { .. }), "a move");
        assert_eq!(
            app.session.selection.ids(),
            [board],
            "the frame stays the selection"
        );
    }

    /// A drag pressed on a loose layer painted above a selected page frame grabs
    /// that layer, as the pointer's ring promised, not the frame.
    /// flip: `selected_frame_at` ignoring the leaf under the press → fails at
    /// "the layer above is grabbed".
    #[test]
    fn a_drag_over_a_layer_above_a_selected_frame_grabs_the_layer() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, board, _) = fixture(&ctx);
        let page = app.session.page;
        let above = app.session.ids.mint();
        let top = app.session.doc.get(page).unwrap().children().len();
        assert!(app.session.commit(Transaction(vec![Operation::CreateNode {
            id: above,
            parent: page,
            index: top,
            kind: NodeKind::Rect {
                size: Size::new(20.0, 20.0),
                corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((85.0, 85.0))),
            name: Some("Badge".into()),
        }])));
        assert_eq!(
            app.pick_leaf(Point::new(95.0, 95.0)),
            Some(above),
            "fixture: the press lands on the loose layer"
        );
        app.session.selection.set_one(board);
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
        let screen = app.to_screen(Point::new(95.0, 95.0), rect, 1.0);
        let _ = ctx.run_ui(Default::default(), |ui| {
            app.begin_select_drag(ui, screen, rect, 1.0, &None, false);
        });
        assert_eq!(
            app.session.selection.ids(),
            [above],
            "the layer above is grabbed"
        );
    }

    /// A drag pressed on a selected page frame's empty part, over a layer of
    /// another frame painted beneath it, moves the selected frame.
    /// flip: `selected_frame_at` without its paint-order test → fails at "the
    /// selected frame keeps the press".
    #[test]
    fn a_drag_over_a_layer_beneath_a_selected_frame_keeps_the_frame() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, board, _) = fixture(&ctx);
        let page = app.session.page;
        let (under, hidden) = (app.session.ids.mint(), app.session.ids.mint());
        assert!(app.session.commit(Transaction(vec![
            Operation::CreateNode {
                id: under,
                parent: page,
                index: 0,
                kind: NodeKind::Artboard {
                    size: Size::new(200.0, 200.0),
                    corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: Some(Affine::translate((-100.0, -100.0))),
                name: None,
            },
            Operation::CreateNode {
                id: hidden,
                parent: under,
                index: 0,
                kind: NodeKind::Rect {
                    size: Size::new(20.0, 20.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: Some(Affine::translate((110.0, 110.0))),
                name: None,
            },
        ])));
        assert_eq!(
            app.pick_leaf(Point::new(20.0, 20.0)),
            Some(hidden),
            "fixture: the press lands over the layer beneath"
        );
        app.session.selection.set_one(board);
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
        let screen = app.to_screen(Point::new(20.0, 20.0), rect, 1.0);
        let _ = ctx.run_ui(Default::default(), |ui| {
            app.begin_select_drag(ui, screen, rect, 1.0, &None, false);
        });
        assert_eq!(
            app.session.selection.ids(),
            [board],
            "the selected frame keeps the press"
        );
    }

    /// A press inside the selected slice, over the rect, moves the slice; with the
    /// slice let go the same press passes through to the rect.
    /// flip: `begin_select_drag` without its selected-slice arm → fails at "keeps the slice".
    #[test]
    fn a_press_inside_the_selected_slice_moves_it() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, board, inside) = fixture(&ctx);
        let slice = app.session.ids.mint();
        let tx = tools::create_slice(
            slice,
            board,
            1,
            Affine::IDENTITY,
            Point::new(50.0, 50.0),
            Point::new(150.0, 150.0),
        );
        assert!(app.session.commit(tx), "the slice is cut");
        app.session.selection.set_one(slice);
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
        let screen = app.to_screen(Point::new(95.0, 95.0), rect, 1.0);
        let press = |app: &mut MastikApp| {
            app.drag = Drag::None;
            let _ = ctx.run_ui(Default::default(), |ui| {
                app.begin_select_drag(ui, screen, rect, 1.0, &None, false);
            });
        };

        press(&mut app);
        assert!(matches!(app.drag, Drag::Move { .. }));
        assert_eq!(
            app.session.selection.single(),
            Some(slice),
            "keeps the slice"
        );

        app.session.selection.clear();
        press(&mut app);
        assert_eq!(
            app.session.selection.single(),
            Some(inside),
            "passes through"
        );
    }
}

#[cfg(test)]
mod pointer_allowance_tests {
    //! A pointer allowance is the same number of points at every display scale.
    use crate::app::MastikApp;
    use mastik_core::kurbo::Point;

    /// The pick band measured on screen through `to_screen` (not `pick_slop * points_per_world`,
    /// which is circular) at 100, 125, 150 and 200%, plus the snap tolerance.
    /// flip: `points_per_world` answers `camera.zoom` alone → fails at 125%.
    #[test]
    fn the_pick_band_is_four_points_at_every_display_scale() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        app.session.camera.zoom = 1.0;
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
        for ppp in [1.0_f32, 1.25, 1.5, 2.0] {
            app.canvas_ppp = ppp;
            let slop = app.pick_slop();
            let a = app.to_screen(Point::new(0.0, 0.0), rect, ppp);
            let b = app.to_screen(Point::new(slop, 0.0), rect, ppp);
            let points = (b.x - a.x).abs();
            assert!(
                (points - 4.0).abs() < 1e-3,
                "at {}% the band is {points} points, and it is 4 at every scale",
                ppp * 100.0
            );
            assert_eq!(
                app.snapping(&[]).zoom,
                app.points_per_world(),
                "and snapping's tolerance scale is the same conversion"
            );
        }
    }
}

#[cfg(test)]
mod group_fence_tests {
    use super::*;
    use crate::app::MastikApp;
    use mastik_core::kurbo::Size;
    use mastik_core::{Document, IdSource, Operation, Transaction};

    /// A layer on a card in a row hops between the row's cards and never out of the row;
    /// a loose shape on the page dropped on a card goes in (nothing fences it).
    /// flip: delete the `group_fence` arm of `move_destination` → fails at "onto open page it stays on its card".
    #[test]
    fn a_layer_on_a_card_hops_between_cards_and_never_out_of_the_row() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let mut ids = IdSource::new(0xFE4CE);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let (page, row, a, b, icon, loose) = (
            ids.mint(),
            ids.mint(),
            ids.mint(),
            ids.mint(),
            ids.mint(),
            ids.mint(),
        );
        let create = |id, parent, kind, at: (f64, f64)| Operation::CreateNode {
            id,
            parent,
            index: 0,
            kind,
            transform: Some(Affine::translate(at)),
            name: None,
        };
        let frame = |w, h| NodeKind::Artboard {
            size: Size::new(w, h),
            corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
            corner_smoothing: 0.0,
        };
        let square = || NodeKind::Rect {
            size: Size::new(10.0, 10.0),
            corner_radii: Default::default(),
            corner_smoothing: 0.0,
        };
        doc.apply(&Transaction(vec![
            create(page, root, frame(1000.0, 1000.0), (0.0, 0.0)),
            create(row, page, NodeKind::Group, (0.0, 0.0)),
            create(a, row, frame(100.0, 100.0), (0.0, 0.0)),
            create(b, row, frame(100.0, 100.0), (200.0, 0.0)),
            create(icon, a, square(), (10.0, 10.0)),
            create(loose, page, square(), (600.0, 600.0)),
        ]))
        .expect("the tree");
        app.session.adopt_document(doc, None);

        assert_eq!(
            app.move_destination(icon, Vec2::new(200.0, 0.0)),
            Some(b),
            "to the next card"
        );
        assert_eq!(
            app.move_destination(icon, Vec2::new(500.0, 500.0)),
            None,
            "onto open page it stays on its card"
        );
        assert_eq!(
            app.move_destination(loose, Vec2::new(-390.0, -590.0)),
            Some(b),
            "a loose shape goes into a card in a row"
        );
    }

    /// A frame nudged inside its holder stays there: the moved frame and its contents are
    /// excluded before `frame_covering` takes the topmost.
    /// flip: filter after `frame_covering` → fails at "a nudge keeps it in its set".
    #[test]
    fn a_frame_nudged_inside_its_parent_frame_stays_in_it() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let mut ids = IdSource::new(0xFA5E);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let (set, variant, other) = (ids.mint(), ids.mint(), ids.mint());
        let create = |id, parent, w, at: (f64, f64)| Operation::CreateNode {
            id,
            parent,
            index: 0,
            kind: NodeKind::Artboard {
                size: Size::new(w, w),
                corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate(at)),
            name: None,
        };
        doc.apply(&Transaction(vec![
            create(set, root, 300.0, (0.0, 0.0)),
            create(variant, set, 100.0, (10.0, 10.0)),
            create(other, root, 300.0, (1000.0, 0.0)),
        ]))
        .expect("the tree");
        app.session.adopt_document(doc, None);
        assert_eq!(
            app.move_destination(variant, Vec2::new(4.0, 0.0)),
            None,
            "a nudge keeps it in its set"
        );
        assert_eq!(
            app.move_destination(variant, Vec2::new(0.0, 600.0)),
            Some(root),
            "clear of the set, onto the page"
        );
        assert_eq!(
            app.move_destination(variant, Vec2::new(1100.0, 0.0)),
            Some(other),
            "onto another frame, into it"
        );
    }

    /// Two overlapping sibling frames dragged together both stay on the canvas: every selected
    /// frame is excluded as a drop candidate. An Alt-drag keeps the narrow exclusion.
    /// flip: narrow the moving set to `[id]` in `moving_with` → fails at "stacked: A stays on the canvas".
    #[test]
    fn overlapping_frames_dragged_together_stay_on_the_canvas() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let mut ids = IdSource::new(0xFA5F);
        let root = ids.mint();
        let (a, b) = (ids.mint(), ids.mint());
        let create = |id, w, at: (f64, f64)| Operation::CreateNode {
            id,
            parent: root,
            index: 0,
            kind: NodeKind::Artboard {
                size: Size::new(w, w),
                corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate(at)),
            name: None,
        };
        let delta = Vec2::new(4.0, 0.0);
        for (case, b_side, b_at) in [
            ("stacked", 100.0, (0.0, 0.0)),
            ("small over large", 300.0, (-100.0, -100.0)),
        ] {
            let mut doc = Document::new(root);
            doc.apply(&Transaction(vec![
                create(b, b_side, b_at),
                create(a, 100.0, (0.0, 0.0)),
            ]))
            .expect("the tree");
            app.session.adopt_document(doc, None);
            app.session.selection.set(vec![a, b]);
            assert_eq!(
                app.move_destination(a, delta),
                None,
                "{case}: A stays on the canvas"
            );
            assert_eq!(
                app.move_destination(b, delta),
                None,
                "{case}: B stays on the canvas"
            );
            let tx = app.move_tx(delta);
            app.session.try_commit(tx).expect("the move commits");
            for id in [a, b] {
                assert_eq!(
                    app.session.doc.get(id).and_then(|n| n.parent()),
                    Some(root),
                    "{case}: both frames are still on the canvas"
                );
            }
        }
    }

    /// No drop destination is a frame the component rules refuse (nested main, cycle, a set
    /// of two kinds): the drop passes to the frame beneath.
    /// flip: `covering_that_holds` returns `frame_covering` unfiltered → fails at "a main over a main stays on the canvas".
    /// flip: disable `can_hold`'s set-kind clause → fails at "a group main over a set of frames stays on the canvas".
    #[test]
    fn a_drop_never_lands_where_the_component_rules_refuse_it() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let mut ids = IdSource::new(0xFA60);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let [k, m, v, f, g, gr] = [(); 6].map(|_| ids.mint());
        let node = |id, parent, kind, at: (f64, f64)| Operation::CreateNode {
            id,
            parent,
            index: 0,
            kind,
            transform: Some(Affine::translate(at)),
            name: None,
        };
        let frame = |w| NodeKind::Artboard {
            size: Size::new(w, w),
            corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
            corner_smoothing: 0.0,
        };
        doc.apply(&Transaction(vec![
            node(k, root, frame(200.0), (0.0, 0.0)),
            node(m, root, frame(100.0), (500.0, 0.0)),
            node(v, root, frame(100.0), (0.0, 600.0)),
            node(f, root, frame(100.0), (300.0, 600.0)),
            node(g, root, NodeKind::Group, (900.0, 600.0)),
            node(
                gr,
                g,
                NodeKind::Rect {
                    size: Size::new(100.0, 100.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                (0.0, 0.0),
            ),
        ]))
        .expect("the tree");
        app.session.adopt_document(doc, None);
        for main in [k, m, v, f, g] {
            assert!(
                app.session
                    .commit(Transaction(vec![Operation::SetComponent {
                        id: main,
                        component: true,
                    }]))
            );
        }
        app.session.selection.set_one(m);
        app.duplicate_selection();
        let i = app.session.selection.single().expect("the instance");
        assert_eq!(app.session.doc.get(i).and_then(|n| n.link()), Some(m));
        let at = |app: &MastikApp, id| app.session.resolved.world_bounds(id).unwrap();
        let to =
            Affine::translate((800.0, 0.0)) * Affine::translate(-at(&app, i).origin().to_vec2());
        let placed = to * app.session.doc.get(i).unwrap().transform();
        assert!(
            app.session
                .commit(Transaction(vec![Operation::SetTransform {
                    id: i,
                    transform: placed,
                }]))
        );
        app.session.selection.set_one(v);
        app.combine_as_variants();
        let set = app.session.selection.single().expect("the set");
        assert!(
            mastik_core::variant::is_set(&app.session.doc, set),
            "the fixture's set"
        );

        let onto = |app: &MastikApp, id, target| {
            let (from, to) = (at(app, id), at(app, target));
            Vec2::new(to.x0 - from.x0 + 10.0, to.y0 - from.y0 + 10.0)
        };
        let drop = |app: &mut MastikApp, id, target, case: &str| {
            app.session.selection.set_one(id);
            let tx = app.move_tx(onto(app, id, target));
            app.session
                .try_commit(tx)
                .unwrap_or_else(|e| panic!("{case}: the move commits: {e}"));
        };

        let d = onto(&app, m, k);
        app.session.selection.set_one(m);
        assert_eq!(
            app.move_destination(m, d),
            None,
            "a main over a main stays on the canvas"
        );

        app.session.selection.set_one(i);
        assert_eq!(
            app.move_destination(i, onto(&app, i, m)),
            None,
            "an instance over its own main stays on the canvas"
        );
        drop(&mut app, i, m, "instance into its main");
        assert_eq!(app.session.doc.get(i).unwrap().parent(), Some(root));

        drop(&mut app, m, k, "main over main");
        assert_eq!(app.session.doc.get(m).unwrap().parent(), Some(root));

        app.session.selection.set_one(g);
        let delta = onto(&app, g, set);
        assert_eq!(
            app.move_destination(g, delta),
            None,
            "a group main over a set of frames stays on the canvas"
        );
        assert_eq!(
            app.drops_into_a_set_of_another_kind(delta),
            Some(SET_OF_ANOTHER_KIND),
            "and that drop is the one the release explains"
        );
        drop(&mut app, g, set, "group into a set of frames");
        assert_eq!(app.session.doc.get(g).unwrap().parent(), Some(root));

        app.session.selection.set_one(f);
        let delta = onto(&app, f, set);
        assert_eq!(
            app.move_destination(f, delta),
            Some(set),
            "a frame main over the set goes in"
        );
        assert_eq!(app.drops_into_a_set_of_another_kind(delta), None);
    }

    /// Mains of two kinds dragged together into an empty set both stay out and the release
    /// says why; `f` alone goes in. `holds` asks `variant::takes_together` over the whole moving set.
    /// flip: `set_takes_moving` answers `true` always → fails at "the frame main stays out of an empty set beside a group main".
    #[test]
    fn mains_of_two_kinds_dragged_together_stay_out_of_an_empty_set() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let mut ids = IdSource::new(0xFA61);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let [set, f, g, gr] = [(); 4].map(|_| ids.mint());
        let node = |id, parent, kind, at: (f64, f64)| Operation::CreateNode {
            id,
            parent,
            index: 0,
            kind,
            transform: Some(Affine::translate(at)),
            name: None,
        };
        let frame = |w| NodeKind::Artboard {
            size: Size::new(w, w),
            corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
            corner_smoothing: 0.0,
        };
        doc.apply(&Transaction(vec![
            node(set, root, frame(300.0), (0.0, 0.0)),
            node(f, root, frame(100.0), (500.0, 0.0)),
            node(g, root, NodeKind::Group, (620.0, 0.0)),
            node(
                gr,
                g,
                NodeKind::Rect {
                    size: Size::new(100.0, 100.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                (0.0, 0.0),
            ),
            Operation::SetVariantSet {
                id: set,
                set: Some(Default::default()),
            },
            Operation::SetComponent {
                id: f,
                component: true,
            },
            Operation::SetComponent {
                id: g,
                component: true,
            },
        ]))
        .expect("the tree");
        app.session.adopt_document(doc, None);
        assert!(mastik_core::variant::is_set(&app.session.doc, set));
        assert!(mastik_core::variant::variants(&app.session.doc, set).is_empty());

        let delta = Vec2::new(-490.0, 10.0);
        app.session.selection.set(vec![f, g]);
        assert_eq!(
            app.move_destination(f, delta),
            None,
            "the frame main stays out of an empty set beside a group main"
        );
        assert_eq!(
            app.move_destination(g, delta),
            None,
            "the group main stays out of an empty set beside a frame main"
        );
        assert_eq!(
            app.drops_into_a_set_of_another_kind(delta),
            Some(SET_OF_MIXED_KINDS),
            "and the release says why"
        );
        let tx = app.move_tx(delta);
        app.session.try_commit(tx).expect("the move commits");
        assert!(mastik_core::variant::variants(&app.session.doc, set).is_empty());

        let nudge = Vec2::new(1.0, 0.0);
        app.session.selection.set_one(f);
        assert_eq!(app.move_destination(f, nudge), Some(set));
        assert_eq!(app.drops_into_a_set_of_another_kind(nudge), None);
    }

    /// An occupied card in a row is a click target; an occupied page is skipped so a
    /// marquee can start on its background.
    /// flip: drop the `group_fence` clause from `pick_leaf`'s filter → fails at "the card's background".
    #[test]
    fn a_card_in_a_row_is_clickable_on_its_background_and_a_page_is_not() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let mut ids = IdSource::new(0xBACC);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let (page, row, card, icon) = (ids.mint(), ids.mint(), ids.mint(), ids.mint());
        let create = |id, parent, kind, at: (f64, f64)| Operation::CreateNode {
            id,
            parent,
            index: 0,
            kind,
            transform: Some(Affine::translate(at)),
            name: None,
        };
        doc.apply(&Transaction(vec![
            create(
                page,
                root,
                NodeKind::Artboard {
                    size: Size::new(1000.0, 1000.0),
                    corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                (0.0, 0.0),
            ),
            create(row, page, NodeKind::Group, (0.0, 0.0)),
            create(
                card,
                row,
                NodeKind::Artboard {
                    size: Size::new(100.0, 100.0),
                    corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                (0.0, 0.0),
            ),
            create(
                icon,
                card,
                NodeKind::Rect {
                    size: Size::new(10.0, 10.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                (10.0, 10.0),
            ),
        ]))
        .expect("the tree");
        app.session.adopt_document(doc, None);
        app.session.camera.zoom = 1.0;

        assert_eq!(
            app.pick_leaf(Point::new(15.0, 15.0)),
            Some(icon),
            "the icon"
        );
        assert_eq!(
            app.pick_leaf(Point::new(60.0, 60.0)),
            Some(card),
            "the card's background"
        );
        assert_eq!(
            app.pick_leaf(Point::new(600.0, 600.0)),
            None,
            "the page's background is left to the marquee"
        );
    }
}

#[cfg(test)]
mod flex_drag_tests {
    use super::*;
    use crate::app::MastikApp;
    use mastik_core::container::{AlignItems, Display, Flex};
    use mastik_core::kurbo::Size;
    use mastik_core::{Document, IdSource, Operation, Transaction};

    /// Moving one flex item past its neighbour's centre commits one `Reorder` and no
    /// `SetTransform`; short of it, an empty transaction; well below the frame, it leaves the frame.
    /// flip: delete `move_tx`'s reorder arm → fails at "one reorder" with an empty transaction.
    #[test]
    fn moving_a_flex_item_commits_a_reorder_and_nothing_else() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let mut ids = IdSource::new(0xF1D);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let (frame, a, b, c) = (ids.mint(), ids.mint(), ids.mint(), ids.mint());
        let create = |id, parent, index, kind| Operation::CreateNode {
            id,
            parent,
            index,
            kind,
            transform: None,
            name: None,
        };
        let rect = |w| NodeKind::Rect {
            size: Size::new(w, 30.0),
            corner_radii: Default::default(),
            corner_smoothing: 0.0,
        };
        doc.apply(&Transaction(vec![
            create(
                frame,
                root,
                0,
                NodeKind::Artboard {
                    size: Size::new(400.0, 200.0),
                    corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
            ),
            create(a, frame, 0, rect(40.0)),
            create(b, frame, 1, rect(60.0)),
            create(c, frame, 2, rect(20.0)),
            Operation::SetDisplay {
                id: frame,
                display: Some(Display::Flex(Flex {
                    column_gap: 10.0,
                    padding: [20.0; 4],
                    align_items: AlignItems::Start,
                    ..Default::default()
                })),
            },
        ]))
        .expect("the row");
        app.session.adopt_document(doc, None);

        app.session.selection.set_one(a);
        let tx = app.move_tx(Vec2::new(70.0, 0.0));
        assert!(
            matches!(tx.0.as_slice(), [Operation::Reorder { id, index: 1 }] if *id == a),
            "one reorder: {tx:?}"
        );
        assert!(
            app.move_tx(Vec2::new(20.0, 0.0)).0.is_empty(),
            "short of the neighbour: nothing"
        );

        app.session.selection.set(vec![a, b]);
        let tx = app.move_tx(Vec2::new(70.0, 0.0));
        assert!(
            tx.0.is_empty(),
            "two items dropped short of their neighbour: nothing, and no translation \
             is stored: {tx:?}"
        );

        app.session.selection.set_one(a);
        let tx = app.move_tx(Vec2::new(0.0, 400.0));
        assert!(
            tx.0.iter()
                .any(|op| matches!(op, Operation::Reparent { id, .. } if *id == a)),
            "dragged out of the frame, it leaves: {tx:?}"
        );

        app.session.selection.set_one(a);
        let tx = app
            .move_preview_tx(Vec2::new(70.0, 0.0))
            .expect("a preview");
        assert!(
            tx.0.iter()
                .any(|op| matches!(op, Operation::SetTransform { id, .. } if *id == a))
                && tx
                    .0
                    .iter()
                    .any(|op| matches!(op, Operation::Reorder { .. })),
            "one item: under the hand, and its reorder: {tx:?}"
        );
        app.session.selection.set(vec![a, b]);
        let tx = app
            .move_preview_tx(Vec2::new(70.0, 0.0))
            .expect("a preview");
        assert_eq!(
            tx.0.iter()
                .filter(|op| matches!(op, Operation::SetTransform { .. }))
                .count(),
            2,
            "two items: both under the hand, as a block: {tx:?}"
        );
    }
}

#[cfg(test)]
mod flex_canvas_tests {
    //! The app reads where layout draws a layer: clicks select, snapping measures, and a real
    //! drag through `canvas_ui` reorders the row.

    use super::*;
    use crate::app::MastikApp;
    use mastik_core::container::{AlignItems, Display, Flex};
    use mastik_core::kurbo::Size;
    use mastik_core::{Document, IdSource, Operation, Transaction};

    const RECT: egui::Rect = egui::Rect {
        min: egui::Pos2::ZERO,
        max: egui::Pos2::new(800.0, 600.0),
    };
    const PPP: f32 = 1.0;

    /// A 400 × 200 frame laid out as a row (padding 20, gap 10) of a 40 × 30, a 60 × 30 and a
    /// 20 × 30, all stored at (300, 150). Drawn: `a` at (20, 20)–(60, 50), `b` at (70, 20)–(130, 50).
    fn app_with_a_row(ctx: &egui::Context) -> (MastikApp, NodeId, NodeId, NodeId) {
        let mut app = MastikApp::headless(ctx);
        let mut ids = IdSource::new(0xAE);
        let root = ids.mint();
        let (row, a, b, c) = (ids.mint(), ids.mint(), ids.mint(), ids.mint());
        let rect = |id, index, w| Operation::CreateNode {
            id,
            parent: row,
            index,
            kind: NodeKind::Rect {
                size: Size::new(w, 30.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((300.0, 150.0))),
            name: None,
        };
        let mut doc = Document::new(root);
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id: row,
                parent: root,
                index: 0,
                kind: NodeKind::Artboard {
                    size: Size::new(400.0, 200.0),
                    corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: Some(Affine::IDENTITY),
                name: None,
            },
            rect(a, 0, 40.0),
            rect(b, 1, 60.0),
            rect(c, 2, 20.0),
            Operation::SetDisplay {
                id: row,
                display: Some(Display::Flex(Flex {
                    column_gap: 10.0,
                    padding: [20.0; 4],
                    align_items: AlignItems::Start,
                    ..Default::default()
                })),
            },
        ]))
        .expect("the row");
        app.session.adopt_document(doc, None);
        app.session.camera.center = Point::new(200.0, 100.0);
        app.session.camera.zoom = 1.0;
        // `to_screen` reads the canvas size, which the canvas learns by drawing.
        for _ in 0..2 {
            frame(ctx, &mut app, Vec::new());
        }
        (app, row, a, b)
    }

    /// One canvas frame with `events`, a tenth of a second after the last (egui tells clicks by the clock).
    fn frame(ctx: &egui::Context, app: &mut MastikApp, events: Vec<egui::Event>) {
        let time = ctx.input(|i| i.time) + 0.1;
        let _ = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(RECT),
                time: Some(time),
                events,
                ..Default::default()
            },
            |ui| {
                app.canvas_ui(ui);
            },
        );
    }

    fn button(at: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        }
    }

    /// Press at world `from`, drag to `to` in eight steps, release, each in its own frame.
    fn drag(ctx: &egui::Context, app: &mut MastikApp, from: Point, to: Point) {
        let at = |app: &MastikApp, w: Point| app.to_screen(w, RECT, PPP);
        let start = at(app, from);
        frame(ctx, app, vec![egui::Event::PointerMoved(start)]);
        frame(ctx, app, vec![button(start, true)]);
        for step in 1..=8 {
            let t = step as f64 / 8.0;
            let w = from + (to - from) * t;
            let p = at(app, w);
            frame(ctx, app, vec![egui::Event::PointerMoved(p)]);
        }
        let end = at(app, to);
        frame(ctx, app, vec![button(end, false)]);
        frame(ctx, app, Vec::new());
    }

    /// `drag` with Alt held on every frame from press to release, let go on the frame after.
    fn alt_drag(ctx: &egui::Context, app: &mut MastikApp, from: Point, to: Point) {
        let alt = egui::Modifiers {
            alt: true,
            ..Default::default()
        };
        held_drag(ctx, app, from, to, alt);
    }

    /// A drag from `from` to `to` (world) with `mods` held throughout.
    fn held_drag(
        ctx: &egui::Context,
        app: &mut MastikApp,
        from: Point,
        to: Point,
        mods: egui::Modifiers,
    ) {
        let held = |ctx: &egui::Context, app: &mut MastikApp, events: Vec<egui::Event>| {
            let time = ctx.input(|i| i.time) + 0.1;
            let _ = ctx.run_ui(
                crate::input::with_modifiers(
                    egui::RawInput {
                        screen_rect: Some(RECT),
                        time: Some(time),
                        events,
                        ..Default::default()
                    },
                    mods,
                ),
                |ui| app.canvas_ui(ui),
            );
        };
        let press = |at: egui::Pos2, pressed: bool| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: mods,
        };
        let at = |app: &MastikApp, w: Point| app.to_screen(w, RECT, PPP);
        let start = at(app, from);
        held(ctx, app, vec![egui::Event::PointerMoved(start)]);
        held(ctx, app, vec![press(start, true)]);
        for step in 1..=8 {
            let w = from + (to - from) * (step as f64 / 8.0);
            let p = at(app, w);
            held(ctx, app, vec![egui::Event::PointerMoved(p)]);
        }
        let end = at(app, to);
        held(ctx, app, vec![press(end, false)]);
        frame(
            ctx,
            app,
            vec![egui::Event::ModifiersChanged(egui::Modifiers::NONE)],
        );
    }

    const CTRL: egui::Modifiers = egui::Modifiers {
        alt: false,
        ctrl: true,
        shift: false,
        mac_cmd: false,
        command: true,
    };

    /// The pen armed with a run in flight on open canvas: a corner at (450, 50)
    /// and a smooth anchor at (520, 50) whose handles reach 30 either way.
    fn pen_with_a_run(ctx: &egui::Context) -> MastikApp {
        let (mut app, ..) = app_with_a_row(ctx);
        app.choose_tool(Tool::Pen);
        let page = app.session.page;
        app.pen = Some(crate::preview::PenState {
            parent: page,
            parent_world: Affine::IDENTITY,
            anchors: vec![
                PenAnchor::corner(Point::new(450.0, 50.0)),
                PenAnchor::smooth(Point::new(520.0, 50.0), Vec2::new(30.0, 0.0)),
            ],
            shaping: false,
            editing: None,
        });
        app
    }

    /// With Ctrl held the pen moves its run's anchor and places none.
    /// flip: `pen_input` without the `pen_holds_points` branch → fails at "the run is
    /// still in flight": the press on the first anchor closes the run instead.
    #[test]
    fn ctrl_in_the_pen_moves_an_anchor_of_the_run() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut app = pen_with_a_run(&ctx);
        held_drag(
            &ctx,
            &mut app,
            Point::new(450.0, 50.0),
            Point::new(450.0, 120.0),
            CTRL,
        );
        let pen = app.pen.as_ref().expect("the run is still in flight");
        assert_eq!(pen.anchors.len(), 2, "no anchor placed");
        let at = pen.anchors[0].at;
        assert!(
            (at - Point::new(450.0, 120.0)).hypot() < 0.5,
            "moved: {at:?}"
        );
        assert!(app.drag.is_none(), "the drag ended with the release");
    }

    /// A Ctrl-moved anchor follows a step smaller than the snap distance, rather
    /// than snapping back onto its own last spot; a right-click puts it back.
    /// flip: `pen_point_drag` through `pen_point` (its own anchor a target) →
    /// fails at "follows".
    #[test]
    fn a_ctrl_moved_anchor_follows_a_small_step_and_cancels() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut app = pen_with_a_run(&ctx);
        let start = app.pen.as_ref().unwrap().anchors.clone();
        assert_eq!(start[0].at, Point::new(450.0, 50.0), "the fixture");
        app.drag = Drag::PenPoint {
            index: 0,
            side: None,
            grab: Vec2::ZERO,
            from: start.clone(),
        };
        app.pen_point_drag(Point::new(452.0, 60.0), false);
        let at = app.pen.as_ref().unwrap().anchors[0].at;
        assert_eq!(at, Point::new(452.0, 60.0), "follows");
        assert!(app.cancel_gesture(&ctx));
        let back = app.pen.as_ref().unwrap().anchors[0].at;
        assert_eq!(back, start[0].at, "put back");
    }

    /// With Ctrl held the pen pulls a handle of its run, its pair mirrored.
    #[test]
    fn ctrl_in_the_pen_pulls_a_handle_of_the_run() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut app = pen_with_a_run(&ctx);
        held_drag(
            &ctx,
            &mut app,
            Point::new(550.0, 50.0),
            Point::new(550.0, 100.0),
            CTRL,
        );
        let pen = app.pen.as_ref().expect("in flight");
        let a = pen.anchors[1];
        assert_eq!(pen.anchors.len(), 2, "no anchor placed");
        assert!(
            (a.out - Vec2::new(30.0, 50.0)).hypot() < 0.5,
            "pulled: {a:?}"
        );
        assert!((a.back + a.out).hypot() < 1e-6, "the pair mirrored: {a:?}");
        assert_eq!(a.at, Point::new(520.0, 50.0), "the anchor stays");
    }

    /// Inside a path edit, Ctrl turns the armed pen into point editing: a drag moves
    /// the path's anchor and starts no run.
    /// flip: `node_press` letting the pen claim the press under Ctrl → fails at "no run".
    #[test]
    fn ctrl_in_the_edits_pen_moves_the_paths_point() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut app = pen_with_a_run(&ctx);
        if let Some(pen) = app.pen.as_mut() {
            pen.anchors[1] = PenAnchor::corner(Point::new(520.0, 50.0));
            pen.anchors
                .push(PenAnchor::corner(Point::new(520.0, 150.0)));
        }
        app.finish_pen(false);
        let id = app.session.selection.single().expect("the path");
        app.choose_tool(Tool::Node);
        app.session.selection.set_one(id);
        app.choose_tool(Tool::Pen);
        assert!(app.pen_bias, "fixture: the edit's pen is armed");
        held_drag(
            &ctx,
            &mut app,
            Point::new(520.0, 150.0),
            Point::new(570.0, 150.0),
            CTRL,
        );
        assert!(app.pen.is_none(), "no run");
        // Bounds with the stroke's half width; the drag may land on a snap nearby.
        let b = app.session.resolved.world_bounds(id).expect("placed");
        assert!(b.x1 > 560.0, "the point moved: {b:?}");
    }

    /// An Alt-drag of a main drops an instance of it under the main's own name, as
    /// duplicate and paste do.
    /// flip: `sync_alt_clone` without `settle_copy` → fails at "not a second main".
    #[test]
    fn an_alt_drag_of_a_main_drops_an_instance() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, ..) = app_with_a_row(&ctx);
        let root = app.session.doc.first_page();
        let main = app.session.ids.mint();
        assert!(app.session.commit(Transaction(vec![Operation::CreateNode {
            id: main,
            parent: root,
            index: 1,
            kind: NodeKind::Artboard {
                size: Size::new(50.0, 50.0),
                corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((450.0, 50.0))),
            name: Some("Chip".into()),
        }])));
        app.session.selection.set_one(main);
        app.create_component();
        assert!(app.session.doc.get(main).is_some_and(|n| n.component()));
        alt_drag(
            &ctx,
            &mut app,
            Point::new(475.0, 75.0),
            Point::new(475.0, 175.0),
        );
        let copy = app
            .session
            .selection
            .single()
            .expect("the copy is selected");
        assert_ne!(copy, main, "a copy was made");
        let doc = &app.session.doc;
        let node = doc.get(copy).expect("the copy");
        assert!(!node.component(), "not a second main");
        assert_eq!(
            mastik_core::component::instance_root(doc, copy),
            Some(copy),
            "an instance"
        );
        assert_eq!(node.name(), "Chip", "under the main's name");
    }

    /// An Alt-drag of a main over another main nests the copy there: the copy is
    /// an instance, which a main may hold, not a second main.
    /// flip: `holds` asking `can_hold` about the source main → fails at "inside Card".
    #[test]
    fn an_alt_dragged_mains_copy_may_land_in_another_main() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, ..) = app_with_a_row(&ctx);
        let root = app.session.doc.first_page();
        let (chip, card) = (app.session.ids.mint(), app.session.ids.mint());
        let frame = |id, at: (f64, f64), side: f64, name: &str| Operation::CreateNode {
            id,
            parent: root,
            index: 1,
            kind: NodeKind::Artboard {
                size: Size::new(side, side),
                corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate(at)),
            name: Some(name.into()),
        };
        assert!(app.session.commit(Transaction(vec![
            frame(chip, (450.0, 50.0), 50.0, "Chip"),
            frame(card, (420.0, 200.0), 200.0, "Card"),
        ])));
        for id in [chip, card] {
            app.session.selection.set_one(id);
            app.create_component();
        }
        assert!(
            app.session.doc.get(card).is_some_and(|n| n.component()),
            "the fixture"
        );
        alt_drag(
            &ctx,
            &mut app,
            Point::new(475.0, 75.0),
            Point::new(510.0, 290.0),
        );
        let copy = app.session.selection.single().expect("the copy");
        assert_ne!(copy, chip);
        let parent = app.session.doc.get(copy).and_then(|n| n.parent());
        assert_eq!(parent, Some(card), "inside Card");
    }

    /// A click selects a flex item where it is drawn, and nothing at its stored place.
    #[test]
    fn a_click_selects_a_flex_item_where_it_is_drawn() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, frame_id, a, _b) = app_with_a_row(&ctx);
        let click = |app: &mut MastikApp, w: Point| {
            let p = app.to_screen(w, RECT, PPP);
            frame(&ctx, app, vec![egui::Event::PointerMoved(p)]);
            frame(&ctx, app, vec![button(p, true)]);
            frame(&ctx, app, vec![button(p, false)]);
            frame(&ctx, app, Vec::new());
        };
        click(&mut app, Point::new(40.0, 35.0));
        assert_eq!(app.session.selection.ids(), &[a], "drawn there: selected");
        click(&mut app, Point::new(320.0, 165.0));
        assert!(
            app.session.selection.ids().is_empty(),
            "stored there: nothing — the click is on the frame's empty interior, \
             which an occupied frame does not answer (§15 D22)"
        );
        let _ = frame_id;
    }

    /// A pinned layer is hit where its insets draw it: `b` pinned to the right edge is
    /// drawn at x 340–400, and nothing of it is left in the row's slot.
    #[test]
    fn a_click_selects_a_pinned_layer_where_its_insets_draw_it() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, _frame, _a, b) = app_with_a_row(&ctx);
        app.session.commit(Transaction(vec![Operation::SetInsets {
            id: b,
            insets: mastik_core::Insets {
                right: Some(mastik_core::LengthPct::Px(0.0)),
                ..Default::default()
            },
        }]));
        assert_eq!(
            app.session.resolved.world_bounds(b).map(|r| r.x0),
            Some(340.0),
            "the fixture: pinned to the right edge"
        );
        let click = |app: &mut MastikApp, w: Point| {
            let p = app.to_screen(w, RECT, PPP);
            frame(&ctx, app, vec![egui::Event::PointerMoved(p)]);
            frame(&ctx, app, vec![button(p, true)]);
            frame(&ctx, app, vec![button(p, false)]);
            frame(&ctx, app, Vec::new());
        };
        click(&mut app, Point::new(370.0, 165.0));
        assert_eq!(app.session.selection.ids(), &[b], "where the pin draws it");
        click(&mut app, Point::new(100.0, 35.0));
        assert!(
            app.session.selection.ids().is_empty(),
            "and not in the row's old slot"
        );
    }

    /// `snap::targets` offers a flex item's drawn box, (20, 20)–(60, 50), and nothing at its stored place.
    #[test]
    fn snapping_measures_a_flex_items_drawn_edges() {
        let ctx = crate::theme::test_context();
        let (app, frame_id, a, b) = app_with_a_row(&ctx);
        let doc = &app.session.doc;
        let res = &app.session.resolved;
        let targets = crate::snap::targets(
            doc,
            res,
            app.session.page,
            &[b],
            mastik_core::kurbo::Rect::new(-100.0, -100.0, 600.0, 400.0),
            100,
        );
        assert!(
            targets.contains(&mastik_core::kurbo::Rect::new(20.0, 20.0, 60.0, 50.0)),
            "a's drawn box is a target: {targets:?}"
        );
        assert!(
            !targets.iter().any(|r| r.x0 == 300.0 && r.y0 == 150.0),
            "and nothing where it is stored: {targets:?}"
        );
        let _ = (frame_id, a);
    }

    /// A real drag of `b` left past `a` reorders the row as one undo step, its stored
    /// transform untouched; a preview is up mid-drag.
    /// flip: delete `move_tx`'s reorder arm → fails at "b comes first".
    #[test]
    fn a_real_drag_reorders_the_row() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, frame_id, a, b) = app_with_a_row(&ctx);
        let depth = app.session.history.undo_depth();
        let from = Point::new(100.0, 35.0);
        let to = Point::new(22.0, 35.0);
        let start = app.to_screen(from, RECT, PPP);
        frame(&ctx, &mut app, vec![egui::Event::PointerMoved(start)]);
        frame(&ctx, &mut app, vec![button(start, true)]);
        for step in 1..=8 {
            let w = from + (to - from) * (step as f64 / 8.0);
            let p = app.to_screen(w, RECT, PPP);
            frame(&ctx, &mut app, vec![egui::Event::PointerMoved(p)]);
        }
        assert!(
            app.session.has_gesture_preview(),
            "mid-drag, a preview is up"
        );
        let end = app.to_screen(to, RECT, PPP);
        frame(&ctx, &mut app, vec![button(end, false)]);
        frame(&ctx, &mut app, Vec::new());
        assert_eq!(
            app.session.doc.get(frame_id).unwrap().children()[..2],
            [b, a],
            "b comes first"
        );
        assert_eq!(app.session.history.undo_depth(), depth + 1, "one step");
        assert_eq!(
            app.session.doc.get(b).unwrap().transform(),
            Affine::translate((300.0, 150.0)),
            "and its stored transform is untouched"
        );
    }

    /// A hand drag that ends on the new slot draws the drop outline there: with shape snapping
    /// off and the pixel grid on, the grid rounds the move to (90, 20), the reorder's slot.
    /// flip: `RenderOverrides::landing_of` falls back to the document's transform → fails at "the outline is on the slot".
    #[test]
    fn a_drag_ending_on_the_new_slot_outlines_the_slot() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, _frame_id, a, _b) = app_with_a_row(&ctx);
        // Shape snapping would claim both axes first.
        app.snap_shapes = false;
        assert!(app.snap_grid, "the default this test is about");
        let press = Point::new(40.0, 35.0);
        let start = app.to_screen(press, RECT, PPP);
        frame(&ctx, &mut app, vec![egui::Event::PointerMoved(start)]);
        frame(&ctx, &mut app, vec![button(start, true)]);
        let mut anchor = None;
        for step in 1..=10 {
            let p = app.to_screen(press + Vec2::new(2.0 * step as f64, 0.0), RECT, PPP);
            frame(&ctx, &mut app, vec![egui::Event::PointerMoved(p)]);
            if let crate::preview::Drag::Move { anchor: at } = app.drag {
                anchor = Some(at);
                break;
            }
        }
        let anchor = anchor.expect("the move has begun");
        let to = anchor + Vec2::new(70.3, 0.2);
        for step in 1..=8 {
            let w = anchor + (to - anchor) * (step as f64 / 8.0);
            let p = app.to_screen(w, RECT, PPP);
            frame(&ctx, &mut app, vec![egui::Event::PointerMoved(p)]);
        }
        let (_, _, ov) = app.session.render_inputs();
        let landing = ov
            .landings()
            .iter()
            .find(|(id, _, _)| *id == a)
            .map(|(_, world, _)| world.translation())
            .expect("a reorder under way, so a landing");
        assert_eq!(
            landing,
            mastik_core::kurbo::Vec2::new(90.0, 20.0),
            "the outline is on the slot"
        );
    }

    /// Two selected items dragged past the third reorder as a block, in order, as one undo
    /// step with no stored transform touched.
    /// flip: delete `move_tx`'s block arm → fails at "the pair lands after the third, in order".
    #[test]
    fn two_items_dragged_together_reorder_as_a_block() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, frame_id, a, b) = app_with_a_row(&ctx);
        let third = app.session.doc.get(frame_id).unwrap().children()[2];
        app.session.selection.set(vec![a, b]);
        let depth = app.session.history.undo_depth();
        drag(
            &ctx,
            &mut app,
            Point::new(40.0, 35.0),
            Point::new(160.0, 35.0),
        );
        assert_eq!(
            app.session.doc.get(frame_id).unwrap().children(),
            &[third, a, b],
            "the pair lands after the third, in order"
        );
        assert_eq!(app.session.history.undo_depth(), depth + 1, "one step");
        for id in [a, b] {
            assert_eq!(
                app.session.doc.get(id).unwrap().transform(),
                Affine::translate((300.0, 150.0)),
                "and no stored transform touched"
            );
        }
    }

    /// A real drag in a grid writes the lines of the cell it is dropped on (`3 / auto`,
    /// `2 / auto`), `b` flows back into the first cell, as one undo step.
    /// flip: `flex_reorder_of` asks `build::flex_reorder` → fails at "a lands in column 3, row 2".
    #[test]
    fn a_real_drag_in_a_grid_writes_the_cell_it_lands_in() {
        use mastik_core::container::{GridLines, GridPlacement};
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, a, b) = app_with_a_grid(&ctx);
        let bounds = |app: &MastikApp, id| app.session.resolved.world_bounds(id).unwrap();
        assert_eq!(
            bounds(&app, b).origin(),
            Point::new(100.0, 0.0),
            "the fixture"
        );

        let depth = app.session.history.undo_depth();
        drag(
            &ctx,
            &mut app,
            Point::new(10.0, 10.0),
            Point::new(250.0, 150.0),
        );
        assert_eq!(
            bounds(&app, a).origin(),
            Point::new(200.0, 100.0),
            "a lands in column 3, row 2"
        );
        let item = *app.session.doc.get(a).unwrap().item();
        assert_eq!(
            (item.grid_column.start, item.grid_row.start),
            (GridPlacement::Line(3), GridPlacement::Line(2))
        );
        assert_eq!(item.grid_column.end, GridLines::default().end);
        assert_eq!(bounds(&app, b).origin(), Point::ZERO, "b flows back");
        assert_eq!(app.session.history.undo_depth(), depth + 1, "one step");
        assert_eq!(
            app.session.doc.get(a).unwrap().transform(),
            Affine::translate((300.0, 150.0)),
            "and its stored transform is untouched"
        );
    }

    /// Two items of one grid dragged together move as a block: the release writes both
    /// items' lines (`a` in column 3, `b` in column 4 of row 2) and no transform.
    /// flip: `flex_block_reorder_of` asks `build::flex_reorder_many` → fails at "both written" (empty transaction).
    #[test]
    fn two_grid_items_dragged_together_move_as_a_block() {
        use mastik_core::container::GridPlacement;
        let ctx = crate::theme::test_context();
        let (mut app, a, b) = app_with_a_grid(&ctx);
        app.session.selection.set(vec![a, b]);
        let tx = app.move_tx(Vec2::new(200.0, 100.0));
        assert_eq!(tx.0.len(), 2, "both written: {tx:?}");
        assert!(
            tx.0.iter()
                .all(|op| matches!(op, Operation::SetLayoutItem { .. })),
            "lines, and no transform: {tx:?}"
        );
        app.session.doc.apply(&tx).expect("applies");
        let start = |id| {
            let item = *app.session.doc.get(id).unwrap().item();
            (item.grid_column.start, item.grid_row.start)
        };
        assert_eq!(start(a), (GridPlacement::Line(3), GridPlacement::Line(2)));
        assert_eq!(start(b), (GridPlacement::Line(4), GridPlacement::Line(2)));
    }

    /// A 400 × 200 frame as a four-by-two grid of 100 × 100 cells holding two 20 × 20 rects:
    /// `a` drawn at (0, 0) and `b` at (100, 0), both stored at (300, 150).
    fn app_with_a_grid(ctx: &egui::Context) -> (MastikApp, NodeId, NodeId) {
        use mastik_core::container::{Grid, Track, TrackBreadth, TrackSize};
        let mut app = MastikApp::headless(ctx);
        let mut ids = IdSource::new(0xBA);
        let root = ids.mint();
        let (grid, a, b) = (ids.mint(), ids.mint(), ids.mint());
        let rect = |id, index| Operation::CreateNode {
            id,
            parent: grid,
            index,
            kind: NodeKind::Rect {
                size: Size::new(20.0, 20.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((300.0, 150.0))),
            name: None,
        };
        let cell = || Track::Size(TrackSize::Breadth(TrackBreadth::Px(100.0)));
        let mut doc = Document::new(root);
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id: grid,
                parent: root,
                index: 0,
                kind: NodeKind::Artboard {
                    size: Size::new(400.0, 200.0),
                    corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: Some(Affine::IDENTITY),
                name: None,
            },
            rect(a, 0),
            rect(b, 1),
            Operation::SetDisplay {
                id: grid,
                display: Some(Display::Grid(Grid {
                    columns: vec![cell(), cell(), cell(), cell()],
                    rows: vec![cell(), cell()],
                    ..Default::default()
                })),
            },
        ]))
        .expect("the grid");
        app.session.adopt_document(doc, None);
        app.session.camera.center = Point::new(200.0, 100.0);
        app.session.camera.zoom = 1.0;
        for _ in 0..2 {
            frame(ctx, &mut app, Vec::new());
        }
        (app, a, b)
    }

    /// A themed context; one per `held` drag, since a second press with the button down starts nothing.
    fn fresh() -> egui::Context {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        ctx
    }

    /// Press at world `from` and drag to `to` in eight steps, button still down; returns the last step's shapes.
    fn held(
        ctx: &egui::Context,
        app: &mut MastikApp,
        from: Point,
        to: Point,
    ) -> Vec<egui::epaint::ClippedShape> {
        let start = app.to_screen(from, RECT, PPP);
        frame(ctx, app, vec![egui::Event::PointerMoved(start)]);
        frame(ctx, app, vec![button(start, true)]);
        let mut shapes = Vec::new();
        for step in 1..=8 {
            let p = app.to_screen(from + (to - from) * (step as f64 / 8.0), RECT, PPP);
            let time = ctx.input(|i| i.time) + 0.1;
            shapes = ctx
                .run_ui(
                    egui::RawInput {
                        screen_rect: Some(RECT),
                        time: Some(time),
                        events: vec![egui::Event::PointerMoved(p)],
                        ..Default::default()
                    },
                    |ui| app.canvas_ui(ui),
                )
                .shapes;
        }
        shapes
    }

    /// The screen box of the landing outline in `shapes` (`draw_flex_landing`'s 1.5-wide
    /// `SELECT` dashes), or `None`.
    fn landing_outline(shapes: &[egui::epaint::ClippedShape]) -> Option<egui::Rect> {
        shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                egui::Shape::LineSegment { points, stroke }
                    if stroke.color == color::SELECT && stroke.width == 1.5 =>
                {
                    Some(egui::Rect::from_two_pos(points[0], points[1]))
                }
                _ => None,
            })
            .reduce(|a, b| a.union(b))
    }

    /// Whether `outline` is the world box `x0, y0, x1, y1` on screen.
    fn outlines(app: &MastikApp, outline: Option<egui::Rect>, [x0, y0, x1, y1]: [f64; 4]) -> bool {
        let want = egui::Rect::from_two_pos(
            app.to_screen(Point::new(x0, y0), RECT, PPP),
            app.to_screen(Point::new(x1, y1), RECT, PPP),
        );
        outline.is_some_and(|o| {
            (o.min - want.min).length() < 0.01 && (o.max - want.max).length() < 0.01
        })
    }

    /// The canvas outlines the slot of an item staying in its row, (90, 20)–(130, 50), and
    /// nothing for one leaving its frame, though the preview records a landing for it.
    /// flip: `draw_flex_landing` outlines every landing, `flex_reorder_of`'s gate dropped → fails at "nothing for an item leaving its frame".
    #[test]
    fn the_landing_outline_is_drawn_for_a_reorder_and_not_for_a_departure() {
        let ctx = fresh();
        let (mut app, _row, _a, _b) = app_with_a_row(&ctx);
        let shapes = held(
            &ctx,
            &mut app,
            Point::new(40.0, 35.0),
            Point::new(125.0, 35.0),
        );
        assert!(
            outlines(&app, landing_outline(&shapes), [90.0, 20.0, 130.0, 50.0]),
            "a's slot after b: {:?}",
            landing_outline(&shapes)
        );

        let ctx = fresh();
        let (mut app, _row, a, _b) = app_with_a_row(&ctx);
        let shapes = held(
            &ctx,
            &mut app,
            Point::new(40.0, 35.0),
            Point::new(520.0, 35.0),
        );
        let (_, _, ov) = app.session.render_inputs();
        assert!(
            ov.landings().iter().any(|(id, _, _)| *id == a),
            "the fixture: the preview still lays a out in the row"
        );
        assert_eq!(
            landing_outline(&shapes),
            None,
            "nothing for an item leaving its frame"
        );
    }

    /// A block of items draws no landing outline in a flex row or a grid, and one grid
    /// item outlines its cell, (200, 100)–(220, 120) for column 3, row 2.
    /// flip: the one above's → fails here at "no outline for a flex block".
    #[test]
    fn a_block_draws_no_landing_outline_and_a_grid_item_its_cell() {
        let ctx = fresh();
        let (mut app, _a, _b) = app_with_a_grid(&ctx);
        let shapes = held(
            &ctx,
            &mut app,
            Point::new(10.0, 10.0),
            Point::new(250.0, 150.0),
        );
        assert!(
            outlines(&app, landing_outline(&shapes), [200.0, 100.0, 220.0, 120.0]),
            "a's cell: {:?}",
            landing_outline(&shapes)
        );

        let ctx = fresh();
        let (mut app, _row, a, b) = app_with_a_row(&ctx);
        app.session.selection.set(vec![a, b]);
        let shapes = held(
            &ctx,
            &mut app,
            Point::new(40.0, 35.0),
            Point::new(160.0, 35.0),
        );
        assert!(app.session.has_gesture_preview(), "the fixture: a drag");
        assert_eq!(
            landing_outline(&shapes),
            None,
            "no outline for a flex block"
        );

        let ctx = fresh();
        let (mut app, a, b) = app_with_a_grid(&ctx);
        app.session.selection.set(vec![a, b]);
        let shapes = held(
            &ctx,
            &mut app,
            Point::new(10.0, 10.0),
            Point::new(250.0, 150.0),
        );
        assert!(app.session.has_gesture_preview(), "the fixture: a drag");
        assert_eq!(landing_outline(&shapes), None, "and none for a grid block");
    }

    /// A mixed selection's move leaves the in-flow item in its slot and moves the free
    /// layer, in the preview and in the commit (`stays_in_flow`).
    /// flip: `stays_in_flow` answers `false` → fails at "the preview leaves a in its slot".
    /// flip: disable `move_tx`'s own `stays_in_flow` arm → fails at "and so does the commit".
    #[test]
    fn a_mixed_selection_moves_the_free_layer_and_keeps_the_item_in_flow() {
        let ctx = fresh();
        let (mut app, row, a, _b) = app_with_a_row(&ctx);
        let free = NodeId::from_wire("ae:99").expect("an id past the row's");
        app.session.commit(Transaction(vec![Operation::CreateNode {
            id: free,
            parent: app.session.doc.first_page(),
            index: 1,
            kind: NodeKind::Rect {
                size: Size::new(20.0, 20.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((500.0, 300.0))),
            name: None,
        }]));
        app.session.selection.set(vec![a, free]);
        let delta = Vec2::new(30.0, 0.0);
        let moved = |tx: &Transaction| -> Vec<NodeId> {
            tx.0.iter()
                .filter_map(|op| match op {
                    Operation::SetTransform { id, .. } => Some(*id),
                    _ => None,
                })
                .collect()
        };
        let preview = app.move_preview_tx(delta).expect("a preview");
        assert_eq!(
            moved(&preview),
            vec![free],
            "the preview leaves a in its slot"
        );
        let tx = app.move_tx(delta);
        assert_eq!(moved(&tx), vec![free], "and so does the commit");
        app.session.commit(tx);
        assert_eq!(
            app.session.doc.get(free).unwrap().transform(),
            Affine::translate((530.0, 300.0))
        );
        assert_eq!(app.session.doc.get(row).unwrap().children()[0], a);
        assert_eq!(
            app.session.resolved.world_bounds(a).unwrap().origin(),
            Point::new(20.0, 20.0),
            "a drawn in its slot"
        );
        assert_eq!(
            app.session.doc.get(a).unwrap().transform(),
            Affine::translate((300.0, 150.0))
        );
    }

    /// A laid group resized by its handle through the canvas sets its box (`120px` ×
    /// `60px`), laid out from the same top-left with its rects unscaled, as one undo step.
    /// flip: delete `resize_layer`'s `laid_group` routing → fails at "the preview follows the handle".
    #[test]
    fn a_laid_group_resized_through_the_canvas_sets_its_box() {
        use mastik_core::container::Dimension;
        let ctx = fresh();
        let mut app = MastikApp::headless(&ctx);
        let mut ids = IdSource::new(0xAF);
        let root = ids.mint();
        let (group, a, b) = (ids.mint(), ids.mint(), ids.mint());
        let square = |id, index| Operation::CreateNode {
            id,
            parent: group,
            index,
            kind: NodeKind::Rect {
                size: Size::new(20.0, 20.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: None,
        };
        let mut doc = Document::new(root);
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id: group,
                parent: root,
                index: 0,
                kind: NodeKind::Group,
                transform: Some(Affine::translate((100.0, 100.0))),
                name: None,
            },
            square(a, 0),
            square(b, 1),
            Operation::SetDisplay {
                id: group,
                display: Some(Display::Flex(Flex {
                    column_gap: 10.0,
                    padding: [5.0; 4],
                    ..Default::default()
                })),
            },
        ]))
        .expect("the group");
        app.session.adopt_document(doc, None);
        app.session.camera.center = Point::new(200.0, 100.0);
        app.session.camera.zoom = 1.0;
        app.session.selection.set(vec![group]);
        for _ in 0..2 {
            frame(&ctx, &mut app, Vec::new());
        }
        assert_eq!(
            app.session.resolved.world_bounds(group),
            Some(mastik_core::kurbo::Rect::new(100.0, 100.0, 160.0, 130.0)),
            "the fixture hugs"
        );
        let depth = app.session.history.undo_depth();
        let (from, to) = (Point::new(160.0, 130.0), Point::new(220.0, 160.0));
        let start = app.to_screen(from, RECT, PPP);
        frame(&ctx, &mut app, vec![egui::Event::PointerMoved(start)]);
        frame(&ctx, &mut app, vec![button(start, true)]);
        for step in 1..=8 {
            let w = from + (to - from) * (step as f64 / 8.0);
            let p = app.to_screen(w, RECT, PPP);
            frame(&ctx, &mut app, vec![egui::Event::PointerMoved(p)]);
        }
        let seen = app.session.preview_world_bounds(group).expect("previewed");
        assert_eq!(
            (seen.x0, seen.y0, seen.x1, seen.y1),
            (100.0, 100.0, 220.0, 160.0),
            "the preview follows the handle"
        );
        let end = app.to_screen(to, RECT, PPP);
        frame(&ctx, &mut app, vec![button(end, false)]);
        frame(&ctx, &mut app, Vec::new());
        let item = *app.session.doc.get(group).unwrap().item();
        assert_eq!(
            (item.width, item.height),
            (Dimension::Px(120.0), Dimension::Px(60.0)),
            "the box"
        );
        assert_eq!(
            app.session.resolved.world_bounds(group),
            Some(mastik_core::kurbo::Rect::new(100.0, 100.0, 220.0, 160.0)),
            "laid out at it, from the same top-left"
        );
        let NodeKind::Rect { size, .. } = app.session.doc.get(a).unwrap().kind() else {
            panic!("a rect");
        };
        assert_eq!(*size, Size::new(20.0, 20.0), "the rects unscaled");
        assert_eq!(app.session.history.undo_depth(), depth + 1, "one step");
    }

    /// A block in a grid whose rows overflow its frame moves whole while the pointer is in
    /// the frame; the half-area rule alone would have `b` leaving by its box.
    /// flip: drop `move_destination`'s pointer test → fails at "b stays in the grid".
    /// flip: `finish_drag` builds the commit with the drag already cleared → same assertion.
    #[test]
    fn a_block_whose_rows_overflow_the_frame_moves_whole() {
        use mastik_core::container::{Grid, GridPlacement};
        let ctx = fresh();
        let mut app = MastikApp::headless(&ctx);
        let mut ids = IdSource::new(0xB0);
        let root = ids.mint();
        let grid = ids.mint();
        let items: Vec<NodeId> = (0..4).map(|_| ids.mint()).collect();
        let mut ops = vec![Operation::CreateNode {
            id: grid,
            parent: root,
            index: 0,
            kind: NodeKind::Artboard {
                size: Size::new(300.0, 200.0),
                corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::IDENTITY),
            name: None,
        }];
        for (index, id) in items.iter().enumerate() {
            ops.push(Operation::CreateNode {
                id: *id,
                parent: grid,
                index,
                kind: NodeKind::Rect {
                    size: Size::new(20.0, 150.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            });
        }
        ops.push(Operation::SetDisplay {
            id: grid,
            display: Some(Display::Grid(Grid {
                columns: mastik_core::container::parse_tracks("1fr 1fr 1fr").unwrap(),
                ..Default::default()
            })),
        });
        let mut doc = Document::new(root);
        doc.apply(&Transaction(ops)).expect("the grid");
        app.session.adopt_document(doc, None);
        app.session.camera.center = Point::new(150.0, 150.0);
        app.session.camera.zoom = 1.0;
        for _ in 0..2 {
            frame(&ctx, &mut app, Vec::new());
        }
        let (a, b) = (items[0], items[3]);
        let bounds = |app: &MastikApp, id| app.session.resolved.world_bounds(id).unwrap();
        assert_eq!(
            bounds(&app, b).y0,
            150.0,
            "the fixture: b in row 2, mostly clipped"
        );
        app.session.selection.set(vec![a, b]);
        drag(
            &ctx,
            &mut app,
            Point::new(10.0, 75.0),
            Point::new(125.0, 95.0),
        );
        assert_eq!(
            app.session.doc.get(b).unwrap().parent(),
            Some(grid),
            "b stays in the grid"
        );
        for id in [a, b] {
            assert_eq!(
                app.session.doc.get(id).unwrap().item().grid_column.start,
                GridPlacement::Line(2),
                "both in column 2"
            );
        }
        assert_eq!(bounds(&app, a).origin(), Point::new(100.0, 0.0));
        assert_eq!(bounds(&app, b).origin(), Point::new(100.0, 150.0));
    }

    /// A headless app over `ops` on a fresh document, camera at `centre`, zoom 1, settled.
    fn canvas_over(
        ctx: &egui::Context,
        root: NodeId,
        ops: Vec<Operation>,
        centre: Point,
    ) -> MastikApp {
        let mut app = MastikApp::headless(ctx);
        let mut doc = Document::new(root);
        doc.apply(&Transaction(ops)).expect("the fixture");
        app.session.adopt_document(doc, None);
        app.session.camera.center = centre;
        app.session.camera.zoom = 1.0;
        for _ in 0..2 {
            frame(ctx, &mut app, Vec::new());
        }
        app
    }

    fn rect_op(id: NodeId, parent: NodeId, index: usize, w: f64, h: f64) -> Operation {
        Operation::CreateNode {
            id,
            parent,
            index,
            kind: NodeKind::Rect {
                size: Size::new(w, h),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: None,
        }
    }

    fn frame_op(id: NodeId, parent: NodeId, index: usize, w: f64, h: f64, at: Affine) -> Operation {
        Operation::CreateNode {
            id,
            parent,
            index,
            kind: NodeKind::Artboard {
                size: Size::new(w, h),
                corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(at),
            name: None,
        }
    }

    /// An in-flow item dragged over a frame in its own container drops into it, though
    /// the pointer over the card is also in the row.
    /// flip: delete the nested-frame arm → fails at "into the card".
    #[test]
    fn an_in_flow_item_drops_into_a_frame_in_its_own_row() {
        let ctx = fresh();
        let mut ids = IdSource::new(0xBA);
        let (root, row, card, badge) = (ids.mint(), ids.mint(), ids.mint(), ids.mint());
        let mut app = canvas_over(
            &ctx,
            root,
            vec![
                frame_op(row, root, 0, 400.0, 200.0, Affine::IDENTITY),
                frame_op(card, row, 0, 150.0, 150.0, Affine::IDENTITY),
                rect_op(badge, row, 1, 30.0, 30.0),
                Operation::SetDisplay {
                    id: row,
                    display: Some(Display::Flex(Flex {
                        column_gap: 10.0,
                        padding: [20.0; 4],
                        align_items: AlignItems::Start,
                        ..Default::default()
                    })),
                },
            ],
            Point::new(200.0, 100.0),
        );
        let at = app.session.resolved.world_bounds(badge).unwrap();
        assert_eq!(at.origin(), Point::new(180.0, 20.0), "the fixture");
        app.session.selection.set(vec![badge]);
        drag(
            &ctx,
            &mut app,
            Point::new(195.0, 35.0),
            Point::new(95.0, 95.0),
        );
        assert_eq!(
            app.session.doc.get(badge).unwrap().parent(),
            Some(card),
            "into the card"
        );
    }

    /// An item pressed on the part that overflows its container stays in it for a small
    /// drag (the pointer was never in the container); dragged clear of the frame it leaves.
    /// The row does not clip, or the overflow pressed would be hidden and not hit.
    /// flip: delete the pressed-outside clause → fails at "b stays".
    #[test]
    fn an_overflowing_item_pressed_outside_its_container_stays_for_a_nudge() {
        let ctx = fresh();
        let mut ids = IdSource::new(0xBB);
        let (root, row, a, b) = (ids.mint(), ids.mint(), ids.mint(), ids.mint());
        let build = |ctx: &egui::Context| {
            canvas_over(
                ctx,
                root,
                vec![
                    frame_op(row, root, 0, 200.0, 100.0, Affine::IDENTITY),
                    Operation::SetClip {
                        id: row,
                        clip: false,
                    },
                    rect_op(a, row, 0, 150.0, 30.0),
                    rect_op(b, row, 1, 150.0, 30.0),
                    Operation::SetDisplay {
                        id: row,
                        display: Some(Display::Flex(Flex {
                            align_items: AlignItems::Start,
                            ..Default::default()
                        })),
                    },
                ],
                Point::new(150.0, 100.0),
            )
        };
        let mut app = build(&ctx);
        assert_eq!(
            app.session.resolved.world_bounds(b).unwrap().x0,
            150.0,
            "the fixture: b overflows"
        );
        app.session.selection.set(vec![b]);
        drag(
            &ctx,
            &mut app,
            Point::new(250.0, 15.0),
            Point::new(250.0, 35.0),
        );
        assert_eq!(
            app.session.doc.get(b).unwrap().parent(),
            Some(row),
            "b stays"
        );

        let ctx = fresh();
        let mut app = build(&ctx);
        app.session.selection.set(vec![b]);
        drag(
            &ctx,
            &mut app,
            Point::new(250.0, 15.0),
            Point::new(250.0, 215.0),
        );
        assert_eq!(
            app.session.doc.get(b).unwrap().parent(),
            Some(root),
            "the control: dragged clear of the frame, it leaves"
        );
    }

    /// A rotated container answers for its turned box: (138, 1) is inside the upright
    /// bounds but outside the box, so not in the container.
    /// flip: `pointer_in` asks the upright world bounds → fails at "the corner outside the turned box is not in the container".
    #[test]
    fn a_rotated_container_answers_for_its_turned_box() {
        let ctx = fresh();
        let mut ids = IdSource::new(0xBC);
        let (root, row, a) = (ids.mint(), ids.mint(), ids.mint());
        let turned = Affine::rotate(std::f64::consts::FRAC_PI_4);
        let build = |ctx: &egui::Context| {
            canvas_over(
                ctx,
                root,
                vec![
                    frame_op(row, root, 0, 200.0, 100.0, turned),
                    rect_op(a, row, 0, 20.0, 20.0),
                    Operation::SetDisplay {
                        id: row,
                        display: Some(Display::Flex(Flex {
                            padding: [10.0; 4],
                            align_items: AlignItems::Start,
                            ..Default::default()
                        })),
                    },
                ],
                Point::new(0.0, 100.0),
            )
        };
        let press = turned * Point::new(20.0, 20.0);
        let inside = turned * Point::new(100.0, 50.0);
        let corner = Point::new(138.0, 1.0);
        assert!(
            !mastik_core::kurbo::Rect::new(0.0, 0.0, 200.0, 100.0)
                .contains(turned.inverse() * corner),
            "the fixture: the corner is outside the turned box"
        );
        let mut app = build(&ctx);
        app.session.selection.set(vec![a]);
        drag(&ctx, &mut app, press, inside);
        assert_eq!(app.session.doc.get(a).unwrap().parent(), Some(row), "kept");

        // Asked directly: move snapping adjusts a drag's delta, so a drag cannot hit an exact point.
        assert!(
            !app.pointer_in(row, corner),
            "the corner outside the turned box is not in the container"
        );
        assert!(app.pointer_in(row, inside), "the inside is");

        // A 20 × 10 box at (120, 0) is inside the upright bounds but past the turned top edge, y = x.
        // flip: `box_meets` answers from the upright bounds → fails at "a box past the turned edge does not meet it".
        let past = mastik_core::kurbo::Rect::new(120.0, 0.0, 140.0, 10.0);
        assert!(
            app.session
                .resolved
                .world_bounds(row)
                .unwrap()
                .overlaps(past),
            "the fixture: inside the upright bounds"
        );
        assert!(
            !app.box_meets(row, past),
            "a box past the turned edge does not meet it"
        );
        assert!(
            app.box_meets(row, mastik_core::kurbo::Rect::new(60.0, 80.0, 70.0, 90.0)),
            "a box inside it does"
        );
        assert!(
            app.box_meets(
                row,
                mastik_core::kurbo::Rect::new(-200.0, -200.0, 400.0, 400.0)
            ),
            "and one around it all"
        );
    }

    /// A 200 × 100 row at the origin holding two 50 × 30 rects, `a` then `b`; `a` selected.
    fn two_in_a_row(ctx: &egui::Context, seed: u64) -> (MastikApp, NodeId, NodeId, NodeId, NodeId) {
        let mut ids = IdSource::new(seed);
        let (root, row, a, b) = (ids.mint(), ids.mint(), ids.mint(), ids.mint());
        let mut app = canvas_over(
            ctx,
            root,
            vec![
                frame_op(row, root, 0, 200.0, 100.0, Affine::IDENTITY),
                rect_op(a, row, 0, 50.0, 30.0),
                rect_op(b, row, 1, 50.0, 30.0),
                Operation::SetDisplay {
                    id: row,
                    display: Some(Display::Flex(Flex {
                        align_items: AlignItems::Start,
                        ..Default::default()
                    })),
                },
            ],
            Point::new(100.0, 100.0),
        );
        app.session.selection.set(vec![a]);
        (app, root, row, a, b)
    }

    /// A lone in-flow item pressed inside its container leaves it when the pointer does,
    /// and stays while the pointer is in.
    /// flip: `pointer_in` answers `true` always → fails at "dragged clear, it leaves".
    #[test]
    fn a_lone_item_pressed_inside_leaves_when_the_pointer_does() {
        let ctx = fresh();
        let (mut app, _root, row, a, b) = two_in_a_row(&ctx, 0xBD);
        drag(
            &ctx,
            &mut app,
            Point::new(25.0, 15.0),
            Point::new(25.0, 60.0),
        );
        assert_eq!(
            app.session.doc.get(row).unwrap().children(),
            &[a, b],
            "pointer inside: it stays, first"
        );

        let ctx = fresh();
        let (mut app, root, _row, a, _b) = two_in_a_row(&ctx, 0xBD);
        drag(
            &ctx,
            &mut app,
            Point::new(25.0, 15.0),
            Point::new(100.0, 250.0),
        );
        assert_eq!(
            app.session.doc.get(a).unwrap().parent(),
            Some(root),
            "dragged clear, it leaves"
        );
    }

    /// An Alt-drag of an in-flow item leaves the original in its slot, the copy where a move would go.
    /// flip: `clone_tx` places every copy in its source's parent → fails at "the original keeps its slot".
    #[test]
    fn an_alt_drag_copies_an_in_flow_item_where_a_move_would_put_it() {
        let ctx = fresh();
        let (mut app, root, row, a, b) = two_in_a_row(&ctx, 0xBE);
        alt_drag(
            &ctx,
            &mut app,
            Point::new(25.0, 15.0),
            Point::new(25.0, 60.0),
        );
        let children = app.session.doc.get(row).unwrap().children().to_vec();
        assert_eq!(children.len(), 3, "a copy in the row: {children:?}");
        assert_eq!(
            (children[0], children[2]),
            (a, b),
            "the copy just after a, a in its slot"
        );
        assert_eq!(
            app.session.doc.get(root).unwrap().children(),
            &[row],
            "nothing on the root"
        );

        let ctx = fresh();
        let (mut app, root, row, a, b) = two_in_a_row(&ctx, 0xBE);
        alt_drag(
            &ctx,
            &mut app,
            Point::new(25.0, 15.0),
            Point::new(100.0, 250.0),
        );
        assert_eq!(
            app.session.doc.get(row).unwrap().children(),
            &[a, b],
            "the original keeps its slot"
        );
        assert_eq!(
            app.session.doc.get(root).unwrap().children().len(),
            2,
            "the copy dragged clear lands on the root"
        );
    }

    /// An Alt-drag's copy kept in a grid is auto-placed into the next cell on release
    /// (drawn from x 100, not where it was dropped), since a ghost is not in the layout's tree.
    /// flip: force `clone_tx`'s insert index to 0 → fails at "a first".
    #[test]
    fn an_alt_drag_copy_kept_in_a_grid_is_laid_into_a_cell_on_release() {
        let ctx = fresh();
        let mut ids = IdSource::new(0xBF);
        let (root, grid, a) = (ids.mint(), ids.mint(), ids.mint());
        let mut app = canvas_over(
            &ctx,
            root,
            vec![
                frame_op(grid, root, 0, 300.0, 100.0, Affine::IDENTITY),
                rect_op(a, grid, 0, 40.0, 40.0),
                Operation::SetDisplay {
                    id: grid,
                    display: Some(Display::Grid(mastik_core::container::Grid {
                        columns: mastik_core::container::parse_tracks("100px 100px 100px").unwrap(),
                        ..Default::default()
                    })),
                },
            ],
            Point::new(150.0, 50.0),
        );
        app.session.selection.set(vec![a]);
        alt_drag(
            &ctx,
            &mut app,
            Point::new(20.0, 20.0),
            Point::new(40.0, 30.0),
        );
        let children = app.session.doc.get(grid).unwrap().children().to_vec();
        assert_eq!(children.len(), 2, "the copy in the grid: {children:?}");
        assert_eq!(children[0], a, "a first");
        let copy = children[1];
        let at = app.session.resolved.world_bounds(copy).unwrap();
        assert_eq!(
            (at.x0, at.y0),
            (100.0, 0.0),
            "auto-placed after a, in the second cell"
        );
        assert_eq!(
            app.session.resolved.world_bounds(a).unwrap().x0,
            0.0,
            "a where it was"
        );
    }
}

#[cfg(test)]
mod string_binding_session_tests {
    //! A text bound to a string variable, edited on the canvas: the session opens on the
    //! string drawn, closing it unedited keeps the binding, typing detaches it.

    use super::*;
    use mastik_core::{Cell, Mode, VarKind, Variable};

    /// A text holding *Hello*, its content bound to `copy/cta` (*Sign in*).
    fn app_with_bound_text(ctx: &egui::Context) -> (MastikApp, NodeId) {
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(1);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let (text, mode, var) = (ids.mint(), ids.mint_mode(), ids.mint_var());
        let parts = crate::fonts::FontService::default_text_parts();
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id: text,
                parent: root,
                index: 0,
                kind: NodeKind::Text {
                    content: "Hello".into(),
                    style: Box::new(parts.style),
                    spans: parts.spans,
                    para_spans: parts.para_spans,
                    paragraph: parts.paragraph,
                    block: parts.block,
                    sizing: parts.sizing,
                    on_path: None,
                    on_path_flip: false,
                    on_path_offset: 0.0,
                },
                transform: Some(Affine::translate((400.0, 400.0))),
                name: None,
            },
            Operation::AddMode {
                collection: mastik_core::variable::CollectionId::FIRST,
                mode: Mode {
                    id: mode,
                    name: "Mode 1".into(),
                },
                index: 0,
                cells: vec![],
            },
            Operation::AddVariable {
                var: Variable {
                    id: var,
                    name: "copy/cta".into(),
                    kind: VarKind::String,
                    cells: [(mode, Cell::String("Sign in".into()))].into(),
                    scope: None,
                    origin: None,
                    forked: None,
                    description: String::new(),
                },
            },
        ]))
        .expect("build the fixture");
        app.session.adopt_document(doc, None);
        app.session.selection.set_one(text);
        app.canvas_px = (800, 600);
        let key = crate::panels::binding::FieldKey::Content { id: text };
        app.bind_field(key, var);
        assert_eq!(app.field_var(key), Some(var), "bound through the app");
        (app, text)
    }

    /// The session opens on the string drawn and leaves the binding alone if nothing is
    /// typed; typing detaches it to what was typed.
    /// flip: `begin_edit_text` reads the stored kind (`doc.get(id)`) → fails at "the editor holds the bound string".
    #[test]
    fn a_session_on_a_bound_text_edits_what_it_draws() {
        let ctx = crate::theme::test_context();
        let (mut app, text) = app_with_bound_text(&ctx);
        app.begin_edit_text(Some(text), None);
        assert_eq!(
            app.text.as_ref().map(|s| s.editor.content().to_string()),
            Some("Sign in".to_string()),
            "the editor holds the bound string"
        );
        app.finish_text_edit();
        assert!(
            app.session.doc.get(text).unwrap().text_vars()[0].is_some(),
            "closed unedited, still bound"
        );

        app.begin_edit_text(Some(text), None);
        if let Some(s) = app.text.as_mut() {
            s.editor.select_all();
            s.editor.insert("Log in");
        }
        app.finish_text_edit();
        let n = app.session.doc.get(text).unwrap();
        let NodeKind::Text { content, .. } = n.kind() else {
            unreachable!()
        };
        assert_eq!(
            (content.as_str(), n.text_vars()[0]),
            ("Log in", None),
            "typing detaches the content to what was typed"
        );
    }
}

#[cfg(test)]
mod bound_resize_tests {
    //! A resize handle dragged over a bound W detaches it and says so: a real drag through
    //! `canvas_ui`, `keep_size_bindings` cutting the binding, the floating status naming the variable.

    use super::*;
    use crate::app::MastikApp;
    use mastik_core::kurbo::Size;
    use mastik_core::{Cell, Document, IdSource, Mode, Operation, Transaction, VarKind, Variable};

    const RECT: egui::Rect = egui::Rect {
        min: egui::Pos2::ZERO,
        max: egui::Pos2::new(800.0, 600.0),
    };
    const PPP: f32 = 1.0;

    fn frame(ctx: &egui::Context, app: &mut MastikApp, events: Vec<egui::Event>) {
        let time = ctx.input(|i| i.time) + 0.1;
        let _ = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(RECT),
                time: Some(time),
                events,
                ..Default::default()
            },
            |ui| app.canvas_ui(ui),
        );
    }

    fn button(at: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        }
    }

    /// A 100 × 60 rect with W bound to `size/w` (100), dragged by its right handle, detaches W and says so.
    /// flip: `variables_detached` reads from propagate's mark to the end → fails at "and said so".
    #[test]
    fn dragging_a_bound_width_detaches_it_and_says_so() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut app = MastikApp::headless(&ctx);
        let mut ids = IdSource::new(0x2E8A);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let (id, mode, var) = (ids.mint(), ids.mint_mode(), ids.mint_var());
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id,
                parent: root,
                index: 0,
                kind: NodeKind::Rect {
                    size: Size::new(100.0, 60.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            },
            Operation::AddMode {
                collection: mastik_core::variable::CollectionId::FIRST,
                mode: Mode {
                    id: mode,
                    name: "Mode 1".into(),
                },
                index: 0,
                cells: vec![],
            },
            Operation::AddVariable {
                var: Variable {
                    id: var,
                    name: "size/w".into(),
                    kind: VarKind::Number,
                    cells: [(mode, Cell::Number(100.0))].into(),
                    scope: None,
                    origin: None,
                    forked: None,
                    description: String::new(),
                },
            },
        ]))
        .expect("a rect and a number variable");
        let bind = mastik_core::build::bind_size_ops(&doc, id, [Some(var), None]);
        doc.apply(&Transaction(bind)).expect("W bound");
        app.session.adopt_document(doc, None);
        app.session.selection.set_one(id);
        app.session.camera.center = Point::new(50.0, 30.0);
        app.session.camera.zoom = 1.0;
        for _ in 0..2 {
            frame(&ctx, &mut app, Vec::new());
        }
        assert_eq!(app.session.doc.get(id).unwrap().size_vars()[0], Some(var));

        let at = |app: &MastikApp, w: Point| app.to_screen(w, RECT, PPP);
        let (from, to) = (Point::new(100.0, 30.0), Point::new(140.0, 30.0));
        let start = at(&app, from);
        frame(&ctx, &mut app, vec![egui::Event::PointerMoved(start)]);
        frame(&ctx, &mut app, vec![button(start, true)]);
        for step in 1..=8 {
            let p = at(&app, from + (to - from) * (step as f64 / 8.0));
            frame(&ctx, &mut app, vec![egui::Event::PointerMoved(p)]);
        }
        let end = at(&app, to);
        frame(&ctx, &mut app, vec![button(end, false)]);
        frame(&ctx, &mut app, Vec::new());

        let doc = &app.session.doc;
        let w = match doc.get(id).unwrap().kind() {
            NodeKind::Rect { size, .. } => size.width,
            _ => unreachable!("a rect"),
        };
        assert!((w - 140.0).abs() < 1e-6, "resized to 140, got {w}");
        assert_eq!(doc.get(id).unwrap().size_vars()[0], None, "W detached");
        assert_eq!(app.session.status().text, "Detached size/w", "and said so");
    }
}

#[cfg(test)]
mod join_and_grid_snap_tests {
    use crate::app::MastikApp;
    use mastik_core::kurbo::{Affine, BezPath, Point};
    use mastik_core::{IdSource, NodeKind, Operation, Transaction};

    fn line(from: (f64, f64), to: (f64, f64)) -> NodeKind {
        let mut path = BezPath::new();
        path.move_to(from);
        path.line_to(to);
        NodeKind::Path {
            path,
            corner_radii: Vec::new(),
            corner_smoothing: 0.0,
            mirror: mastik_core::symmetry::PathMirror::NONE,
        }
    }

    /// *Join paths* folds the second layer into the key layer, splicing the two ends
    /// that sit nearest — here A's end and B's end, so B runs backwards into A — and
    /// keeps the world positions though the layers sit at different origins.
    /// flip: `join_layers_subject` taking the first pair of ends instead of the
    /// nearest → fails at the anchor order.
    #[test]
    fn join_paths_splices_the_nearest_ends_into_the_key_layer() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let mut ids = IdSource::new(0x701);
        let root = app.session.doc.first_page();
        let [a, b] = [(); 2].map(|_| ids.mint());
        let make = |id, kind, at: (f64, f64)| Operation::CreateNode {
            id,
            parent: root,
            index: 0,
            kind,
            transform: Some(Affine::translate(at)),
            name: None,
        };
        assert!(app.session.commit(Transaction(vec![
            make(a, line((0.0, 0.0), (10.0, 0.0)), (0.0, 0.0)),
            // World (30, 0) → (20, 0): its end sits nearest A's end at (10, 0).
            make(b, line((10.0, 0.0), (0.0, 0.0)), (20.0, 0.0)),
        ])));
        app.session.selection.set(vec![a, b]);
        app.session.selection.set_key(a);
        assert!(app.session.commit(Transaction(vec![Operation::SetLocked {
            id: b,
            locked: true,
        }])));
        assert_eq!(
            app.join_layers_subject().err(),
            Some("One of these paths is locked"),
            "the other one's lock is named"
        );
        assert!(app.session.commit(Transaction(vec![Operation::SetLocked {
            id: b,
            locked: false,
        }])));
        assert!(app.join_layers_subject().is_ok());
        app.join_layers();
        assert!(app.session.doc.get(b).is_none(), "b folded in");
        let NodeKind::Path { path, .. } = app.session.doc.get(a).unwrap().kind() else {
            panic!("a is still a path");
        };
        let xs: Vec<f64> = path
            .elements()
            .iter()
            .filter_map(|el| el.end_point())
            .map(|p: Point| p.x)
            .collect();
        assert_eq!(xs, [0.0, 10.0, 20.0, 30.0], "one run, in order: {path:?}");
    }

    /// A shown layout grid's track edges join the guide snap source, in world space,
    /// and leave it while grids are hidden or the frame is the thing moving.
    /// flip: `snapping` leaving `layout_grid_lines` out of `guides` → fails at "snaps".
    #[test]
    fn a_shown_layout_grid_is_snapped_to() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let mut ids = IdSource::new(0x702);
        let root = app.session.doc.first_page();
        let frame = ids.mint();
        let mut grid = mastik_core::LayoutGrid::new(mastik_core::GridAxis::Columns);
        grid.count = 2;
        grid.gutter = 20.0;
        grid.margin = 10.0;
        grid.align = mastik_core::GridAlign::Stretch;
        assert!(app.session.commit(Transaction(vec![
            Operation::CreateNode {
                id: frame,
                parent: root,
                index: 0,
                kind: NodeKind::Artboard {
                    size: mastik_core::kurbo::Size::new(200.0, 200.0),
                    corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: Some(Affine::translate((100.0, 0.0))),
                name: None,
            },
            Operation::SetLayoutGrids {
                id: frame,
                grids: mastik_core::keyed_by_position([grid]),
            },
        ])));
        app.show_layout_grids = true;
        app.snap_guides = true;
        let xs = app.snapping(&[]).guides.x;
        for x in [110.0, 190.0, 210.0, 290.0] {
            assert!(
                xs.iter().any(|v| (v - x).abs() < 1e-9),
                "snaps to {x}: {xs:?}"
            );
        }
        assert!(
            app.snapping(&[frame]).guides.x.is_empty(),
            "not while it moves"
        );
        // A quarter turn keeps the lines on the axes, swapped: its columns pin ys.
        let turned = ids.mint();
        assert!(app.session.commit(Transaction(vec![
            Operation::CreateNode {
                id: turned,
                parent: root,
                index: 1,
                kind: NodeKind::Artboard {
                    size: mastik_core::kurbo::Size::new(200.0, 200.0),
                    corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: Some(
                    Affine::translate((1000.0, 0.0)) * Affine::rotate(std::f64::consts::FRAC_PI_2)
                ),
                name: None,
            },
            Operation::SetLayoutGrids {
                id: turned,
                grids: mastik_core::keyed_by_position([grid]),
            },
        ])));
        let ys = app.snapping(&[frame]).guides.y;
        for y in [10.0, 90.0, 110.0, 190.0] {
            assert!(
                ys.iter().any(|v| (v - y).abs() < 1e-9),
                "snaps to y {y}: {ys:?}"
            );
        }
        app.show_layout_grids = false;
        assert!(app.snapping(&[]).guides.x.is_empty(), "not while hidden");
    }

    /// A frame whose W is bound draws its grid on the bound width, and the snap
    /// lines are the drawn edges, not the stored literal 0's.
    ///
    /// flip: `layout_grid_lines` reading the stored kind → fails at "snaps to the
    /// drawn edge".
    #[test]
    fn a_layout_grid_snaps_on_the_box_it_is_drawn_on() {
        use mastik_core::variable::{Cell, Mode, VarKind, Variable};
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let mut ids = IdSource::new(0x703);
        let root = app.session.doc.first_page();
        let (frame, mode, var) = (ids.mint(), ids.mint_mode(), ids.mint_var());
        let mut grid = mastik_core::LayoutGrid::new(mastik_core::GridAxis::Columns);
        grid.count = 2;
        grid.gutter = 20.0;
        grid.margin = 10.0;
        grid.align = mastik_core::GridAlign::Stretch;
        assert!(app.session.commit(Transaction(vec![
            Operation::CreateNode {
                id: frame,
                parent: root,
                index: 0,
                kind: NodeKind::Artboard {
                    size: mastik_core::kurbo::Size::new(200.0, 200.0),
                    corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: Some(Affine::translate((100.0, 0.0))),
                name: None,
            },
            Operation::SetLayoutGrids {
                id: frame,
                grids: mastik_core::keyed_by_position([grid]),
            },
            Operation::AddMode {
                collection: mastik_core::variable::CollectionId::FIRST,
                mode: Mode {
                    id: mode,
                    name: "Mode 1".into(),
                },
                index: 0,
                cells: vec![],
            },
            Operation::AddVariable {
                var: Variable {
                    id: var,
                    name: "size/w".into(),
                    kind: VarKind::Number,
                    cells: [(mode, Cell::Number(300.0))].into(),
                    scope: None,
                    origin: None,
                    forked: None,
                    description: String::new(),
                },
            },
        ])));
        let bind = mastik_core::build::bind_size_ops(&app.session.doc, frame, [Some(var), None]);
        assert!(app.session.commit(Transaction(bind)), "W bound");
        app.show_layout_grids = true;
        app.snap_guides = true;
        let xs = app.snapping(&[]).guides.x;
        // 300 wide: columns of 130 at 10 and 160.
        for x in [110.0, 240.0, 260.0, 390.0] {
            assert!(
                xs.iter().any(|v| (v - x).abs() < 1e-9),
                "snaps to the drawn edge {x}: {xs:?}"
            );
        }
    }
}

#[cfg(test)]
mod bound_default_span_tests {
    //! A run equal to a bound default's drawn value is a value of its own: the editor
    //! and the Type card keep span lists against the literal (`variable::span_defaults`).

    use super::*;
    use crate::app::MastikApp;
    use crate::panels::TypeSubject;
    use mastik_core::typography::{CharAttr, CharAttrKind};
    use mastik_core::{Cell, Document, IdSource, Mode, Operation, Transaction, VarKind, Variable};

    /// "foo bar" in a Dark frame, its size bound to a variable reading 16 in Light
    /// and 24 in Dark, and "foo" pinned to 24 by a run of its own.
    fn app_with_a_pinned_run(ctx: &egui::Context) -> (MastikApp, NodeId) {
        crate::theme::install(ctx);
        let mut app = MastikApp::headless(ctx);
        let mut ids = IdSource::new(1);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let (frame, text) = (ids.mint(), ids.mint());
        let (light, dark, size) = (ids.mint_mode(), ids.mint_mode(), ids.mint_var());
        let parts = crate::fonts::FontService::default_text_parts();
        let mode = |id, name: &str| Mode {
            id,
            name: name.into(),
        };
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id: frame,
                parent: root,
                index: 0,
                kind: NodeKind::Artboard {
                    size: mastik_core::kurbo::Size::new(400.0, 200.0),
                    corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            },
            Operation::CreateNode {
                id: text,
                parent: frame,
                index: 0,
                kind: NodeKind::Text {
                    content: "foo bar".into(),
                    style: Box::new(parts.style),
                    spans: parts.spans,
                    para_spans: parts.para_spans,
                    paragraph: parts.paragraph,
                    block: parts.block,
                    sizing: parts.sizing,
                    on_path: None,
                    on_path_flip: false,
                    on_path_offset: 0.0,
                },
                transform: None,
                name: None,
            },
            Operation::AddMode {
                collection: mastik_core::variable::CollectionId::FIRST,
                mode: mode(light, "Light"),
                index: 0,
                cells: vec![],
            },
            Operation::AddMode {
                collection: mastik_core::variable::CollectionId::FIRST,
                mode: mode(dark, "Dark"),
                index: 1,
                cells: vec![],
            },
            Operation::AddVariable {
                var: Variable {
                    id: size,
                    name: "type/size".into(),
                    kind: VarKind::Number,
                    cells: [(light, Cell::Number(16.0)), (dark, Cell::Number(24.0))].into(),
                    scope: None,
                    origin: None,
                    forked: None,
                    description: String::new(),
                },
            },
            Operation::SetModes {
                id: frame,
                modes: vec![dark],
            },
        ]))
        .expect("the fixture");
        let mut vars = [None; 7];
        vars[mastik_core::variable::TEXT_SIZE] = Some(size);
        doc.apply(&Transaction(mastik_core::bind_text_ops(&doc, text, vars)))
            .expect("the bound size");
        let NodeKind::Text { style, spans, .. } = doc.get(text).unwrap().kind() else {
            unreachable!()
        };
        let mut spans = spans.clone();
        spans.set(0..3, CharAttr::Size(24.0), style);
        doc.apply(&Transaction(vec![Operation::SetTextSpans {
            id: text,
            spans,
        }]))
        .expect("the pinned run");
        app.session.adopt_document(doc, None);
        app.session.selection.set_one(text);
        app.canvas_px = (800, 600);
        (app, text)
    }

    /// The stored size of the character at `byte`: a run's, else the literal.
    fn stored_size(app: &MastikApp, id: NodeId, byte: usize) -> CharAttr {
        let NodeKind::Text { style, spans, .. } = app.session.doc.get(id).unwrap().kind() else {
            unreachable!()
        };
        spans.resolve(style, byte).get(CharAttrKind::Size)
    }

    /// **A keystroke and a whole-node write keep a run equal to a bound default's
    /// drawn value**: "foo" stays 24 when Dark draws the default at 24 too.
    ///
    /// flip: `begin_edit_text` not calling `keep_spans_against` → fails at *"a
    /// keystroke"*; `one_char_attrs_tx` clearing against the drawn style → fails
    /// at *"an italic toggle"*.
    #[test]
    fn a_run_equal_to_a_bound_default_survives_an_edit() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_a_pinned_run(&ctx);
        assert_eq!(
            stored_size(&app, id, 1),
            CharAttr::Size(24.0),
            "fixture: pinned"
        );

        app.begin_edit_text(Some(id), None);
        if let Some(s) = app.text.as_mut() {
            s.editor.move_right(false, false);
            s.editor.insert("!");
        }
        app.finish_text_edit();
        assert_eq!(
            stored_size(&app, id, 1),
            CharAttr::Size(24.0),
            "a keystroke"
        );

        let subject = TypeSubject::of(&app, id).expect("a subject");
        app.toggle_face(&subject, false);
        assert_eq!(
            TypeSubject::of(&app, id).map(|s| s.style.italic),
            Some(true),
            "fixture: italic"
        );
        assert_eq!(
            stored_size(&app, id, 1),
            CharAttr::Size(24.0),
            "an italic toggle"
        );
    }
}

/// The hover outline under a floating area.
#[cfg(test)]
mod hover_under_area_tests {
    use crate::app::MastikApp;
    use eframe::egui;
    use mastik_core::kurbo::{Affine, Size};
    use mastik_core::{Document, IdSource, NodeKind, Operation, Transaction};

    /// No layer is hovered through an area, even within egui's interaction radius
    /// of the area's edge, where egui still reports the canvas widget as hovered.
    /// A point well off the area must hover the layer, or the fixture hovers nothing.
    ///
    /// flip: `hover_target` without its `layer_id_at` test → fails at "beside the
    /// area's edge".
    #[test]
    fn no_layer_is_hovered_through_an_areas_edge() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut app = MastikApp::headless(&ctx);
        let mut ids = IdSource::new(0x40);
        let root = ids.mint();
        let rect = ids.mint();
        let mut doc = Document::new(root);
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id: rect,
            parent: root,
            index: 0,
            kind: NodeKind::Rect {
                size: Size::new(20000.0, 20000.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((-10000.0, -10000.0))),
            name: None,
        }]))
        .expect("one rect under everything");
        app.session.adopt_document(doc, None);

        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let card = egui::Rect::from_min_size(egui::pos2(200.0, 200.0), egui::vec2(200.0, 200.0));
        let hover_at = |app: &MastikApp, p: egui::Pos2| {
            let mut got = None;
            for _ in 0..3 {
                let _ = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        events: vec![egui::Event::PointerMoved(p)],
                        ..Default::default()
                    },
                    |ui| {
                        let resp = ui.interact(
                            screen,
                            egui::Id::unique("canvas"),
                            egui::Sense::click_and_drag(),
                        );
                        egui::Area::new(egui::Id::unique("card"))
                            .order(egui::Order::Foreground)
                            .fixed_pos(card.min)
                            .show(ui.ctx(), |ui| {
                                ui.allocate_exact_size(card.size(), egui::Sense::hover());
                            });
                        got = app.hover_target(ui, screen, 1.0, &resp);
                    },
                );
            }
            got
        };

        assert_eq!(
            hover_at(&app, egui::pos2(100.0, 100.0)),
            Some(rect),
            "off the area the layer is hovered"
        );
        assert_eq!(
            hover_at(&app, egui::pos2(card.right() - 2.0, card.center().y)),
            None,
            "beside the area's edge"
        );
    }
}

#[cfg(test)]
mod pixel_preview_tests {
    use super::*;

    /// At 100% or below there is nothing to enlarge.
    #[test]
    fn pixel_preview_is_off_at_100_percent_and_below() {
        for zoom in [0.25, 1.0] {
            let camera = Camera {
                center: Point::new(13.3, 7.7),
                zoom,
            };
            assert!(pixel_preview(&camera, (800, 600)).is_none(), "{zoom}");
        }
    }

    /// Zoomed in off the unit grid, the preview draws whole units one to a texel
    /// from the unit at the view's corner, and enlarges that texture so each texel
    /// covers exactly its unit on the canvas, covering the whole canvas; a pan keeps
    /// the texture's size, so it can move the last frame.
    ///
    /// flip: `pixel_preview` taking the view's corner unfloored → fails at "whole
    /// units from the corner"; sizing by `ceil(x1) - floor(x0)` → fails at "a pan
    /// keeps the size".
    #[test]
    fn pixel_preview_draws_whole_units_and_lays_them_on_their_place() {
        let mut camera = Camera {
            center: Point::new(100.37, -40.81),
            zoom: 6.5,
        };
        let px = (801, 603);
        let view = camera.viewport(px).view;
        let (one, size, placed) = pixel_preview(&camera, px).expect("on above 100%");
        let drawn = one.viewport(size);
        assert_eq!(drawn.pixel_size, size);
        let units = KRect::new(
            view.x0.floor(),
            view.y0.floor(),
            view.x0.floor() + f64::from(size.0),
            view.y0.floor() + f64::from(size.1),
        );
        assert_eq!(drawn.view, units, "whole units from the corner");
        // Each world unit lands where the camera itself would draw it.
        let device = |w: f64, from: f64| (w - from) * camera.zoom;
        assert_eq!(placed.x0, device(units.x0, view.x0));
        assert_eq!(placed.y1, device(units.y1, view.y0));
        assert!((placed.width() - units.width() * camera.zoom).abs() < 1e-9);
        assert!(
            placed.x0 <= 0.0
                && placed.y0 <= 0.0
                && placed.x1 >= f64::from(px.0)
                && placed.y1 >= f64::from(px.1),
            "covers the canvas: {placed:?}"
        );

        // Slide across a unit in small steps: the size never changes.
        for step in 1..40 {
            camera.center.x += 0.05 * f64::from(step);
            let (_, moved, _) = pixel_preview(&camera, px).expect("on");
            assert_eq!(moved, size, "a pan keeps the size, at step {step}");
        }
    }
}

#[cfg(test)]
mod pinch_tests {
    use super::*;

    const SIZE: egui::Vec2 = egui::vec2(400.0, 300.0);

    /// One frame of `wheel_input` alone, over a canvas-shaped response.
    fn frame(ctx: &egui::Context, app: &mut MastikApp, events: Vec<egui::Event>) {
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, SIZE);
        let _ = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(rect),
                events,
                ..Default::default()
            },
            |ui| {
                let resp =
                    ui.interact(rect, egui::Id::unique("pinch-canvas"), egui::Sense::hover());
                app.wheel_input(ui, &resp, rect, 1.0);
            },
        );
    }

    /// A trackpad pinch zooms the canvas by its factor around the point under the
    /// cursor, and a frame without one leaves the zoom alone.
    ///
    /// flip: `wheel_input` dropping its `pinch_zoom` factor → fails at "a pinch
    /// zooms in by its factor".
    #[test]
    fn a_pinch_zooms_the_canvas_around_the_cursor() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut app = MastikApp::headless(&ctx);
        app.canvas_px = (SIZE.x as u32, SIZE.y as u32);
        let at = egui::pos2(300.0, 90.0);
        for _ in 0..3 {
            frame(&ctx, &mut app, vec![egui::Event::PointerMoved(at)]);
        }
        let anchor = Vec2::new(f64::from(at.x), f64::from(at.y));
        let zoom = app.session.camera.zoom;
        let under = app.session.camera.screen_to_world(anchor, app.canvas_px);

        frame(&ctx, &mut app, vec![egui::Event::Zoom(1.5)]);
        assert!(
            (app.session.camera.zoom / zoom - 1.5).abs() < 1e-6,
            "a pinch zooms in by its factor: {} from {zoom}",
            app.session.camera.zoom
        );
        let after = app.session.camera.world_to_screen(under, app.canvas_px);
        // Within the device pixel per axis that the camera's rounded corner allows.
        assert!(
            (after - anchor).hypot() < 2.0_f64.sqrt(),
            "around the cursor: {after:?} vs {anchor:?}"
        );

        let zoomed = app.session.camera.zoom;
        frame(&ctx, &mut app, Vec::new());
        assert_eq!(app.session.camera.zoom, zoomed, "and no pinch, no zoom");
    }

    /// One whole canvas frame, closed as the app closes one.
    fn canvas_frame(ctx: &egui::Context, app: &mut MastikApp, events: Vec<egui::Event>) {
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, SIZE);
        let _ = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(rect),
                events,
                ..Default::default()
            },
            |ui| app.canvas_ui(ui),
        );
        if !ctx.input(|i| i.pointer.any_down()) {
            app.end_released_gestures();
        }
    }

    /// One finger's touch event, and for finger 0 the mouse events egui-winit
    /// emulates from it.
    fn finger(id: u64, phase: egui::TouchPhase, pos: egui::Pos2) -> Vec<egui::Event> {
        let mut out = vec![egui::Event::Touch {
            device_id: egui::TouchDeviceId(1),
            id: egui::TouchId(id),
            phase,
            pos,
            force: None,
        }];
        if id == 0 {
            let button = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            match phase {
                egui::TouchPhase::Start => {
                    out.extend([egui::Event::PointerMoved(pos), button(true)])
                }
                egui::TouchPhase::Move => out.push(egui::Event::PointerMoved(pos)),
                egui::TouchPhase::End => out.extend([button(false), egui::Event::PointerGone]),
                egui::TouchPhase::Cancel => out.push(egui::Event::PointerGone),
            }
        }
        out
    }

    /// A selected 100 × 60 rect at the origin, and where its centre is on screen.
    fn app_with_rect(ctx: &egui::Context) -> (MastikApp, NodeId, egui::Pos2) {
        use mastik_core::{Document, Operation, Transaction};
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(0x7C4);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let id = ids.mint();
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id,
            parent: root,
            index: 0,
            kind: NodeKind::Rect {
                size: mastik_core::kurbo::Size::new(100.0, 60.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: None,
        }]))
        .expect("a rect");
        app.session.adopt_document(doc, None);
        app.session.selection.set_one(id);
        app.canvas_px = (SIZE.x as u32, SIZE.y as u32);
        app.session.camera.zoom = 1.0;
        app.session.camera.center = Point::new(50.0, 30.0);
        let c = app
            .session
            .camera
            .world_to_screen(Point::new(50.0, 30.0), app.canvas_px);
        (app, id, egui::pos2(c.x as f32, c.y as f32))
    }

    /// A two-finger touch whose first finger has started a gesture — a move on the
    /// layer, a marquee off it — zooms instead: the gesture is abandoned, the
    /// fingers zoom, and lifting them commits, clicks and selects nothing.
    ///
    /// flip: `pinch_zoom` without the touch factor → fails at "the pinch zooms";
    /// `canvas_ui` not abandoning the press when the pinch begins → fails at "the
    /// first finger's gesture is abandoned".
    #[test]
    fn a_two_finger_touch_pinches_instead_of_dragging() {
        use egui::TouchPhase::{End, Move, Start};
        for on_layer in [true, false] {
            let ctx = crate::theme::test_context();
            crate::theme::install(&ctx);
            let (mut app, id, centre) = app_with_rect(&ctx);
            let before = app.session.doc.get(id).unwrap().clone();
            let zoom = app.session.camera.zoom;
            let p0 = match on_layer {
                true => centre,
                false => centre + egui::vec2(120.0, 80.0),
            };
            for _ in 0..3 {
                canvas_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(p0)]);
            }
            canvas_frame(&ctx, &mut app, finger(0, Start, p0));
            for k in 1..=6 {
                let p = p0 + egui::vec2(4.0 * k as f32, 0.0);
                canvas_frame(&ctx, &mut app, finger(0, Move, p));
            }
            assert!(
                !app.drag.is_none() || app.session.has_gesture_preview(),
                "the fixture: one finger started a gesture (on the layer: {on_layer})"
            );

            let mut a = p0 + egui::vec2(24.0, 0.0);
            let mut b = a + egui::vec2(0.0, 40.0);
            canvas_frame(&ctx, &mut app, finger(1, Start, b));
            assert!(
                app.drag.is_none() && !app.session.has_gesture_preview(),
                "the first finger's gesture is abandoned (on the layer: {on_layer})"
            );
            for _ in 0..4 {
                a.y -= 10.0;
                b.y += 10.0;
                let mut ev = finger(0, Move, a);
                ev.extend(finger(1, Move, b));
                canvas_frame(&ctx, &mut app, ev);
            }
            assert!(
                app.session.camera.zoom > zoom * 1.5,
                "the pinch zooms: {} from {zoom}",
                app.session.camera.zoom
            );

            let mut ev = finger(0, End, a);
            ev.extend(finger(1, End, b));
            canvas_frame(&ctx, &mut app, ev);
            for _ in 0..3 {
                canvas_frame(&ctx, &mut app, Vec::new());
            }
            assert_eq!(
                app.session.doc.get(id).unwrap(),
                &before,
                "nothing committed"
            );
            assert_eq!(
                app.session.selection.ids(),
                &[id],
                "and the selection stands"
            );
            assert!(
                app.drag.is_none() && !app.pinch_held,
                "and the pinch is over"
            );
        }
    }

    /// In a text session, a pinch whose first finger stays still outside the text
    /// zooms and leaves the session open: that finger's release is the pinch's,
    /// not a click outside, which would end the session.
    ///
    /// flip: `canvas_ui` running the mode input while a pinch is held → fails at
    /// "the session stays open".
    #[test]
    fn a_pinch_in_a_text_session_leaves_it_open() {
        use egui::TouchPhase::{End, Move, Start};
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, _id, centre) = app_with_rect(&ctx);
        app.begin_text(Point::new(0.0, 0.0));
        assert!(
            app.text.is_some() && app.mode == crate::input::Mode::TextInsert,
            "the fixture: a text session"
        );
        let zoom = app.session.camera.zoom;
        let a = centre + egui::vec2(120.0, 80.0);
        for _ in 0..3 {
            canvas_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(a)]);
        }
        let mut ev = finger(0, Start, a);
        let mut b = a + egui::vec2(0.0, 30.0);
        ev.extend(finger(1, Start, b));
        canvas_frame(&ctx, &mut app, ev);
        for _ in 0..4 {
            b.y += 15.0;
            canvas_frame(&ctx, &mut app, finger(1, Move, b));
        }
        assert!(app.session.camera.zoom > zoom, "the pinch zooms");
        let mut ev = finger(1, End, b);
        ev.extend(finger(0, End, a));
        canvas_frame(&ctx, &mut app, ev);
        for _ in 0..3 {
            canvas_frame(&ctx, &mut app, Vec::new());
        }
        assert!(app.text.is_some(), "the session stays open");
    }

    /// A pinch whose first finger lands a frame before the second takes back
    /// that finger's pen press: no stray anchor, no shaping left on, and a press
    /// on the first anchor, which would close the run, commits nothing.
    ///
    /// flip: `canvas_ui` not calling `undo_pen_touch` → fails at "no stray
    /// anchor"; `pen_input` pressing a closing touch at once → fails at "nothing
    /// committed".
    #[test]
    fn a_pinch_takes_back_its_first_fingers_pen_press() {
        use egui::TouchPhase::{End, Move, Start};
        for on_first in [false, true] {
            let ctx = crate::theme::test_context();
            crate::theme::install(&ctx);
            let (mut app, first, centre) = app_with_a_pen_run(&ctx);
            let nodes = app.session.doc.len();

            let a = if on_first {
                first
            } else {
                centre + egui::vec2(-120.0, 90.0)
            };
            canvas_frame(&ctx, &mut app, finger(0, Start, a));
            let mut b = a + egui::vec2(0.0, 40.0);
            canvas_frame(&ctx, &mut app, finger(1, Start, b));
            for _ in 0..3 {
                b.y += 15.0;
                let mut ev = finger(0, Move, a);
                ev.extend(finger(1, Move, b));
                canvas_frame(&ctx, &mut app, ev);
            }
            let mut ev = finger(1, End, b);
            ev.extend(finger(0, End, a));
            canvas_frame(&ctx, &mut app, ev);
            for _ in 0..3 {
                canvas_frame(&ctx, &mut app, Vec::new());
            }
            assert_eq!(
                app.session.doc.len(),
                nodes,
                "nothing committed (on the first anchor: {on_first})"
            );
            let pen = app.pen.as_ref().expect("the run is still being drawn");
            assert_eq!(
                pen.anchors.len(),
                2,
                "no stray anchor (on the first anchor: {on_first})"
            );
            assert!(!pen.shaping, "and no shaping left on");
        }
    }

    /// `app_with_rect` with the pen drawing a run of two anchors, clicked with
    /// the mouse, and where its first anchor is on screen.
    fn app_with_a_pen_run(ctx: &egui::Context) -> (MastikApp, egui::Pos2, egui::Pos2) {
        let (mut app, _id, centre) = app_with_rect(ctx);
        app.session.selection.clear();
        app.tool = Tool::Pen;
        let first = centre + egui::vec2(120.0, -100.0);
        let second = centre + egui::vec2(160.0, -60.0);
        for at in [first, second] {
            for _ in 0..3 {
                canvas_frame(ctx, &mut app, vec![egui::Event::PointerMoved(at)]);
            }
            let button = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            canvas_frame(ctx, &mut app, vec![button(true)]);
            canvas_frame(ctx, &mut app, vec![button(false)]);
            for _ in 0..40 {
                canvas_frame(ctx, &mut app, Vec::new());
            }
        }
        let anchors = app.pen.as_ref().map(|p| p.anchors.len());
        assert_eq!(anchors, Some(2), "the fixture: a run of two anchors");
        (app, first, centre)
    }

    /// A one-finger tap on the run's first anchor still closes it, on the
    /// release the close waits for.
    ///
    /// flip: `pen_input` dropping the deferred press at the release → fails at
    /// "the tap closes the run".
    #[test]
    fn a_finger_tap_on_the_first_anchor_closes_the_run() {
        use egui::TouchPhase::{End, Start};
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, first, _) = app_with_a_pen_run(&ctx);
        let nodes = app.session.doc.len();
        canvas_frame(&ctx, &mut app, finger(0, Start, first));
        assert_eq!(app.session.doc.len(), nodes, "nothing yet, on the press");
        canvas_frame(&ctx, &mut app, finger(0, End, first));
        assert!(
            app.pen.is_none() && app.session.doc.len() == nodes + 1,
            "the tap closes the run"
        );
    }
}

#[cfg(test)]
mod builder_chrome_tests {
    use super::*;
    use mastik_core::kurbo::{Affine, Size};
    use mastik_core::{Document, Operation, Transaction};

    const SIZE: egui::Vec2 = egui::vec2(800.0, 600.0);

    /// A headless app with two overlapping rectangles on a frame, both selected.
    fn app_with_pair(ctx: &egui::Context) -> MastikApp {
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(1);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let frame = ids.mint();
        let mut ops = vec![Operation::CreateNode {
            id: frame,
            parent: root,
            index: 0,
            kind: NodeKind::Artboard {
                size: Size::new(600.0, 400.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: None,
        }];
        let mut pair = Vec::new();
        for (i, x) in [100.0, 180.0].into_iter().enumerate() {
            let id = ids.mint();
            ops.push(Operation::CreateNode {
                id,
                parent: frame,
                index: i,
                kind: NodeKind::Rect {
                    size: Size::new(160.0, 120.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: Some(Affine::translate((x, 100.0))),
                name: None,
            });
            pair.push(id);
        }
        doc.apply(&Transaction(ops)).expect("build the fixture");
        app.session.adopt_document(doc, None);
        app.canvas_px = (SIZE.x as u32, SIZE.y as u32);
        app.session.selection.set(pair);
        app
    }

    /// The canvas's chrome for one frame: (handles, member outlines, dim selection boxes).
    fn chrome(ctx: &egui::Context, app: &mut MastikApp) -> (usize, usize, usize) {
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, SIZE);
        let out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(rect),
                ..Default::default()
            },
            |ui| {
                let resp = ui.interact(
                    rect,
                    egui::Id::unique("chrome-canvas"),
                    egui::Sense::hover(),
                );
                let painter = ui.painter_at(rect);
                app.draw_canvas(ui, &painter, rect, 1.0, &resp);
            },
        );
        let (mut handles, mut members, mut boxes) = (0, 0, 0);
        for c in &out.shapes {
            match &c.shape {
                egui::Shape::Rect(r)
                    if r.stroke.width == HANDLE_STROKE_PX
                        && r.rect.size() == egui::Vec2::splat(HANDLE_PX) =>
                {
                    handles += 1
                }
                egui::Shape::Path(p) if p.closed && p.stroke.width == 1.2 => members += 1,
                egui::Shape::Path(p)
                    if p.closed
                        && p.stroke.width == 1.0
                        && p.stroke.color == egui::epaint::ColorMode::Solid(color::SELECT_DIM) =>
                {
                    boxes += 1
                }
                _ => {}
            }
        }
        (handles, members, boxes)
    }

    /// Armed, the shape builder leaves the selection its dim box alone: no member
    /// outlines and no handles, which Select draws over the same selection.
    ///
    /// flip: drop the `ShapeBuilder` guard on the member outlines in `draw_canvas`
    /// → fails at "no member outlines".
    #[test]
    fn the_shape_builder_keeps_only_the_selections_box() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut app = app_with_pair(&ctx);
        assert_eq!(
            chrome(&ctx, &mut app),
            (4, 2, 1),
            "the fixture: Select draws four handles, two outlines and the box"
        );

        app.choose_tool(crate::tools::Tool::ShapeBuilder);
        let (handles, members, boxes) = chrome(&ctx, &mut app);
        assert_eq!(
            members, 0,
            "no member outlines while the shape builder is armed"
        );
        assert_eq!(handles, 0, "no handles: every press builds");
        assert_eq!(boxes, 1, "the selection's box stays as the bound");
    }
}

#[cfg(test)]
mod point_snap_tests {
    use super::*;
    use mastik_core::kurbo::{BezPath, Size};
    use mastik_core::{Document, Operation, Transaction};

    /// A headless app at 100% holding a 100 × 60 rect at the origin and an open
    /// path (200, 0) → (300, 0) → (300, 100) beside it; the path selected under the
    /// node tool.
    fn app_with_rect_and_path(ctx: &egui::Context) -> (MastikApp, NodeId) {
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(0x5A9);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let (rect, path) = (ids.mint(), ids.mint());
        let mut p = BezPath::new();
        p.move_to((200.0, 0.0));
        p.line_to((300.0, 0.0));
        p.line_to((300.0, 100.0));
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id: rect,
                parent: root,
                index: 0,
                kind: NodeKind::Rect {
                    size: Size::new(100.0, 60.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            },
            Operation::CreateNode {
                id: path,
                parent: root,
                index: 1,
                kind: NodeKind::Path {
                    path: p,
                    corner_radii: Vec::new(),
                    corner_smoothing: 0.0,
                    mirror: mastik_core::symmetry::PathMirror::NONE,
                },
                transform: None,
                name: None,
            },
        ]))
        .expect("build the fixture");
        app.session.adopt_document(doc, None);
        app.canvas_px = (1200, 1200);
        app.session.camera.zoom = 1.0;
        app.session.selection.set_one(path);
        app.tool = Tool::Node;
        assert_eq!(app.edited_path(), Some(path), "fixture: the path is edited");
        (app, path)
    }

    /// The pen's next anchor lands exactly on another shape's corner and says so;
    /// with *Snap to shapes* off it only rounds to the grid.
    #[test]
    fn the_pen_lands_on_another_shape_s_corner() {
        let ctx = crate::theme::test_context();
        let (mut app, _) = app_with_rect_and_path(&ctx);
        app.tool = Tool::Pen;
        let (at, marks) = app.pen_point(Point::new(101.5, 58.7), false);
        assert_eq!(at, Point::new(100.0, 60.0));
        assert_eq!(marks.point.map(|m| m.kind), Some(snap::PointKind::Anchor));
        app.snap_shapes = false;
        let (at, marks) = app.pen_point(Point::new(101.5, 58.7), false);
        assert!(marks.point.is_none());
        assert_eq!(at, Point::new(102.0, 59.0));
    }

    /// A dragged point lands on what of its own path stays put — the far segment's
    /// midpoint — and not on the segment it drags along with it.
    ///
    /// flip: `point_snapping` keeping segments that touch a moving anchor → fails at
    /// "not on its own moving segment".
    #[test]
    fn a_dragged_point_lands_on_its_own_path_but_not_what_it_moves() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_rect_and_path(&ctx);
        app.points.set_one(id, (0, 0));
        let base = Some(Point::new(200.0, 0.0));
        let grabbed = Some((0, 0));
        let (delta, marks) = app.snapped_point(id, base, grabbed, Vec2::new(100.6, 49.3), false);
        assert_eq!(Point::new(200.0, 0.0) + delta, Point::new(300.0, 50.0));
        assert_eq!(marks.point.map(|m| m.kind), Some(snap::PointKind::Midpoint));

        // Halfway along the segment the point drags: (250, 0) is its midpoint.
        let (_, marks) = app.snapped_point(id, base, grabbed, Vec2::new(50.4, 1.0), false);
        assert!(marks.point.is_none(), "not on its own moving segment");
    }

    /// The pen's next anchor lands on the foot of the line from the run's last
    /// anchor to the rect's bottom edge; a Ctrl-moved anchor's feet are drawn from
    /// its neighbours instead.
    ///
    /// flip: `pen_point_except` leaving `from` empty → fails at "from the last anchor".
    #[test]
    fn the_pen_lands_on_the_foot_of_a_perpendicular() {
        let ctx = crate::theme::test_context();
        let (mut app, _) = app_with_rect_and_path(&ctx);
        app.tool = Tool::Pen;
        app.pen = Some(PenState {
            parent: app.session.doc.first_page(),
            parent_world: Affine::IDENTITY,
            anchors: vec![
                PenAnchor::corner(Point::new(30.0, 120.0)),
                PenAnchor::corner(Point::new(500.0, 500.0)),
            ],
            shaping: false,
            editing: None,
        });
        // From (500, 500) the foot on the edge would be (500, 60), off its end.
        let (at, marks) = app.pen_point(Point::new(32.4, 61.7), false);
        assert_eq!(marks.point.map(|m| m.kind), Some(snap::PointKind::OnPath));
        assert!(at.distance(Point::new(32.4, 60.0)) < 1e-9, "{at:?}");

        // Ctrl-moving the last anchor itself, the foot is drawn from (30, 120).
        let (at, _) = app.pen_point_except(Point::new(32.4, 61.7), false, Some(1));
        assert_eq!(
            at,
            Point::new(30.0, 60.0),
            "from the moved anchor's neighbour"
        );

        app.pen.as_mut().unwrap().anchors.swap(0, 1);
        let (at, marks) = app.pen_point(Point::new(32.4, 61.7), false);
        let kind = marks.point.map(|m| m.kind);
        assert_eq!(
            kind,
            Some(snap::PointKind::Perpendicular),
            "from the last anchor"
        );
        assert_eq!(at, Point::new(30.0, 60.0));
    }

    /// The anchor the pen just placed is no *Anchor* target while the pointer
    /// rests on it; the run's first anchor still is, so a run can close.
    /// flip: `pen_point_except` keeping the last anchor under the pointer → fails
    /// at "no pill on the point just placed".
    #[test]
    fn the_pens_last_anchor_is_no_target_under_the_pointer() {
        let ctx = crate::theme::test_context();
        let (mut app, _) = app_with_rect_and_path(&ctx);
        app.tool = Tool::Pen;
        let first = Point::new(400.0, 400.0);
        let last = Point::new(600.0, 450.0);
        app.pen = Some(PenState {
            parent: app.session.doc.first_page(),
            parent_world: Affine::IDENTITY,
            anchors: vec![
                PenAnchor::corner(first),
                PenAnchor::corner(Point::new(500.0, 520.0)),
                PenAnchor::corner(last),
            ],
            shaping: false,
            editing: None,
        });
        let (_, marks) = app.pen_point(last, false);
        assert_eq!(marks.point, None, "no pill on the point just placed");
        let (at, marks) = app.pen_point(first + Vec2::new(1.5, -1.0), false);
        assert_eq!(at, first, "the control: the first anchor still lands");
        assert_eq!(marks.point.map(|m| m.kind), Some(snap::PointKind::Anchor));
    }

    /// A dragged anchor's joined anchors are its neighbours that stay put, across
    /// the join of a closed subpath and not of an open one.
    #[test]
    fn a_dragged_anchor_is_joined_to_its_still_neighbours() {
        let p = |x: f64| PenAnchor::corner(Point::new(x, 0.0));
        let mut subs = vec![PenSubpath {
            anchors: vec![p(0.0), p(1.0), p(2.0), p(3.0)],
            closed: false,
        }];
        let xs = |subs: &[PenSubpath], at, moving: &[PointRef]| -> Vec<f64> {
            joined_anchors(subs, at, moving)
                .iter()
                .map(|q| q.x)
                .collect()
        };
        assert_eq!(xs(&subs, (0, 1), &[(0, 1)]), [0.0, 2.0]);
        assert_eq!(xs(&subs, (0, 1), &[(0, 1), (0, 2)]), [0.0], "a moving one");
        assert_eq!(xs(&subs, (0, 0), &[]), [1.0], "an open end");
        subs[0].closed = true;
        assert_eq!(xs(&subs, (0, 0), &[]), [3.0, 1.0], "across the join");
        assert_eq!(xs(&subs, (0, 3), &[]), [2.0, 0.0]);
    }

    /// While the node tool edits a path, the align and distribute chords act on the
    /// selected points, as the Align card does, and not on the layer.
    ///
    /// flip: `dispatch` sending `Action::Align` to `align` → fails at "the point moved".
    #[test]
    fn the_align_chords_act_on_points_in_the_node_tool() {
        use crate::input::Action;
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_rect_and_path(&ctx);
        app.points.set_one(id, (0, 0));
        app.points.toggle(id, (0, 2));
        app.dispatch(&ctx, Action::Align(build::Axis::X, build::Edge::Min));
        let at = app.anchor_position(id, (0, 2));
        assert_eq!(at, Some(Point::new(200.0, 100.0)), "the point moved");
        assert_eq!(
            app.anchor_position(id, (0, 0)),
            Some(Point::new(200.0, 0.0))
        );

        // Three points spread to equal steps along y: (300, 0) is already between.
        app.points.toggle(id, (0, 1));
        app.dispatch(&ctx, Action::Distribute(build::Axis::Y));
        let mid = app.anchor_position(id, (0, 1)).map(|p| p.y);
        assert_eq!(mid, Some(50.0), "the middle point spread");
    }

    /// Shift steps a handle to an eighth of a turn on the canvas, its length the
    /// pointer's projection, from a pointer too far off the diagonal for the soft
    /// axis pull to catch.
    ///
    /// flip: `handle_tx` ignoring `shift` → fails at the handle's offset, (50, -40).
    #[test]
    fn shift_steps_a_handle_by_an_eighth_of_a_turn() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_rect_and_path(&ctx);
        let at = (0, 1);
        assert_eq!(
            app.handle_step(id, at, Point::new(350.0, -40.0)),
            Some(Point::new(345.0, -45.0))
        );
        let tx = app.handle_tx(id, at, Side::Out, Point::new(350.0, -40.0), false, true);
        assert!(app.session.commit(tx));
        let NodeKind::Path {
            path, corner_radii, ..
        } = app.session.doc.get(id).expect("the path").kind()
        else {
            panic!("a path");
        };
        let subs = tools::pen_anchors(path, corner_radii);
        assert_eq!(subs[0].anchors[1].out, Vec2::new(45.0, -45.0));
    }

    /// A new subpath drawn into the edited path lands on that path's corner, as it
    /// would on any other layer's.
    ///
    /// flip: `pen_point` passing no `own` → fails at the first assertion, (301, 99).
    #[test]
    fn a_new_subpath_lands_on_the_path_it_joins() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_rect_and_path(&ctx);
        app.pen_verb_press(id, Point::new(500.0, 500.0), false, PenVerb::NewSubpath);
        assert!(
            app.pen.as_ref().is_some_and(|p| p.editing.is_some()),
            "fixture: the pen is drawing into the path"
        );
        let (at, marks) = app.pen_point(Point::new(301.2, 98.9), false);
        assert_eq!(at, Point::new(300.0, 100.0));
        assert_eq!(marks.point.map(|m| m.kind), Some(snap::PointKind::Anchor));
    }
}
