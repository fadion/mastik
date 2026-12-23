//! The layers tree: z-order, structure, visibility and locking.
//!
//! Rows are painted by hand: a 26px row with hover-revealed controls and a size
//! badge is simpler to draw directly than to coax out of egui widget layout.
//!
//! Dragging a row reorders or reparents it through `build::reparent_preserving_world`,
//! not the raw `Reparent` op, which would teleport the node by the difference
//! between the two parents' transforms.
//!
//! The drop follows the indent: a gap between two rows is a run of insertion
//! points, one per level the two rows share, and the pointer's horizontal travel
//! from the pick-up point chooses between them. [`drag::depth_range`] is the rule and
//! [`MastikApp::drop_hint`] is where it is read.

use crate::app::MastikApp;
use crate::theme::{self, color, icon};
use crate::ui::node_icon;
use eframe::egui;
use mastik_core::{NodeId, NodeKind, Operation, Transaction, build};
use std::collections::{HashMap, HashSet};

mod drag;
mod guides;
mod row;
mod tree;

pub use drag::LayerDrag;
use guides::paint_tree_guides;
#[cfg(test)]
pub(crate) use row::child_drift_tip;
use tree::FlatRow;
pub(crate) use tree::{FlatTree, Folds, name_hits};

/// The layers tree's view state on [`MastikApp`]: folds, the flattened rows, the
/// keyboard's row, the filter and the row being renamed or dragged.
#[derive(Default)]
pub(crate) struct LayersUi {
    /// Layer-tree rows the user has collapsed (default: everything expanded).
    pub(crate) collapsed: Folds,
    /// The layer tree flattened into rows, cached between frames.
    pub(crate) flat: FlatTree,
    /// The unselected layer whose Layers row the pointer is on; the canvas outlines
    /// it as its own hover would. Cleared at each frame's start, and left empty
    /// while rows only pass under a still pointer ([`Self::pace`]).
    pub(crate) hover: Option<NodeId>,
    /// How fast the tree scrolls.
    pub(crate) pace: crate::ui::ScrollPace,
    /// A layer row being renamed in place; buffered so one rename is one undo step.
    pub(crate) renaming_layer: Option<(NodeId, String)>,
    /// A focused layer row's `↑`/`↓` this frame: the row and the step. The tree
    /// moves the focus after its rows, since the next row may lie out of view.
    pub(crate) focus_step: Option<(NodeId, i8)>,
    /// The layer row the keyboard was on last frame, so the walk keeps drawing it
    /// out of view, and whether to scroll to it (after a delete moved the focus).
    pub(crate) focused_row: Option<(NodeId, bool)>,
    /// The selection the layers tree last reacted to, so it notices a change made
    /// elsewhere and reveals it once.
    pub(crate) synced_selection: Vec<NodeId>,
    /// Whether the tree still owes the selection a scroll into view.
    pub(crate) scroll_layers_to_selection: bool,
    /// The row a Shift-click measures its range from: the last one clicked *without*
    /// Shift, so a range can be stretched and shrunk from one end.
    pub(crate) range_anchor: Option<NodeId>,
    /// The width the widest layer row in view wants, its whole name and the pinned
    /// controls' room: measured by the tree's walk, and the width its scroll area
    /// lays the rows out at on the next frame.
    pub(crate) tree_w: f32,
    /// The x-range of the tree's scroll viewport, set before the scroll area each
    /// frame: the rows pin their tint and controls to it. Not the content's clip
    /// rect, which egui widens past the viewport by `clip_rect_margin`. `None` when
    /// the tree is drawn bare, outside any scroll area, where each row is its own band.
    pub(crate) view_x: Option<egui::Rangef>,
    /// Layer-name filter. `Some` while the search field is open, even when empty;
    /// closing it clears the filter, so a search can be emptied and retyped without the
    /// tree jumping back to its collapsed state.
    pub(crate) filter: Option<String>,
    /// A layer row being dragged to reorder or reparent it.
    pub(crate) drag: Option<LayerDrag>,
}

/// Row height. The rows do not touch: `item_spacing.y` is 1 in the tree, so the
/// pitch is 27 and every guide and drop line has a gap to cross or centre in.
const ROW_H: f32 = 26.0;

/// The header's left and right margin, in points (`i8` because `egui::Margin`
/// takes whole points). It does not govern a row: the header frame is a sibling of
/// the `ScrollArea`, and [`TREE_PAD_X`] is what indents the tree.
pub(crate) const PAD_X: i8 = 12;

/// The tree's left and right gutter, in points — the `ScrollArea`'s inner frame,
/// and so the term that actually narrows a row (§15 D444). A row at [`MIN_W`] runs
/// `6.0..204.0`, i.e. 198pt.
pub(crate) const TREE_PAD_X: i8 = 6;
/// Room left for the caret column on a row that has one, and on a top-level row
/// whether it has one or not.
const CARET_ROOM: f32 = 16.0;
/// [`CARET_ROOM`] for a row that gets none: a nested leaf.
const NO_CARET_ROOM: f32 = 2.0;
/// Half the kind glyph's 15pt box — `icon_x` is a *centre*.
const ICON_HALF: f32 = 8.0;
/// From the kind glyph's centre to where the name starts: half the glyph's 15pt
/// advance already sits to the right, leaving a 7pt gap.
const NAME_GAP: f32 = 15.0;
/// The lock glyph's centre, in from the row's right edge.
const LOCK_INSET: f32 = 14.0;

/// From the lock's centre to the eye's.
const EYE_PITCH: f32 = 23.0;

/// The capsule a bound layer's eye sits in, clear of the lock glyph by 4.5 at
/// [`EYE_PITCH`].
const BOUND_EYE: egui::Vec2 = crate::ui::BOUND_EYE;

/// Where a row's kind glyph is centred, measured from the row rect's left edge.
/// Shared with [`MIN_W`]'s argument so both use the numbers the row is drawn with.
fn icon_offset(depth: usize, caret_room: bool) -> f32 {
    indent_of(depth)
        + if caret_room {
            CARET_ROOM
        } else {
            NO_CARET_ROOM
        }
        + ICON_HALF
}

/// The size of the eye, lock and kind glyphs, in points.
const ICON_PT: f32 = crate::ui::CONTROL_GLYPH_PT;

/// The panel's width when nothing has been dragged — a default, not an exact size
/// (§15 D330, D349).
pub(crate) const DEFAULT_W: f32 = 300.0;

/// How narrow the drag may take the panel.
///
/// Derived from the row walk's own items: `w − 2·`[`PAD_X`]` − `[`icon_offset`]` −
/// `[`NAME_GAP`]` − `[`LOCK_INSET`]` − `[`EYE_PITCH`]` − `[`ICON_PT`]`/2` is the room a
/// hovered row's name lives in, so retuning any of them moves this rather than
/// silently invalidating it. Hovered, because at rest a row draws nothing on its
/// right and a minimum argued from that breaks when the pointer arrives.
///
/// 210 is chosen by one reading: a top-level row keeps 108.5pt of name while
/// hovered, so `Rectangle 12` (75.06) fits and `Button primary hover` (124.34)
/// runs on under the eye, the same names as
/// `panel_width_tests::the_minimum_keeps_a_real_layer_name_on_a_top_level_row`.
/// The other reading, a four-deep row's hovered name room reaching zero, crosses at
/// 194.5; 210 is left above it on purpose. Below this a nested row's name starts
/// under the eye's cover. The header is not binding: the search field flexes and the
/// eyebrow plus its three 20pt buttons want well under the 198pt of content.
pub(crate) const MIN_W: f32 = 210.0;

/// How wide the drag may take the panel: twice the default, so a panel dragged
/// over the whole window is not a state with no way out. At 600 a row eight deep
/// still has 281.5pt of name hovered (326 at rest, 322 with a `RowBadge`).
pub(crate) const MAX_W: f32 = 600.0;

/// The default has to sit inside the pair, or the panel opens at a width the user
/// cannot drag back to; a `const` assertion fails the build at the definition.
const _: () = assert!(MIN_W < DEFAULT_W && DEFAULT_W < MAX_W);

/// The side of a layer row's image thumbnail, in points: 16 matches the 15-point
/// glyph it replaces, so an image row is not taller than the rest. It clears the
/// caret by 5.5 and the name by 7; the row's own 26 would come within half a point
/// of the caret.
const THUMB: f32 = 16.0;
/// The thumbnail's corner radius, in points. Not shared with the inspector's chip
/// (4), whose radius belongs to `ui::swatch`.
const THUMB_RADIUS: u8 = 3;
/// The indent added per tree level. See [`indent_of`], where the arithmetic lives,
/// and [`caret_column`], which the guides hang off.
///
/// 31pt (§15 D331): at 16 a nested row was one caret-width
/// right of its parent and nothing told "inside" from "next to". Settled; the guides
/// are drawn from [`caret_column`] at whatever this says.
const INDENT: f32 = 31.0;

/// The egui id of a row's rename field, stable across frames so focus can be
/// asked for before the widget exists. `pub(crate)` because `Ctrl+R`, `F2` and the
/// context menu open a rename from outside this file (§15 D216).
pub(crate) fn rename_field_id(id: NodeId) -> egui::Id {
    egui::Id::unique(("layer-rename", id))
}

/// The egui id of a row's widget: its layer's, so it holds still however the tree
/// scrolls ([`MastikApp::tree_rows`]).
fn row_id(id: NodeId) -> egui::Id {
    egui::Id::unique(("layer-row", id))
}

/// A horizontal band of `width` points centred on `y`, snapped to whole device
/// pixels: the centre and the width to hand the painter, so every boundary draws the
/// same line (as `ui::rule` does). Parity matters: an even pixel count wants its
/// centre on a pixel boundary, an odd one in the middle of a pixel.
fn snap_across(y: f32, width: f32, ppp: f32) -> (f32, f32) {
    let px = (width * ppp).round().max(1.0);
    let centre = if (px as i64) % 2 == 0 {
        (y * ppp).round()
    } else {
        (y * ppp).floor() + 0.5
    };
    (centre / ppp, px / ppp)
}

/// How far a row at this depth is pushed in, before its caret's own column. Depth
/// 1 is a top-level row — the root is implicit and has no row of its own.
fn indent_of(depth: usize) -> f32 {
    6.0 + (depth as f32 - 1.0) * INDENT
}

/// The x a row at this depth centres its caret on. Named because the tree guides
/// run down it: a level-`n` trunk is drawn in its descendants' rows, which must
/// agree with the caret about the column.
fn caret_column(left: f32, depth: usize) -> f32 {
    left + indent_of(depth) + 5.0
}

/// Where a row's elbow stops: short of its leading glyph (caret, else kind icon).
/// Two points off an 11pt caret box and four off a 15pt icon's (an icon
/// glyph's ink stops well inside its box).
fn row_lead(left: f32, depth: usize, has_children: bool) -> f32 {
    if has_children {
        caret_column(left, depth) - 7.5
    } else {
        // A childless row reclaims the caret's room except at the top level.
        left + icon_offset(depth, depth == 1) - 11.5
    }
}

/// Where a row's elbow crosses it: the y the horizontal run sits on and where the
/// vertical is split. Snapped to a whole device pixel here, not in the painter, so
/// the two runs meet rather than sit half a pixel out of true.
fn elbow_y(rect: egui::Rect, ppp: f32) -> f32 {
    snap_across(rect.center().y, 1.0, ppp).0
}

/// One drawn row, as everything painted after the walk sees it.
///
/// Collected during the walk and read after it, because every guide is a statement
/// about other rows (an ancestor's trunk, a row below, the hovered row), and the
/// drop hint needs the rows above and below a boundary ([`drag::depth_range`]). Guides
/// are drawn over the row grounds, the drop hint over both.
#[derive(Clone, Copy, Debug, PartialEq)]
struct TreeRow {
    /// The layer this row draws. Only the drop pass reads it.
    id: NodeId,
    /// The row's own box.
    rect: egui::Rect,
    /// 1 for a top-level row, which has no guides at all.
    depth: usize,
    /// Where the elbow has to stop — see [`guides::tree_guide_segments`].
    lead: f32,
    /// Where the elbow crosses the row, [`elbow_y`].
    elbow: f32,
    selected: bool,
    hovered: bool,
    /// A `Group`, `Artboard` or `Boolean` — something the middle of whose row means
    /// "inside it". Openness is read off the row below ([`drag::depth_range`]).
    container: bool,
    /// A container with children that are not on screen — the one thing the drop
    /// pass cannot work out from the row list (a closed container looks like a
    /// leaf), and what spring-loading acts on.
    closed: bool,
}

impl MastikApp {
    /// A row's eye clicked on layer `id`, shown now as `visible`: hide or show
    /// it as one step, or refuse with the column's words when a filled column
    /// drives its visibility.
    pub(crate) fn layer_eye(&mut self, id: NodeId, visible: bool) {
        let op = Operation::SetVisible {
            id,
            visible: !visible,
        };
        if let Some(why) = super::variants::filled_op(&self.session.doc, &op) {
            self.session.info(why);
            return;
        }
        match visible {
            true => self.session.name_step("Hide", icon::EYE_SLASH),
            false => self.session.name_step("Show", icon::EYE),
        }
        self.session.commit(Transaction(vec![op]));
    }

    pub(crate) fn layers_tree(&mut self, ui: &mut egui::Ui) {
        // Re-derive the drop target each frame so releasing off the tree drops
        // nothing. The container it named is kept one frame in `lit` for the walk's
        // ink (see [`LayerDrag::lit`]).
        if let Some(drag) = self.layers.drag.as_mut() {
            drag.lit = drag.target.map(|t| t.parent);
            drag.target = None;
            drag.refused = None;
            ui.ctx().request_repaint();
        }
        self.sync_tree_to_selection();
        // An empty search box is not a search.
        let needle = self
            .layers
            .filter
            .as_ref()
            .map(|f| f.trim().to_lowercase())
            .filter(|f| !f.is_empty());
        let searching = needle.is_some();
        let flat = self.flat_rows(needle);

        // Measured afresh by the rows in view; the scroll area lays out next frame's.
        let was_w = std::mem::take(&mut self.layers.tree_w);
        // Every row, for the guides and the drop hint ([`TreeRow`]).
        let drawn = if searching && flat.is_empty() {
            ui.add_space(6.0);
            crate::ui::empty_note(ui, "No layers match");
            Vec::new()
        } else {
            self.tree_rows(ui, &flat)
        };
        if self.layers.tree_w != was_w {
            ui.ctx().request_repaint();
        }
        if self.prefs.tree_guides {
            // Kept off the gutter beside the rows' tint, as the rows are.
            let clip = ui.painter().clip_rect();
            let band = egui::Rect::from_x_y_ranges(self.tree_band_x(clip), clip.y_range());
            paint_tree_guides(
                &ui.painter().with_clip_rect(band.intersect(clip)),
                &drawn,
                ui.spacing().item_spacing.y,
                ui.ctx().pixels_per_point(),
            );
        }
        // After the guides, so the hint is on top of them.
        self.drop_hint(ui, &drawn);

        // Only the primary button resolves the drag (§15 D581): a middle click
        // mid-drag must not land the drop. The secondary button is answered by
        // `cancel_gesture` in `MastikApp::ui`.
        if ui.input(|i| i.pointer.primary_released()) {
            self.finish_layer_drag();
        }
    }

    /// What a click on a row selects, given the modifiers: Shift takes a range,
    /// Ctrl/Cmd toggles one row. The canvas's Shift adds and removes instead, as
    /// there is no order to take a range along. The range runs along the rows as
    /// displayed: collapsed and filtered-out rows are not in it.
    fn select_from_row(&mut self, id: NodeId, ui: &egui::Ui) {
        let (shift, ctrl) =
            ui.input(|i| (i.modifiers.shift, i.modifiers.ctrl || i.modifiers.command));
        if ctrl && !shift {
            self.session.selection.toggle(id);
            self.layers.range_anchor = Some(id);
            return;
        }
        if shift {
            let flat = &self.layers.flat;
            let anchor = self
                .layers
                .range_anchor
                .and_then(|a| flat.index.get(&a).copied());
            let here = flat.index.get(&id).copied();
            if let (Some(a), Some(b)) = (anchor, here) {
                let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
                let range = flat.rows[lo..=hi].iter().map(|r| r.id).collect();
                self.session.selection.set(range);
                // The anchor stays put so the range can be stretched either way.
                return;
            }
            // No anchor (first Shift-click, or it was collapsed away): toggle.
            self.session.selection.toggle(id);
            self.layers.range_anchor = Some(id);
            return;
        }
        self.session.selection.set_one(id);
        self.layers.range_anchor = Some(id);
    }

    /// The x-range of the tree in view, inset by its padding: where a row's tint,
    /// controls and drop hints sit, whatever the sideways scroll. `row` stands in
    /// before the view is known.
    fn tree_band_x(&self, row: egui::Rect) -> egui::Rangef {
        let pad = f32::from(TREE_PAD_X);
        self.layers.view_x.map_or(row.x_range(), |v| {
            egui::Rangef::new(v.min + pad, v.max - pad)
        })
    }
}

#[cfg(test)]
mod panel_width_tests {
    //! What `MIN_W` and `MAX_W` are argued from (§15 D349). Every term is the
    //! constant or function the row walk draws with, so retuning one moves these
    //! assertions; only the order they are added in is a copy.

    use super::*;

    /// Room for a hovered row's name at panel width `w`, in points.
    fn hovered_name_room(w: f32, depth: usize) -> f32 {
        let content = w - 2.0 * TREE_PAD_X as f32;
        content - icon_offset(depth, true) - NAME_GAP - (LOCK_INSET + EYE_PITCH + ICON_PT / 2.0)
    }

    /// A top-level row keeps a real name at the narrowest the drag allows:
    /// `Rectangle 12` (75.06pt) fits and `Button primary hover` (124.34) clips.
    /// flip: `MIN_W` = 180 → fails at the first assertion (66.50pt against 75.06);
    /// a minimum above 300 fails the second (and the `const` assertion at build).
    #[test]
    fn the_minimum_keeps_a_real_layer_name_on_a_top_level_row() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        // One pass so the fonts exist to lay names out with.
        let _ = ctx.run_ui(Default::default(), |_| {});
        let lays_out = |s: &str| {
            ctx.fonts_mut(|f| {
                f.layout_no_wrap(
                    s.to_string(),
                    egui::FontId::proportional(crate::ui::CONTROL_PT),
                    egui::Color32::WHITE,
                )
                .size()
                .x
            })
        };

        let room = hovered_name_room(MIN_W, 1);
        let common = lays_out("Rectangle 12");
        assert!(
            common <= room,
            "at the {MIN_W}pt minimum a top-level row has {room:.2}pt of name and \
             the default name of a new shape lays out at {common:.2} — the panel \
             can be dragged to a width where nothing is readable"
        );
        // A long name still runs under the eye, or `MIN_W` is a comfortable width,
        // not a floor.
        let long = lays_out("Button primary hover");
        assert!(
            long > room,
            "at {MIN_W}pt a {long:.2}pt name fits in {room:.2}pt, so the minimum is \
             not a floor — it is wider than the narrowest usable panel and is \
             refusing widths the user should be allowed"
        );
    }

    /// At the minimum a four-deep row (the depth §15 D330 argued from) does not
    /// draw its name underneath the eye; the band is anchored on the 194.5 crossing,
    /// not on the slack.
    /// flip: `MIN_W` = 180 → fails at the first assertion (−14.50pt).
    #[test]
    fn a_four_deep_row_is_not_drawn_under_the_eye_at_the_minimum() {
        let at_min = hovered_name_room(MIN_W, 4);
        assert!(
            at_min >= 0.0,
            "four deep at the {MIN_W}pt minimum, the name has {at_min:.2}pt — it \
             starts under the eye's cover, which is a broken row rather than a tight one"
        );
        // Just under the crossing, so this is a band rather than a one-sided bound.
        let below = hovered_name_room(194.0, 4);
        assert!(
            below < 0.0,
            "half a point under the 194.5 crossing a four-deep name still has {below:.2}pt, \
             so {MIN_W} is not where the overlap starts and the number has drifted \
             from what its doc comment says it was derived from"
        );
    }

    /// The maximum clears the deepest tree anyone would keep open: at eight levels
    /// there is still a full name's worth of space. (`DEFAULT_W` sitting between the
    /// two is a `const` assertion beside the constants.)
    #[test]
    fn the_maximum_still_holds_a_deep_tree() {
        let deep = hovered_name_room(MAX_W, 8);
        assert!(
            deep > 200.0,
            "eight deep at the {MAX_W}pt maximum leaves {deep:.2}pt of name — the \
             cap is rationing room rather than protecting the canvas"
        );
    }
}
