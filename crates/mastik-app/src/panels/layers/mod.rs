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

pub use drag::LayerDrag;
use guides::paint_tree_guides;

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

/// The room a component mark takes at a row's right edge (§15 D981) — the dot
/// for an override, `+` for a layer of the instance's own. With a mark, a badge's
/// right edge sits this far in from the row's edge rather than 4.
const MARK_SLOT: f32 = 9.0;

/// A row's component mark (§15 D981).
///
/// A removed or reordered child marks its parent's row, with a tooltip naming what
/// ([`child_drift_tip`]); *Restore children* in the row's menu is offered on
/// exactly those rows and puts back what the tooltip names (§15 D1003 (9)).
/// The scope is the row's fold (§15 D1004 (2)): collapsed, every removed child and
/// changed order anywhere in the subtree (`reset::subtree_child_drift`); expanded,
/// the row's own children only (`reset::child_drift`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RowMark {
    /// An override — on the row, or, collapsed, anything inside it differing; and
    /// on a parent whose own children differ, either way.
    Override,
    /// A layer of the instance's own.
    Local,
}

/// The tooltip on a parent row whose children differ from its source's —
/// *"1 removed · order changed"* — or `None` when they do not.
pub(crate) fn child_drift_tip(d: mastik_core::reset::ChildDrift) -> Option<String> {
    let mut parts = Vec::new();
    if d.removed > 0 {
        parts.push(format!("{} removed", d.removed));
    }
    if d.order {
        parts.push("order changed".to_string());
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// The tooltip a row with `mark` wears, `own` the units of its own overrides:
/// every mark has its words, since it steps aside while the row is hovered. A
/// parent whose children differ says how first.
fn mark_tip(
    mark: Option<RowMark>,
    children: mastik_core::reset::ChildDrift,
    own: usize,
) -> Option<String> {
    child_drift_tip(children).or_else(|| match mark? {
        RowMark::Local => Some(super::component::INSTANCE_OWN.to_string()),
        RowMark::Override if own > 0 => Some(match own {
            1 => "1 override of its main".to_string(),
            n => format!("{n} overrides of its main"),
        }),
        RowMark::Override => Some("Something inside differs from its main".to_string()),
    })
}

/// What a row's tooltip counts and its *Restore children* restores, by its fold:
/// `folded`, the whole subtree; else `id`'s own children. Never a field.
pub(crate) fn child_drift_scoped(
    doc: &mastik_core::Document,
    id: NodeId,
    folded: bool,
) -> mastik_core::reset::ChildDrift {
    if folded {
        mastik_core::reset::subtree_child_drift(doc, id)
    } else {
        mastik_core::reset::child_drift(doc, id)
    }
}

/// Whether a picture row shows its thumbnail in the icon slot: not when the row
/// wears the hexagon (`Some` for a main or an instance root), its one component
/// mark (§15 D981). A free function because a headless app never decodes the
/// texture, so the row cannot be asked.
fn wears_thumbnail(hexagon: Option<bool>) -> bool {
    hexagon.is_none()
}

/// From the lock's centre to the eye's.
const EYE_PITCH: f32 = 23.0;

/// The capsule a bound layer's eye sits in (§15 D1060), clear of the lock glyph
/// by 4.5 at [`EYE_PITCH`].
const BOUND_EYE: egui::Vec2 = egui::vec2(22.0, 18.0);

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

/// Whether any paint on `node` names a picture `store` cannot draw (§15 D179).
///
/// Asked of the decode cache rather than the document, so a dead link and bytes
/// that will not decode count as well as a dangling id. Fills and strokes both:
/// the row speaks for the layer, and a missing border picture is as broken as a
/// missing middle. Hidden paints are skipped.
pub(crate) fn picture_missing(store: &mastik_render::ImageStore, node: &mastik_core::Node) -> bool {
    let paint = node.paint();
    paint
        .fills
        .iter()
        .filter(|f| f.visible)
        .map(|f| &f.brush)
        .chain(paint.strokes.iter().filter(|s| s.visible).map(|s| &s.brush))
        // A bound paint is a solid, never a picture.
        .any(|b| match b.literal() {
            Some(mastik_core::Brush::Image(img)) => store.get(&img.image.id).is_none(),
            _ => false,
        })
}

/// The picture a row draws a thumbnail of: the first visible fill that is one.
///
/// Narrower than [`picture_missing`]: a stroke's picture is nothing in a small
/// square. The first fill rather than the topmost-opaque one, to avoid alpha
/// arithmetic here. It answers with the whole brush because [`thumb_tint`] needs
/// its alpha (§15 D784).
fn picture_of(node: &mastik_core::Node) -> Option<&mastik_core::ImageBrush> {
    node.paint()
        .fills
        .iter()
        .filter(|f| f.visible)
        .find_map(|f| match f.brush.literal() {
            Some(mastik_core::Brush::Image(img)) => Some(img),
            _ => None,
        })
}

/// The tint a row's thumbnail is drawn with: the row's dimming (the 40% a dimmed
/// glyph takes) and the picture's own alpha, composed rather than one winning
/// (§15 D784). A named function so a headless test can reach the decision.
fn thumb_tint(dimmed: bool, picture: Option<&mastik_core::ImageBrush>) -> egui::Color32 {
    let base = match dimmed {
        true => egui::Color32::from_white_alpha(102),
        false => egui::Color32::WHITE,
    };
    base.gamma_multiply(picture.map_or(1.0, crate::panels::paint::image_brush_alpha))
}

/// Half the width of a row control's hit band, either side of its centre x. One
/// number for click and hover, so a control cannot light up where it cannot be
/// pressed; [`RowTargets`] is the one answer both ask.
const CONTROL_HIT: f32 = 9.0;

/// Which of a row's three hand-drawn controls a point lands on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum RowHit {
    Caret,
    Eye,
    Lock,
}

/// Where a row's controls are, and which of them it is showing.
///
/// `None` means the row is not drawing that one at all — a childless row has no
/// caret, and a resting visible row shows no eye — so it cannot be pressed and
/// must not light up either.
#[derive(Clone, Copy, Default)]
struct RowTargets {
    caret: Option<f32>,
    eye: Option<f32>,
    lock: Option<f32>,
}

impl RowTargets {
    /// The control at `x`, resolved caret, then eye, then lock — the click's own
    /// order, which matters where bands overlap on a deep, narrow panel.
    fn at(&self, x: f32) -> Option<RowHit> {
        let near = |c: &Option<f32>| c.is_some_and(|at| (x - at).abs() <= CONTROL_HIT);
        if near(&self.caret) {
            Some(RowHit::Caret)
        } else if near(&self.eye) {
            Some(RowHit::Eye)
        } else if near(&self.lock) {
            Some(RowHit::Lock)
        } else {
            None
        }
    }
}

/// The control a key on the focused row `resp` presses: `→` opens a folded group
/// and `←` folds an open one (the caret), `Ctrl+Shift+H` the eye, `Ctrl+Shift+L`
/// the lock, the chords hide and lock answer to everywhere. And the row `↑`/`↓`
/// step the focus by, which the tree moves (`MastikApp::tree_rows`).
fn row_keys(
    ui: &egui::Ui,
    resp: &egui::Response,
    has_children: bool,
    expanded: bool,
) -> (Option<RowHit>, i8) {
    let keys = crate::ui::arrow_keys(ui, resp, true, true);
    if has_children && (keys.x > 0 && !expanded || keys.x < 0 && expanded) {
        return (Some(RowHit::Caret), keys.y);
    }
    if !resp.has_focus() {
        return (None, 0);
    }
    let hit = ui.input(|i| {
        let chord = i.modifiers.command && i.modifiers.shift && !i.modifiers.alt;
        if chord && i.key_pressed(egui::Key::H) {
            Some(RowHit::Eye)
        } else if chord && i.key_pressed(egui::Key::L) {
            Some(RowHit::Lock)
        } else {
            None
        }
    });
    (hit, keys.y)
}

/// The one remark a resting row makes at its right-hand end.
enum RowBadge {
    /// An artboard's `800 × 600`.
    Text(String),
    /// An icon glyph and the type size that puts it on the word's ink height.
    /// The size travels with the glyph because it differs per glyph
    /// ([`BADGE_BOUND`], [`BADGE_BASE`], [`BADGE_MASK`]).
    Icon(&'static str, f32),
}

/// How far short of what the row draws on its right a long name starts to be
/// covered.
const NAME_CLEAR: f32 = 6.0;

/// What a row draws on its right, for [`name_limit`]: each is an x on the row, or
/// absent when this row does not draw it.
struct NameLimit {
    row_right: f32,
    /// A component mark at the row's very edge.
    mark: bool,
    /// The lock's centre, drawn hovered or locked.
    lock: Option<f32>,
    /// The eye's centre, and whether it wears the bound capsule.
    eye: Option<(f32, bool)>,
    /// Where a resting badge (a frame's size) begins.
    badge_left: Option<f32>,
}

/// Where a layer row's name room ends: short of the leftmost thing the row draws on
/// its right, and a point inside the row's own edge, which is the panel's. A name
/// running past it is covered from here ([`cover_row_end`]).
fn name_limit(l: NameLimit) -> f32 {
    let mut right = match l.mark {
        true => l.row_right - MARK_SLOT,
        false => l.row_right - 1.0,
    };
    if let Some(lock) = l.lock {
        right = right.min(lock - ICON_PT / 2.0 - NAME_CLEAR);
    }
    if let Some((eye, bound)) = l.eye {
        let half = if bound { BOUND_EYE.x } else { ICON_PT } / 2.0;
        right = right.min(eye - half - NAME_CLEAR);
    }
    if let Some(badge) = l.badge_left {
        right = right.min(badge - NAME_CLEAR);
    }
    right
}

/// How far a name fades out before the row's pinned controls.
const NAME_FADE: f32 = 24.0;
/// The solid ground a covered name leaves before the controls, on top of
/// [`NAME_CLEAR`].
const COVER_PAD: f32 = 6.0;

/// The tint a row lays over the panel: dragged, selected, hovered, or none.
fn row_tint(dragged: bool, selected: bool, hovered: bool) -> Option<egui::Color32> {
    if dragged {
        Some(theme::color::text_a(20))
    } else if selected {
        Some(color::SELECT_ROW)
    } else if hovered {
        // The list rows' one hover ground (`ui::list_row_ground`).
        Some(color::hover())
    } else {
        None
    }
}

/// What a row looks like under its tint, opaque, for covering a name with.
fn row_ground(dragged: bool, selected: bool, hovered: bool) -> egui::Color32 {
    let panel = color::panel();
    row_tint(dragged, selected, hovered).map_or(panel, |t| panel.blend(t))
}

/// Hide a name that runs on under the row's pinned controls: the row's own ground
/// from [`COVER_PAD`] before `from` to the right of `row`, the row's part in view,
/// faded in over [`NAME_FADE`] before that.
fn cover_row_end(p: &egui::Painter, row: egui::Rect, from: f32, ground: egui::Color32) {
    let from = from - COVER_PAD;
    let solid = egui::Rect::from_min_max(egui::pos2(from, row.top()), row.right_bottom());
    p.rect_filled(
        solid,
        egui::CornerRadius {
            ne: crate::ui::LIST_ROW_RADIUS,
            se: crate::ui::LIST_ROW_RADIUS,
            ..Default::default()
        },
        ground,
    );
    // A point into the solid, over its anti-aliased left edge, or the name shows
    // through the seam between the two.
    let fade = egui::Rect::from_min_max(
        egui::pos2(from - NAME_FADE, row.top()),
        egui::pos2(from + 1.0, row.bottom()),
    );
    let clear = egui::Color32::TRANSPARENT;
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(fade.left_top(), clear);
    mesh.colored_vertex(egui::pos2(from, row.top()), ground);
    mesh.colored_vertex(egui::pos2(from, row.bottom()), ground);
    mesh.colored_vertex(fade.left_bottom(), clear);
    mesh.colored_vertex(fade.right_top(), ground);
    mesh.colored_vertex(fade.right_bottom(), ground);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    mesh.add_triangle(1, 4, 5);
    mesh.add_triangle(1, 5, 2);
    p.add(egui::Shape::mesh(mesh));
}

/// Type size for the subtract base's `diamond`, so it inks the same height as the
/// worded badge beside it (`800 × 600` at 10.5). Measured from the galley's
/// `uv_rect`; the two match at 100%–200% scaling (pixel snapping makes the
/// neighbouring quarter points miss by a row), and
/// `the_base_badge_inks_as_tall_as_the_worded_one` holds it. It matches the word,
/// not the 15pt hover controls: a badge is an annotation.
const BADGE_BASE: f32 = 9.75;

/// Type size for a bound layer's `property-bound`, measured the same way.
const BADGE_BOUND: f32 = 11.0;

/// Type size for a mask's `mask`, measured the same way; at 10.0 it inks
/// the word's height at all four scalings (11.0 is too tall at 125% and 150%).
const BADGE_MASK: f32 = 10.0;

/// Type size for a mirrored path's `flip-horizontal`, measured the same way: the
/// word's height at 100%, 150% and 200%, and the nearer device row at 125%.
const BADGE_MIRROR: f32 = 11.0;

/// Type size for a radial path's `radial-symmetry`, measured the same way.
const BADGE_RADIAL: f32 = 11.0;

/// Whether `node` is the shape a `Subtract` cuts into — its base operand, the
/// one thing about a boolean the tree shows without saying (§15 D244). Operand
/// order is child order (§15 D113) and only `Subtract` reads it, so the base is
/// `children[0]`, on the tree's bottom row. Asked of the parent, because being a
/// base is not a property of the shape.
fn subtract_base(doc: &mastik_core::Document, node: &mastik_core::Node) -> bool {
    let Some(parent) = node.parent().and_then(|p| doc.get(p)) else {
        return false;
    };
    matches!(
        parent.kind(),
        NodeKind::Boolean {
            op: mastik_core::BoolOp::Subtract
        }
    ) && parent.children().first() == Some(&node.id())
}

/// The tag a code export writes `node` as, for its row's badge, when it is not
/// one of the four plain elements: its own element, or `li` on Automatic in a
/// list. A kind not offered an element shows none.
fn element_tag(doc: &mastik_core::Document, node: &mastik_core::Node) -> Option<&'static str> {
    use mastik_core::element;
    let offered = element::offered(node.kind())?;
    match node.element().filter(|e| offered.contains(e)) {
        Some(e) => Some(e.tag()),
        None => element::in_list(doc, node.id()).then_some("li"),
    }
}

/// How many layers tile each pattern source, worked out once per revision.
fn pattern_users(
    ctx: &egui::Context,
    doc: &mastik_core::Document,
    revision: u64,
) -> std::sync::Arc<rustc_hash::FxHashMap<NodeId, usize>> {
    type Counts = (u64, std::sync::Arc<rustc_hash::FxHashMap<NodeId, usize>>);
    let id = egui::Id::unique("layers-pattern-users");
    if let Some((at, counts)) = ctx.data(|d| d.get_temp::<Counts>(id))
        && at == revision
    {
        return counts;
    }
    let counts: rustc_hash::FxHashMap<NodeId, usize> = mastik_core::pattern::users(doc)
        .into_iter()
        .map(|(s, users)| (s, users.len()))
        .collect();
    let counts = std::sync::Arc::new(counts);
    ctx.data_mut(|d| d.insert_temp::<Counts>(id, (revision, counts.clone())));
    counts
}

/// Every layer on `page` whose name contains `needle`, case folded, top to bottom
/// as the layers panel lists them (children reversed, parents before their
/// children).
///
/// The one name-match rule: the panel's filter keeps these plus their ancestors,
/// and the command palette lists them. The page's root can match; callers that
/// list layers drop it. A chart's parts never match.
pub(crate) fn name_hits(doc: &mastik_core::Document, page: NodeId, needle: &str) -> Vec<NodeId> {
    let needle = needle.to_lowercase();
    let mut out = Vec::new();
    let mut stack = vec![page];
    while let Some(id) = stack.pop() {
        let Some(node) = doc.get(id) else {
            continue;
        };
        if node.name().to_lowercase().contains(&needle) {
            out.push(id);
        }
        // Pushed in child order so the last child, the panel's top row, pops first.
        // A chart's parts are not layers the panel lists.
        if node.chart().is_none() {
            stack.extend(node.children().iter().copied());
        }
    }
    out
}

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

/// Where the [`crate::ui::label_edit`] rename field goes on a row whose name is
/// painted from `left`: the full row height, starting
/// [`crate::ui::INLINE_EDIT_PAD_X`] left of the name, so the text does not shift
/// when the rename opens, and ending at `right`, where the painted name's room
/// ends ([`name_limit`]): the field has no ground to cover the row's badge, eye,
/// lock or mark.
fn rename_field_rect(row: egui::Rect, left: f32, right: f32) -> egui::Rect {
    egui::Rect::from_min_max(
        egui::pos2(left - crate::ui::INLINE_EDIT_PAD_X, row.top()),
        egui::pos2(right.max(left), row.bottom()),
    )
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

/// The same colour at a fixed alpha, for the 40% treatment a locked or hidden
/// row gets. `Color32` is premultiplied, so the components are rescaled with the
/// alpha rather than overwriting `a`.
fn dim_to(c: egui::Color32, alpha: u8) -> egui::Color32 {
    let [r, g, b, _] = c.to_srgba_unmultiplied();
    egui::Color32::from_rgba_unmultiplied(r, g, b, alpha)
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

static NEXT_FOLD_STAMP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// The layer-tree rows the user has folded, stamped afresh on every change so
/// [`FlatTree`] can tell when to rebuild. The stamps are drawn from one counter, so
/// a set swapped in from a parked tab never repeats one the cache holds.
#[derive(Clone, Debug)]
pub(crate) struct Folds {
    set: HashSet<NodeId>,
    stamp: u64,
}

impl Default for Folds {
    fn default() -> Self {
        Self {
            set: HashSet::new(),
            stamp: NEXT_FOLD_STAMP.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        }
    }
}

impl Folds {
    fn touch(&mut self) {
        self.stamp = NEXT_FOLD_STAMP.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    pub(crate) fn contains(&self, id: &NodeId) -> bool {
        self.set.contains(id)
    }

    // Each write restamps only when the set changed: a selection change unfolds
    // every ancestor, and a stamp moved for nothing rebuilds the flattened tree.
    pub(crate) fn insert(&mut self, id: NodeId) -> bool {
        let changed = self.set.insert(id);
        if changed {
            self.touch();
        }
        changed
    }

    pub(crate) fn remove(&mut self, id: &NodeId) -> bool {
        let changed = self.set.remove(id);
        if changed {
            self.touch();
        }
        changed
    }

    pub(crate) fn extend(&mut self, ids: impl IntoIterator<Item = NodeId>) {
        let before = self.set.len();
        self.set.extend(ids);
        if self.set.len() != before {
            self.touch();
        }
    }

    pub(crate) fn clear(&mut self) {
        if !self.set.is_empty() {
            self.touch();
        }
        self.set.clear();
    }

    #[cfg(test)]
    pub(crate) fn iter(&self) -> impl Iterator<Item = &NodeId> {
        self.set.iter()
    }
}

/// One row of the flattened tree: what the drawing needs of it before any widget
/// exists.
#[derive(Clone, Copy, Debug)]
struct FlatRow {
    id: NodeId,
    /// 1 for a top-level row; the page is not a row.
    depth: usize,
    has_children: bool,
    /// A `Group`, `Artboard` or `Boolean` (see [`TreeRow::container`]).
    container: bool,
    expanded: bool,
}

/// What the cached rows were flattened from: the document revision (unique across
/// sessions), the page, the folds' stamp and the search.
type FlatKey = (u64, NodeId, u64, Option<String>);

/// The layers tree flattened into rows, top to bottom, rebuilt only when its key
/// changes: the walk is linear in the document, and a frame draws only the rows in
/// view.
#[derive(Default)]
pub(crate) struct FlatTree {
    key: Option<FlatKey>,
    rows: std::rc::Rc<[FlatRow]>,
    /// Each row's index in `rows`.
    index: HashMap<NodeId, usize>,
    /// Whether every container is folded, keyed without the search, which does
    /// not change the answer.
    all_folded: Option<((u64, NodeId, u64), bool)>,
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
        if let Some(drag) = self.layer_drag.as_mut() {
            drag.lit = drag.target.map(|t| t.parent);
            drag.target = None;
            drag.refused = None;
            ui.ctx().request_repaint();
        }
        self.sync_tree_to_selection();
        // An empty search box is not a search.
        let needle = self
            .layer_filter
            .as_ref()
            .map(|f| f.trim().to_lowercase())
            .filter(|f| !f.is_empty());
        let searching = needle.is_some();
        let flat = self.flat_rows(needle);

        // Measured afresh by the rows in view; the scroll area lays out next frame's.
        let was_w = std::mem::take(&mut self.layers_tree_w);
        // Every row, for the guides and the drop hint ([`TreeRow`]).
        let drawn = if searching && flat.is_empty() {
            ui.add_space(6.0);
            crate::ui::empty_note(ui, "No layers match");
            Vec::new()
        } else {
            self.tree_rows(ui, &flat)
        };
        if self.layers_tree_w != was_w {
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
            self.layers_range_anchor = Some(id);
            return;
        }
        if shift {
            let flat = &self.layers_flat;
            let anchor = self
                .layers_range_anchor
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
            self.layers_range_anchor = Some(id);
            return;
        }
        self.session.selection.set_one(id);
        self.layers_range_anchor = Some(id);
    }

    /// The rows the tree is showing, top to bottom, flattened once per change of
    /// [`FlatKey`] and shared by the drawing and a Shift-click's range, so a range
    /// cannot take a row the user cannot see.
    fn flat_rows(&mut self, needle: Option<String>) -> std::rc::Rc<[FlatRow]> {
        let key = (
            self.session.revision(),
            self.session.page,
            self.collapsed.stamp,
            needle,
        );
        if self.layers_flat.key.as_ref() != Some(&key) {
            let shown = key.3.as_deref().map(|n| self.matching_rows(n));
            let mut rows = Vec::new();
            self.flatten(self.session.page, 0, shown.as_ref(), &mut rows);
            self.layers_flat.index = rows.iter().enumerate().map(|(i, r)| (r.id, i)).collect();
            self.layers_flat.rows = rows.into();
            self.layers_flat.key = Some(key);
        }
        self.layers_flat.rows.clone()
    }

    fn flatten(
        &self,
        id: NodeId,
        depth: usize,
        shown: Option<&HashSet<NodeId>>,
        out: &mut Vec<FlatRow>,
    ) {
        if let Some(rows) = shown
            && !rows.contains(&id)
        {
            return;
        }
        let Some(node) = self.session.doc.get(id) else {
            return;
        };
        // A chart is one row: its parts are derived and never listed. A list
        // lists its template and not its copies, which are made from it.
        let copies: &[NodeId] = node.list().map_or(&[], |l| l.copies.as_slice());
        let children: Vec<NodeId> = match shown {
            _ if node.chart().is_some() => Vec::new(),
            _ if !copies.is_empty() => node
                .children()
                .iter()
                .copied()
                .filter(|c| !copies.contains(c) && shown.is_none_or(|rows| rows.contains(c)))
                .collect(),
            Some(rows) => node
                .children()
                .iter()
                .copied()
                .filter(|c| rows.contains(c))
                .collect(),
            None => node.children().to_vec(),
        };
        if depth > 0 {
            let has_children = !children.is_empty();
            // A filter forces every branch open.
            let expanded = has_children && (shown.is_some() || !self.collapsed.contains(&id));
            out.push(FlatRow {
                id,
                depth,
                has_children,
                // A boolean takes a drop like a group does: its children are its
                // operands. A chart takes none: only its regeneration writes inside.
                container: node.chart().is_none()
                    && matches!(
                        node.kind(),
                        NodeKind::Group | NodeKind::Artboard { .. } | NodeKind::Boolean { .. }
                    ),
                expanded,
            });
            if !expanded {
                return;
            }
        }
        // Reversed: `children` is z-order with the last entry nearest the viewer
        // (§5.3). Every index this file computes stays a model index; only the
        // walk is flipped, so the drop-target maths mirrors it.
        for child in children.into_iter().rev() {
            self.flatten(child, depth + 1, shown, out);
        }
    }

    /// Lay the tree out: one allocation for the whole column, a [`TreeRow`] for
    /// every row by arithmetic, and widgets and ink only for the rows in view.
    ///
    /// Each row's widget id is its layer's ([`row_id`]), not the layout's next auto
    /// id, which would shift with the first row in view and so drop a held drag.
    /// Two kinds of row outside the view still take theirs: the one being renamed,
    /// painted so its field keeps focus, and a dragged one, so the drag survives
    /// scrolling it away.
    fn tree_rows(&mut self, ui: &mut egui::Ui, flat: &[FlatRow]) -> Vec<TreeRow> {
        if flat.is_empty() {
            return Vec::new();
        }
        let gap = ui.spacing().item_spacing.y;
        let pitch = ROW_H + gap;
        let ppp = ui.ctx().pixels_per_point();
        let width = ui.available_width();
        let (_, column) = ui.allocate_space(egui::vec2(width, flat.len() as f32 * pitch - gap));
        let mut rows: Vec<TreeRow> = flat
            .iter()
            .enumerate()
            .map(|(i, f)| {
                let rect = egui::Rect::from_min_size(
                    egui::pos2(column.left(), column.top() + i as f32 * pitch),
                    egui::vec2(width, ROW_H),
                );
                TreeRow {
                    id: f.id,
                    rect,
                    depth: f.depth,
                    lead: row_lead(rect.left(), f.depth, f.has_children),
                    elbow: elbow_y(rect, ppp),
                    selected: false,
                    hovered: false,
                    container: f.container,
                    closed: f.container && f.has_children && !f.expanded,
                }
            })
            .collect();
        let mut topmost = None::<usize>;
        for id in self.session.selection.ids() {
            if let Some(&i) = self.layers_flat.index.get(id) {
                rows[i].selected = true;
                topmost = Some(topmost.map_or(i, |t| t.min(i)));
            }
        }
        if let Some(i) = topmost {
            self.scroll_to_selected_row(ui, rows[i].rect);
        }

        let index = &self.layers_flat.index;
        let clip = ui.clip_rect();
        let first = rows.partition_point(|r| r.rect.bottom() < clip.top());
        let end = rows
            .partition_point(|r| r.rect.top() <= clip.bottom())
            .max(first);
        let mut paint: Vec<usize> = (first..end).collect();
        if let Some((n, _)) = &self.renaming_layer
            && let Some(&i) = index.get(n)
            && !paint.contains(&i)
        {
            paint.push(i);
        }
        // The row the keyboard is on, too, so scrolling it away keeps its focus;
        // after a delete, scrolled to now that the rows it took are gone.
        let focused = ui.ctx().memory(|m| m.focused());
        let (on, scroll) = self.layers_focused_row.take().unzip();
        if let Some(n) = on.filter(|n| focused == Some(row_id(*n)))
            && let Some(&i) = index.get(&n)
        {
            if !paint.contains(&i) {
                paint.push(i);
            }
            if scroll == Some(true) {
                ui.scroll_to_rect(rows[i].rect, None);
            }
        }
        if let Some(drag) = &self.layer_drag {
            for id in &drag.ids {
                if let Some(&i) = index.get(id)
                    && !paint.contains(&i)
                {
                    ui.interact(rows[i].rect, row_id(*id), egui::Sense::click_and_drag());
                }
            }
        }
        let stamp = self.collapsed.stamp;
        for i in paint {
            self.layers_row(ui, flat[i], &mut rows[i]);
        }
        // A focused row's `↑`/`↓`: the next row may be out of view and undrawn, so
        // it is registered here, focused and scrolled to. Registered first: AccessKit
        // panics on a focus that names no widget of this frame.
        if let Some((from, step)) = self.layers_focus_step.take()
            && let Some(i) = flat.iter().position(|r| r.id == from)
        {
            // The nearest row that way whose layer is still there, else the other way
            // after a delete: one also takes an open group's own rows.
            let doc = &self.session.doc;
            let alive = |j: usize| doc.get(flat[j].id).is_some();
            let nearest = |step: isize| {
                let mut j = i;
                loop {
                    let k = j.saturating_add_signed(step).min(flat.len() - 1);
                    if k == j {
                        return None;
                    }
                    j = k;
                    if alive(j) {
                        return Some(j);
                    }
                }
            };
            let step = isize::from(step);
            let to = nearest(step).or_else(|| (!alive(i)).then(|| nearest(-step)).flatten());
            if let Some(j) = to {
                let to = row_id(flat[j].id);
                ui.interact(rows[j].rect, to, egui::Sense::click_and_drag());
                ui.memory_mut(|m| m.request_focus(to));
                // After a delete this frame's rows still hold the deleted ones, so
                // the scroll waits for the next frame's (above).
                let deleted = !alive(i);
                if !deleted {
                    ui.scroll_to_rect(rows[j].rect, None);
                }
                self.layers_focused_row = Some((flat[j].id, deleted));
            }
        }
        // A caret clicked this frame folds rows the walk has already placed.
        if self.collapsed.stamp != stamp {
            ui.ctx().request_repaint();
        }
        rows
    }

    /// The in-place rename field, laid over the row where its name was.
    ///
    /// Buffered, so one rename is one undo step. Enter and clicking away keep it;
    /// Escape or an empty name discards it.
    fn layer_rename_field(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        row: egui::Rect,
        (left, right): (f32, f32),
    ) {
        let Some((_, text)) = &self.renaming_layer else {
            return;
        };
        let mut buf = text.clone();
        // Focus is requested here, once, on the frame the field first draws:
        // requesting it when a door opens the rename hands AccessKit a
        // focused id with no node, and `accesskit_consumer` panics. It must stay a
        // one-shot; re-requesting whenever focus is absent would regrab it on the
        // frame Enter or Escape takes it away.
        let fid = rename_field_id(id);
        if crate::ui::widget_rect(ui.ctx(), fid).is_none() {
            ui.ctx().memory_mut(|m| m.request_focus(fid));
        }
        // Sits where the painted name sat — see `rename_field_rect`.
        let field = rename_field_rect(row, left, right);
        let resp = crate::ui::label_edit(ui, field, &mut buf, fid);
        if let Some((_, stored)) = &mut self.renaming_layer {
            *stored = buf.clone();
        }

        // A press anywhere else ends the rename: hand-painted surfaces never take
        // focus themselves. Gated on the field holding focus, so the double-click
        // that opened it cannot close it.
        if resp.has_focus() {
            let pressed_elsewhere = ui.input(|i| i.pointer.any_pressed())
                && ui
                    .ctx()
                    .pointer_interact_pos()
                    .is_none_or(|p| !field.contains(p));
            if pressed_elsewhere {
                ui.ctx()
                    .memory_mut(|m| m.surrender_focus(rename_field_id(id)));
            }
        }

        // Escape is read before the commit: once focus is gone it is the only
        // thing saying which of the two happened.
        if resp.lost_focus() {
            let cancelled = ui.input(|i| i.key_pressed(egui::Key::Escape));
            let name = buf.trim().to_string();
            self.renaming_layer = None;
            if !cancelled
                && !name.is_empty()
                && self.session.doc.get(id).is_some_and(|n| n.name() != name)
            {
                self.session.name_step("Rename", icon::CURSOR_TEXT);
                self.session
                    .commit(Transaction(vec![Operation::SetName { id, name }]));
            }
        }
    }

    /// Follow a selection made somewhere else — almost always the canvas: on the
    /// frame it changed, open what it is buried in and ask to scroll to it. Only a
    /// change of selection re-opens anything; a frame the user collapsed with the
    /// selection inside stays closed.
    fn sync_tree_to_selection(&mut self) {
        let current = self.session.selection.ids().to_vec();
        if current == self.layers_synced_selection {
            return;
        }
        self.layers_synced_selection = current.clone();
        for id in &current {
            // The whole chain, no early exit: an open frame can sit inside a closed one.
            for p in self.session.doc.ancestors(*id) {
                self.collapsed.remove(&p);
            }
        }
        self.scroll_layers_to_selection = !current.is_empty();
    }

    // The drag-to-edge autoscroll lives in `app::layers_panel`, not here (§15 D576).

    /// Fold every container, or unfold them all when nothing is folded.
    pub(crate) fn toggle_collapse_all(&mut self) {
        let containers = self.tree_containers();
        let anything_open = containers.iter().any(|id| !self.collapsed.contains(id));
        if anything_open {
            self.collapsed.extend(containers);
        } else {
            self.collapsed.clear();
        }
    }

    /// Fold every container, whatever state the tree is in. Unlike
    /// [`Self::toggle_collapse_all`] it is unconditional, which
    /// `prefs::Prefs::collapse_groups_on_open` needs right after
    /// `reset_transient_state` empties `collapsed`.
    pub(crate) fn collapse_all(&mut self) {
        let containers = self.tree_containers();
        self.collapsed.extend(containers);
    }

    /// Every node in the tree that has children, root excluded — the things a
    /// caret can fold.
    fn tree_containers(&self) -> Vec<NodeId> {
        let root = self.session.page;
        mastik_core::subtree_nodes(&self.session.doc, &[root])
            .into_iter()
            .filter(|id| {
                *id != root
                    && self
                        .session
                        .doc
                        .get(*id)
                        .is_some_and(|n| n.chart().is_none() && !n.children().is_empty())
            })
            .collect()
    }

    /// Whether every container in the tree is folded — what the collapse-all
    /// button reads to decide which way it points. Goes through
    /// [`Self::tree_containers`] so the glyph and [`Self::toggle_collapse_all`]'s
    /// action cannot disagree about what counts as a container (§15 D674); it is the
    /// exact negation of `anything_open`.
    ///
    /// Asked every frame by the header, so the answer is kept until the document,
    /// the page or the folds change.
    pub(crate) fn tree_is_all_collapsed(&mut self) -> bool {
        let key = (
            self.session.revision(),
            self.session.page,
            self.collapsed.stamp,
        );
        if let Some((k, folded)) = self.layers_flat.all_folded
            && k == key
        {
            return folded;
        }
        let folded = self
            .tree_containers()
            .iter()
            .all(|id| self.collapsed.contains(id));
        self.layers_flat.all_folded = Some((key, folded));
        folded
    }

    /// Rows to show for a name filter: every node whose name matches, plus the
    /// ancestors needed to reach it. Non-matching descendants are dropped.
    fn matching_rows(&self, needle: &str) -> HashSet<NodeId> {
        let doc = &self.session.doc;
        let mut keep = HashSet::new();
        for id in name_hits(doc, self.session.page, needle) {
            keep.insert(id);
            // Stop at the first ancestor already recorded: whenever one was
            // added, its own ancestors were added with it.
            for p in doc.ancestors(id) {
                if !keep.insert(p) {
                    break;
                }
            }
        }
        keep
    }

    /// One row in view: its widget, its ink and what a press on it does. `row` is
    /// its [`TreeRow`], placed by [`Self::tree_rows`]; the row records whether it is
    /// selected and hovered for the guides.
    fn layers_row(&mut self, ui: &mut egui::Ui, f: FlatRow, row: &mut TreeRow) {
        let FlatRow {
            id,
            depth,
            has_children,
            expanded,
            ..
        } = f;
        let Some(node) = self.session.doc.get(id) else {
            return;
        };
        // What the layer shows, a bound visibility resolved (§15 D1059); the eye's
        // click writes the opposite, which detaches the binding.
        let visible = self.session.doc.shown(id);
        // Bound to a boolean variable, the eye stays drawn in the capsule (§15 D1060).
        let bound_eye = node.visible_var().is_some();
        let locked = node.locked();
        let name = node.name().to_string();
        let (glyph, mut glyph_col) = node_icon(node);
        // A main or an instance wears the hexagon in place of its kind's glyph (§15
        // D981): filled for a main (`ui::paint_hexagon_filled`), outline for an
        // instance, neutral selected or not.
        let hexagon = if node.component() {
            Some(true)
        } else if mastik_core::component::instance_root(&self.session.doc, id) == Some(id) {
            Some(false)
        } else {
            None
        };
        let glyph = if hexagon.is_some() {
            icon::HEXAGON
        } else {
            glyph
        };
        // A layer whose picture cannot be drawn wears the warning colour (§15 D179),
        // and so does a boolean the arithmetic gave up on (§15 D239). That is
        // `boolean_failed`, never "the outline is missing": an empty intersection is
        // on purpose.
        if picture_missing(self.canvas.images(), node) || self.session.resolved.boolean_failed(id) {
            glyph_col = theme::color::warn();
        }
        // Cloned so the node's borrow ends before the painting below.
        let picture = picture_of(node).cloned();
        let is_slice = matches!(node.kind(), NodeKind::Slice { .. });
        // The right-hand end of a resting row: one slot (the one the eye and lock
        // take over on hover) for several remarks, in priority order — mask (a mask
        // draws nothing, so its row is the only sign the layer exists), a folded
        // set's variant count, `{}` for a component-property binding, the HTML
        // element's tag, a brush's link or wearers, a pattern's source, a list's rows, then a
        // frame's size, a subtract's base or a mirrored path's mirror.
        let doc = &self.session.doc;
        let set_count = (node.set().is_some() && self.collapsed.contains(&id))
            .then(|| mastik_core::variant::variants(doc, id).len());
        let bound = mastik_core::variant::owner_above(doc, id)
            .and_then(|o| doc.get(o))
            .is_some_and(|o| o.props().iter().any(|p| p.bound.contains(&id)));
        let wearers = self
            .session
            .resolved
            .brushed()
            .filter(|(_, brush)| *brush == id)
            .count();
        let mut brush_tip = None;
        let tilers = pattern_users(ui.ctx(), doc, self.session.revision())
            .get(&id)
            .copied()
            .unwrap_or(0);
        // In Motion mode a layer the shown timeline animates carries a key.
        let keyed = self.motion_mode()
            && self.session.motion.scope.is_some_and(|s| {
                crate::motion::on_scope(doc, id, s)
                    && !crate::motion::own_tracks(doc, s, id).is_empty()
            });
        let badge = if node.mask() {
            Some(RowBadge::Icon(icon::MASK, BADGE_MASK))
        } else if keyed {
            Some(RowBadge::Icon(icon::KEYFRAME, BADGE_BASE))
        } else if let Some(n) = set_count {
            Some(RowBadge::Text(match n {
                1 => "1 variant".to_string(),
                n => format!("{n} variants"),
            }))
        } else if bound {
            Some(RowBadge::Icon(icon::PROPERTY_BOUND, BADGE_BOUND))
        } else if let Some(tag) = element_tag(doc, node) {
            // What the layer is in code, where that is not a plain element.
            Some(RowBadge::Text(tag.to_string()))
        } else if let Some(link) = node.brush().filter(|l| doc.contains(l.of)) {
            // The brush it wears.
            Some(RowBadge::Text(
                crate::private::layer(doc, link.of).into_owned(),
            ))
        } else if wearers > 0 {
            // How many layers wear it.
            brush_tip = Some(match wearers {
                1 => "The brush of 1 layer".to_string(),
                n => format!("The brush of {n} layers"),
            });
            Some(RowBadge::Text(format!("brush · {wearers}")))
        } else if tilers > 0 {
            // A pattern's source, so deleting it is no surprise.
            brush_tip = Some(match tilers {
                1 => "Tiled as a pattern by 1 layer".to_string(),
                n => format!("Tiled as a pattern by {n} layers"),
            });
            Some(RowBadge::Text("pattern".to_string()))
        } else if node.list().is_some() {
            // A list's rows in its canvas tab's words, in place of its size.
            Some(RowBadge::Text(crate::data::lists::list_count(doc, id).0))
        } else {
            // The frame's used size (§15 D868): where container layout put it.
            match self.session.resolved.used_kind_of(node) {
                NodeKind::Artboard { size, .. } => Some(RowBadge::Text(format!(
                    "{} × {}",
                    size.width as i64, size.height as i64
                ))),
                NodeKind::Path { mirror, .. }
                    if mirror.is_radial() && !subtract_base(doc, node) =>
                {
                    Some(RowBadge::Icon(icon::RADIAL_SYMMETRY, BADGE_RADIAL))
                }
                NodeKind::Path { mirror, .. } if !mirror.is_none() && !subtract_base(doc, node) => {
                    Some(RowBadge::Icon(icon::FLIP_HORIZONTAL, BADGE_MIRROR))
                }
                _ => subtract_base(&self.session.doc, node)
                    .then_some(RowBadge::Icon(icon::DIAMOND, BADGE_BASE)),
            }
        };
        // A glyph badge's words, and a brush's count, for the row's tooltip:
        // hovered, the eye and lock take the badge's slot, so the badge itself is
        // never under the pointer.
        let badge_tip: Option<String> = match &badge {
            Some(RowBadge::Icon(g, _)) if *g == icon::MASK => Some("A mask".into()),
            Some(RowBadge::Icon(g, _)) if *g == icon::PROPERTY_BOUND => {
                Some("Bound to a component property".into())
            }
            Some(RowBadge::Icon(g, _)) if *g == icon::DIAMOND => {
                Some("The subtraction's base".into())
            }
            Some(RowBadge::Icon(g, _)) if *g == icon::KEYFRAME => {
                Some("Animated on this timeline".into())
            }
            Some(RowBadge::Icon(g, _)) if *g == icon::FLIP_HORIZONTAL => {
                Some("Mirrored path".into())
            }
            Some(RowBadge::Icon(g, _)) if *g == icon::RADIAL_SYMMETRY => {
                Some("Path repeated around a centre".into())
            }
            _ => brush_tip,
        };
        // (node borrow ends here — safe to mutate self below)

        let selected = self.session.selection.contains(id);
        // The row's component mark (§15 D981): `+` for a layer of an instance's
        // own, a dot for an override — on the holding row while expanded, on a
        // collapsed row for anything inside differing from its main. A parent
        // whose children differ (removed or reordered) carries the dot too, with
        // a tooltip naming what; collapsed, it counts the whole subtree (§15
        // D1003 (9), D1004 (2), `child_drift_of`).
        let (mark, children_tip) = {
            let doc = &self.session.doc;
            let in_instance = doc
                .get(id)
                .and_then(|n| n.parent())
                .and_then(|p| mastik_core::component::instance_root(doc, p))
                .is_some();
            let local = in_instance
                && doc.get(id).is_some_and(|n| {
                    n.link()
                        .is_none_or(|l| doc.get(l).is_some_and(|l| l.component()))
                });
            let copy = in_instance || hexagon == Some(false);
            let children = if copy && !local {
                self.child_drift_of(id)
            } else {
                Default::default()
            };
            let own: usize = mastik_core::reset::overrides(&self.session.doc, id)
                .iter()
                .map(|o| o.units)
                .sum();
            let mark = if local {
                Some(RowMark::Local)
            } else if has_children && !expanded && copy {
                let d = self.drift_of(id);
                (d.any() || d.local > 0).then_some(RowMark::Override)
            } else {
                (children.any() || own > 0).then_some(RowMark::Override)
            };
            (mark, mark_tip(mark, children, own))
        };

        let rect = row.rect;
        let resp = ui.interact(rect, row_id(id), egui::Sense::click_and_drag());
        // The mark's and the badge's words, on the row they sit on.
        let tip = match (&children_tip, badge_tip) {
            (Some(m), Some(b)) => Some(format!("{b}\n{m}")),
            (Some(m), None) => Some(m.clone()),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };
        let hovered = resp.hovered();
        let being_dragged = self
            .layer_drag
            .as_ref()
            .is_some_and(|d| d.ids.contains(&id));

        // The drop target is read in [`MastikApp::drop_hint`] from the rects this
        // walk collects, against `pointer_interact_pos`, never `resp.hovered()`:
        // during a drag egui reports only the dragged widget as hovered (§15 D19).

        // Asked before the painter is taken, for the borrows. `None` for no
        // picture, one the store cannot draw, or one the pass's budget deferred
        // (all fall back to the glyph), and never for a main or an instance,
        // whose hexagon is the row's component mark (§15 D981).
        let thumb = picture
            .as_ref()
            .filter(|_| wears_thumbnail(hexagon))
            .and_then(|b| {
                self.thumbs
                    .texture(ui.ctx(), self.canvas.images(), &b.image, THUMB)
            });
        // The part of the row in view, inset by the tree's padding: the row is as
        // wide as the widest name in view and scrolls sideways under it, while
        // the tint, the controls, the badge and the mark stay pinned to it.
        // The view itself, not its overlap with the row: scrolled to the end, the
        // row can stop a few points short of the view, and the controls with it.
        let band = egui::Rect::from_x_y_ranges(self.tree_band_x(rect), rect.y_range());
        // Scrolled sideways, nothing of the row draws in the gutter beside its tint.
        let clip = ui.painter().clip_rect();
        let clipped = ui.painter().with_clip_rect(
            egui::Rect::from_x_y_ranges(band.x_range(), clip.y_range()).intersect(clip),
        );
        let p = &clipped;
        let r4 = egui::CornerRadius::same(crate::ui::LIST_ROW_RADIUS);
        if let Some(tint) = row_tint(being_dragged, selected, hovered) {
            p.rect_filled(band, r4, tint);
        }
        let cy = rect.center().y;
        let left = rect.left();
        let caret_x = caret_column(left, depth);
        // Right-side controls: eye / lock (on hover, or when toggled off),
        // [`EYE_PITCH`] apart. Their x's are worked out before the caret is
        // painted because all three go into one [`RowTargets`].
        let right = band.right();
        let lock_x = right - LOCK_INSET;
        let eye_x = lock_x - EYE_PITCH;
        // Also while bound (§15 D1060), as a hidden layer's eye is.
        // The keyboard on the row shows them as the pointer does: they are its keys.
        let near = hovered || resp.has_focus();
        let show_eye = near || !visible || bound_eye;
        let show_lock = near || locked;
        let targets = RowTargets {
            caret: has_children.then_some(caret_x),
            eye: show_eye.then_some(eye_x),
            // Not gated on `show_lock`: a press only arrives with the pointer on
            // the row, which is what `show_lock` already means.
            lock: Some(lock_x),
        };
        // The control the pointer is on, as opposed to the row (§15 D246).
        let under = resp.hover_pos().and_then(|q| targets.at(q.x));
        // The eye and the lock name their act, as the menu and the undo step do;
        // elsewhere the row says its mark's and its badge's words.
        use crate::input::{Action, tip as chord_tip};
        let tip = match under {
            Some(RowHit::Eye) if show_eye => Some(match visible {
                true => chord_tip("Hide", Action::ToggleHidden),
                false => chord_tip("Show", Action::ToggleHidden),
            }),
            Some(RowHit::Lock) => Some(match locked {
                true => chord_tip("Unlock", Action::ToggleLocked),
                false => chord_tip("Lock", Action::ToggleLocked),
            }),
            _ => tip,
        };
        let resp = match &tip {
            Some(tip) => resp.on_hover_text(tip),
            None => resp,
        };
        // A hovered control lights to `strong()` from every resting colour, with
        // no ground behind it (the row has its own hover ground).
        let lit = |on: bool, resting: egui::Color32| {
            if on { theme::text::strong() } else { resting }
        };
        if has_children {
            p.text(
                egui::pos2(caret_x, cy),
                egui::Align2::CENTER_CENTER,
                if expanded {
                    icon::CARET_DOWN
                } else {
                    icon::CARET_RIGHT
                },
                theme::icon_font(crate::ui::FOLD_CARET_PT),
                lit(under == Some(RowHit::Caret), theme::text::dim()),
            );
        }
        // A childless row reclaims the caret's 16px, except at the top level,
        // where a frame with a caret would sit right of the loose shape above
        // it and look like its child: depth 1 always leaves the room.
        let caret_room = has_children || depth == 1;
        let icon_x = left + icon_offset(depth, caret_room);
        row.selected = selected;
        row.hovered = hovered;
        // Not during a row drag: the drop line is the answer then.
        if hovered && !selected && self.layer_drag.is_none() {
            self.layers_hover = Some(id);
        }
        // A locked or hidden layer is drawn at 40% throughout, glyph and name,
        // and so is a slice, which never shows.
        let dimmed = locked || !visible || is_slice;
        // The container an in-flight drop would land in: the line says where
        // but not which group, so its text and icon go blue. A frame behind the
        // line ([`LayerDrag::lit`]).
        let drop_host = self.layer_drag.as_ref().is_some_and(|d| d.lit == Some(id));
        // A selected row wears the selection hue, not the chrome accent. The
        // drop host outranks selection and dimming (a drag is a question asked
        // now, §15 D331; a hidden group still takes children). The name takes
        // its glyph's ink: blue, or white beside a component's hexagon.
        let name_col = match (drop_host, selected, dimmed) {
            (true, ..) => color::select_ink(),
            (_, true, _) if hexagon.is_some() => color::text(),
            (_, true, _) => color::select_ink(),
            (_, false, true) => theme::text::off(),
            (_, false, false) => theme::text::muted(),
        };
        let glyph_col = match (drop_host, selected, dimmed) {
            (true, ..) => color::select_ink(),
            (_, true, _) if hexagon.is_some() => theme::text::strong(),
            (_, true, _) => color::select_ink(),
            (_, false, true) => dim_to(glyph_col, 102),
            (_, false, false) => glyph_col,
        };
        match thumb {
            // Centred where the glyph would be, as it replaces it. Rounded by
            // the tessellator, not `ui::mask_corners`, which paints corners in
            // the ground colour and a row has three grounds.
            Some(id) => {
                p.add(egui::Shape::Rect(
                    egui::epaint::RectShape::filled(
                        egui::Rect::from_center_size(
                            egui::pos2(icon_x, cy),
                            egui::vec2(THUMB, THUMB),
                        ),
                        egui::CornerRadius::same(THUMB_RADIUS),
                        thumb_tint(dimmed, picture.as_ref()),
                    )
                    .with_texture(id, crate::thumbs::FULL_UV),
                ));
            }
            None if hexagon == Some(true) => {
                crate::ui::paint_hexagon_filled(p, egui::pos2(icon_x, cy), ICON_PT, glyph_col);
            }
            None => {
                p.text(
                    egui::pos2(icon_x, cy),
                    egui::Align2::CENTER_CENTER,
                    glyph,
                    theme::icon_font(ICON_PT),
                    glyph_col,
                );
            }
        }
        // The badge is laid out before the name, which is covered short of it. Drawn
        // only while neither lock is: they share the row's end.
        let badge = badge.filter(|_| !locked && !show_lock).map(|b| {
            // One layout for both, differing only in the font.
            let (s, font, worded) = match b {
                RowBadge::Text(s) => (s, egui::FontId::proportional(crate::ui::CAPTION_PT), true),
                RowBadge::Icon(g, size) => (g.to_string(), theme::icon_font(size), false),
            };
            let galley = p.layout_no_wrap(s, font, theme::text::faint());
            // Clear of a component mark, which holds the very edge.
            let edge = if mark.is_some() { MARK_SLOT } else { 4.0 };
            // A worded badge ends before a resting eye (`bound_eye_tests`). A glyph
            // badge sits centred where the lock that takes its slot on hover is,
            // so the swap does not jump.
            let right = match (worded, show_eye) {
                (true, true) => eye_x - BOUND_EYE.x / 2.0 - 4.0,
                (true, false) => right - edge,
                (false, _) => lock_x + galley.size().x / 2.0,
            };
            (galley, right)
        });
        let name_right = name_limit(NameLimit {
            row_right: right,
            mark: mark.is_some(),
            lock: (show_lock || locked).then_some(lock_x),
            eye: show_eye.then_some((eye_x, bound_eye)),
            badge_left: badge.as_ref().map(|(g, right)| right - g.size().x),
        });
        let renaming = matches!(&self.renaming_layer, Some((n, _)) if *n == id);
        if !renaming {
            // Whole, never cut: the tree scrolls sideways to the rest.
            let x = icon_x + NAME_GAP;
            let galley = p.layout_no_wrap(
                name.to_string(),
                egui::FontId::proportional(crate::ui::CONTROL_PT),
                name_col,
            );
            let name_end = x + galley.size().x;
            // Clipped where the cover turns solid: the cover's right corners are
            // rounded to the row's, and a name running under them would show
            // through as a sliver at the panel's edge.
            let mut name_clip = p.clip_rect();
            name_clip.max.x = name_clip.max.x.min(name_right - COVER_PAD + 1.0);
            p.with_clip_rect(name_clip).galley(
                egui::pos2(x, cy - galley.size().y / 2.0),
                galley,
                name_col,
            );
            // Room for the whole name and, scrolled to its end, a hovered row's
            // eye and lock after it. Hovered whatever the row is now, so a
            // hover does not change the width.
            let controls = right
                - name_limit(NameLimit {
                    row_right: right,
                    mark: mark.is_some(),
                    lock: Some(lock_x),
                    eye: Some((eye_x, bound_eye)),
                    badge_left: None,
                });
            self.layers_tree_w = self.layers_tree_w.max(name_end - rect.left() + controls);
            // From where the clip cuts, so no name ends in a hard cut.
            if name_end > name_right - COVER_PAD {
                let ground = row_ground(being_dragged, selected, hovered);
                cover_row_end(p, band, name_right, ground);
            }
        }

        if show_eye {
            // Bound, in the capsule (§15 D1060): `text_a(28)`, 44 under the
            // pointer. The click still writes the other value, which detaches.
            if bound_eye {
                let fill = if under == Some(RowHit::Eye) { 44 } else { 28 };
                p.rect_filled(
                    egui::Rect::from_center_size(egui::pos2(eye_x, cy), BOUND_EYE),
                    BOUND_EYE.y / 2.0,
                    theme::color::text_a(fill),
                );
            }
            p.text(
                egui::pos2(eye_x, cy),
                egui::Align2::CENTER_CENTER,
                if visible { icon::EYE } else { icon::EYE_SLASH },
                theme::icon_font(ICON_PT),
                lit(
                    under == Some(RowHit::Eye),
                    if visible {
                        theme::text::dim()
                    } else {
                        theme::text::off()
                    },
                ),
            );
        }
        // An optical lift: a point up sits the lock level with the eye beside it.
        let lock_at = egui::pos2(lock_x, cy - 1.0);
        if locked {
            // A locked layer wears a filled lock permanently, legible while
            // scanning rather than only on hover.
            crate::ui::paint_lock_filled(
                p,
                lock_at,
                ICON_PT,
                lit(under == Some(RowHit::Lock), theme::text::muted()),
                0.0,
            );
        } else if show_lock {
            p.text(
                lock_at,
                egui::Align2::CENTER_CENTER,
                icon::LOCK_SIMPLE_OPEN,
                theme::icon_font(ICON_PT),
                lit(under == Some(RowHit::Lock), theme::text::dim()),
            );
        } else if let Some((galley, right)) = badge {
            let at = egui::Align2::RIGHT_CENTER
                .anchor_size(egui::pos2(right, cy), galley.size())
                .min;
            p.galley(at, galley, theme::text::faint());
        }
        // The mark sits after the lock and eye at the row's very edge, and steps
        // aside while the row is hovered so the hover's controls stand alone; its
        // slot stays reserved, so the eye and lock do not move. The row's tooltip
        // says what the mark stood for (`mark_tip`).
        if let Some(m) = mark.filter(|_| !hovered) {
            let at = egui::pos2(right - MARK_SLOT / 2.0 + 1.0, cy);
            match m {
                RowMark::Override => {
                    crate::ui::override_dot(p, at);
                }
                RowMark::Local => {
                    let s = egui::Stroke::new(1.2, theme::text::muted());
                    p.line_segment([at - egui::vec2(2.5, 0.0), at + egui::vec2(2.5, 0.0)], s);
                    p.line_segment([at - egui::vec2(0.0, 2.5), at + egui::vec2(0.0, 2.5)], s);
                }
            }
        }

        // Not while renaming: the text field owns the pointer then.
        if resp.drag_started() && !renaming {
            // Dragging something selected carries the set; anything else is
            // selected first, as the canvas does (`begin_select_drag`).
            let ids = if self.session.selection.contains(id) {
                build::outermost(&self.session.doc, self.session.selection.ids())
            } else {
                self.session.selection.set_one(id);
                // Tell the panel (§15 D581), or `sync_tree_to_selection` reads
                // this as news and recentres a partly visible row, scrolling the
                // tree out from under a held pointer.
                self.layers_synced_selection = self.session.selection.ids().to_vec();
                vec![id]
            };
            // The press origin, not the pointer now: egui reports a drag only
            // past its threshold, which would bake that slop into the indent.
            let grab_x = ui
                .input(|i| i.pointer.press_origin())
                .map_or(rect.left(), |p| p.x);
            self.layer_drag = Some(LayerDrag {
                ids,
                target: None,
                grab: (grab_x, depth),
                level: depth,
                lit: None,
                spring: None,
                refused: None,
            });
        }

        // Double-click renames in place. Counted by `ui::double_clicked`, so a
        // click on one row and a fast double-click on the next still renames
        // it (§15 D986).
        // So do `F2` and `Ctrl+R` on the focused row, the keys rename has elsewhere.
        if crate::ui::double_clicked(ui, &resp) || (!renaming && crate::ui::rename_key(ui, &resp)) {
            self.renaming_layer = Some((id, name.clone()));
            // Focus is the field's business: see `layer_rename_field`.
        }
        if renaming {
            self.layer_rename_field(ui, id, rect, (icon_x + NAME_GAP, name_right));
        }

        // The click that dismisses an open menu is spent dismissing it (R4), the
        // tab menu's included.
        let clicked =
            resp.clicked() && !renaming && self.context_menu.is_none() && !self.tabs.menu_was_up;
        // Noted for the next frame's walk, which keeps this row drawn out of view.
        if resp.has_focus() && self.layers_focused_row.is_none() {
            self.layers_focused_row = Some((id, false));
        }
        // The focused row's keys for its own controls: `→`/`←` open and fold it,
        // and the hide and lock chords act on this row, as its eye and lock do.
        let (keyed, step) = if renaming {
            (None, 0)
        } else {
            row_keys(ui, &resp, has_children, expanded)
        };
        if step != 0 {
            self.layers_focus_step = Some((id, step));
        }
        // `Delete` on the focused row deletes as the keymap's does: the selection when
        // the row is in it, else the row alone. The focus goes to the row that takes
        // its place, or the one above when it was the last.
        let delete = !renaming
            && resp.has_focus()
            && ui.input(|i| {
                i.modifiers.is_none()
                    && (i.key_pressed(egui::Key::Delete) || i.key_pressed(egui::Key::Backspace))
            });
        if delete {
            if !self.session.selection.contains(id) {
                self.session.selection.set_one(id);
                self.layers_synced_selection = self.session.selection.ids().to_vec();
            }
            self.delete_selection();
            if self.session.doc.get(id).is_none() {
                self.layers_focus_step = Some((id, 1));
            }
            return;
        }
        if clicked || keyed.is_some() {
            // `interact_pointer_pos`, not the hover-based `under`: they can
            // differ on a touch or click-through frame. A keyboard click has none
            // and selects.
            let hit = keyed.or_else(|| resp.interact_pointer_pos().and_then(|q| targets.at(q.x)));
            match hit {
                Some(RowHit::Caret) => {
                    if expanded {
                        self.collapsed.insert(id);
                    } else {
                        self.collapsed.remove(&id);
                    }
                }
                Some(RowHit::Eye) => self.layer_eye(id, visible),
                Some(RowHit::Lock) => {
                    match locked {
                        true => self.session.name_step("Unlock", icon::LOCK_SIMPLE_OPEN),
                        false => self.session.name_step("Lock", icon::LOCK_SIMPLE),
                    }
                    self.session.commit(Transaction(vec![Operation::SetLocked {
                        id,
                        locked: !locked,
                    }]));
                }
                None => self.select_from_row(id, ui),
            }
            // The panel made this selection itself, so it must not read as news
            // and scroll the row away.
            self.layers_synced_selection = self.session.selection.ids().to_vec();
        }

        // The panel's door (`docs/context-menus.md` §1): the only one that
        // reaches a locked or hidden layer, so its menu carries the full set,
        // including *Unlock* (§5.9, C4). C6 needs no code: the press already
        // committed any live rename (`layer_rename_field`).
        // Not after a cancelling right-click, which would reselect with no menu.
        if resp.secondary_clicked() && !self.gesture_cancelled {
            // C2, in the panel: a right-click on a row that is already part of
            // the selection acts on all of it.
            if !self.session.selection.contains(id) {
                self.session.selection.set_one(id);
                self.layers_synced_selection = self.session.selection.ids().to_vec();
            }
            self.open_context_menu(
                ui.ctx(),
                crate::menu::Target::Layer {
                    id,
                    door: crate::menu::Door::Panel,
                },
                None,
            );
        }
    }

    /// Scroll to the selection once, on the frame it changed; the topmost selected
    /// row wins. Only when the row is not wholly in view, and a jump, not a glide
    /// (§15 D1026). Up and down only: the row is as wide as the widest name, so
    /// asked of its whole box the scroll would also jump sideways every time.
    fn scroll_to_selected_row(&mut self, ui: &egui::Ui, rect: egui::Rect) {
        if !self.scroll_layers_to_selection {
            return;
        }
        self.scroll_layers_to_selection = false;
        let clip = ui.clip_rect();
        if rect.top() < clip.top() || rect.bottom() > clip.bottom() {
            ui.scroll_to_rect_animation(
                egui::Rect::from_x_y_ranges(clip.x_range(), rect.y_range()),
                Some(egui::Align::Center),
                egui::style::ScrollAnimation::none(),
            );
        }
    }

    /// What differs among the row `id`'s children, from `child_drift_cache` while
    /// the document is unchanged — the parent row's dot and tooltip (§15 D1003 (9))
    /// and what its *Restore children* is offered for. Its scope is the row's fold
    /// (§15 D1004 (2)): a [collapsed](Self::row_folded) row's whole subtree, an
    /// expanded row's own children.
    pub(crate) fn child_drift_of(&mut self, id: NodeId) -> mastik_core::reset::ChildDrift {
        let folded = self.row_folded(id);
        if let Some(d) = self.child_drift_cached(id, folded) {
            return d;
        }
        let d = child_drift_scoped(&self.session.doc, id, folded);
        self.child_drift_cache.1.insert((id, folded), d);
        d
    }

    /// [`Self::child_drift_of`] for a `&self` caller (the context menu), from the
    /// cache when it is current, computed on a miss.
    pub(crate) fn child_drift_read(&self, id: NodeId) -> mastik_core::reset::ChildDrift {
        let folded = self.row_folded(id);
        (self.child_drift_cache.0 == self.session.revision())
            .then(|| self.child_drift_cache.1.get(&(id, folded)).copied())
            .flatten()
            .unwrap_or_else(|| child_drift_scoped(&self.session.doc, id, folded))
    }

    /// The cache's answer for `(id, folded)`, emptying it first if the document
    /// has changed since it was filled.
    fn child_drift_cached(
        &mut self,
        id: NodeId,
        folded: bool,
    ) -> Option<mastik_core::reset::ChildDrift> {
        let rev = self.session.revision();
        if self.child_drift_cache.0 != rev {
            self.child_drift_cache = (rev, Default::default());
        }
        self.child_drift_cache.1.get(&(id, folded)).copied()
    }

    /// Whether the row `id` is drawn collapsed — it has children, the user folded
    /// it, and no search is open. Scopes the row's tooltip and *Restore children*
    /// (§15 D1004 (2)) from either door, canvas menu included.
    pub(crate) fn row_folded(&self, id: NodeId) -> bool {
        let searching = self
            .layer_filter
            .as_ref()
            .is_some_and(|f| !f.trim().is_empty());
        !searching
            && self.collapsed.contains(&id)
            && self
                .session
                .doc
                .get(id)
                .is_some_and(|n| !n.children().is_empty())
    }

    /// The x-range of the tree in view, inset by its padding: where a row's tint,
    /// controls and drop hints sit, whatever the sideways scroll. `row` stands in
    /// before the view is known.
    fn tree_band_x(&self, row: egui::Rect) -> egui::Rangef {
        let pad = f32::from(TREE_PAD_X);
        self.layers_view_x.map_or(row.x_range(), |v| {
            egui::Rangef::new(v.min + pad, v.max - pad)
        })
    }
}

#[cfg(test)]
mod rename_layout_tests {
    use super::*;

    use crate::app::MastikApp;
    use crate::input::Action;
    use mastik_core::kurbo::Size;

    /// A headless app holding one rect at the root, and that rect's id.
    fn app_with_a_layer(ctx: &egui::Context) -> (MastikApp, NodeId) {
        theme::install(ctx);
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(9);
        let root = ids.mint();
        let mut doc = mastik_core::Document::new(root);
        let rect = ids.mint();
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id: rect,
            parent: root,
            index: 0,
            kind: NodeKind::Rect {
                size: Size::new(10.0, 10.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: None,
        }]))
        .expect("a rect");
        app.session.adopt_document(doc, None);
        (app, rect)
    }

    /// One frame of the layers tree, wide enough for a row.
    fn frame(app: &mut MastikApp, ctx: &egui::Context) -> egui::FullOutput {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::pos2(0.0, 0.0),
                egui::vec2(300.0, 600.0),
            )),
            ..Default::default()
        };
        ctx.run_ui(input, |ui| app.layers_tree(ui))
    }

    /// The field asks for the caret on the frame it first draws, and never again.
    /// flip: re-request whenever the field lacks focus → the rename can never be
    /// committed or left.
    #[test]
    fn the_rename_field_asks_for_the_caret_on_the_frame_it_first_draws() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_a_layer(&ctx);
        app.renaming_layer = Some((id, "Ellipse".to_owned()));

        let _ = frame(&mut app, &ctx);
        assert_eq!(
            ctx.memory(|m| m.focused()),
            Some(rename_field_id(id)),
            "the field has to arrive focused, or the rename opens a box nobody is \
             typing into"
        );

        // What Enter and Escape both do first.
        ctx.memory_mut(|m| m.surrender_focus(rename_field_id(id)));
        let _ = frame(&mut app, &ctx);
        assert_ne!(
            ctx.memory(|m| m.focused()),
            Some(rename_field_id(id)),
            "a field that re-takes focus can never be committed or cancelled"
        );
    }

    /// A glyph badge rests centred where the lock that takes its slot on hover
    /// stands, so the swap does not jump.
    /// flip: a glyph badge ending at the row's edge as a worded one does → fails
    /// at "on the lock's centre".
    #[test]
    fn a_glyph_badge_rests_where_the_lock_shows() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_a_layer(&ctx);
        assert!(
            app.session
                .commit(Transaction(vec![Operation::SetMask { id, mask: true }]))
        );
        let centre_of = |out: &egui::FullOutput, glyph: &str| {
            out.shapes.iter().find_map(|c| match &c.shape {
                egui::Shape::Text(t) if t.galley.text() == glyph => {
                    Some(t.pos + t.galley.rect.center().to_vec2())
                }
                _ => None,
            })
        };
        let _ = frame(&mut app, &ctx);
        let rest = frame(&mut app, &ctx);
        let badge = centre_of(&rest, icon::MASK).expect("the mask badge at rest");
        let hover = |app: &mut MastikApp| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::pos2(0.0, 0.0),
                    egui::vec2(300.0, 600.0),
                )),
                events: vec![egui::Event::PointerMoved(egui::pos2(100.0, badge.y))],
                ..Default::default()
            };
            ctx.run_ui(input, |ui| app.layers_tree(ui))
        };
        let _ = hover(&mut app);
        let hovered = hover(&mut app);
        let lock = centre_of(&hovered, icon::LOCK_SIMPLE_OPEN).expect("the lock on hover");
        assert!(
            (badge.x - lock.x).abs() < 0.5,
            "on the lock's centre: badge {badge:?}, lock {lock:?}"
        );
    }

    /// A rename types over the name in place: the row shows no field ground and no
    /// typing edge while the field holds the caret.
    /// flip: `layer_rename_field` through `ui::inline_edit` → fails at "no field ground".
    #[test]
    fn a_rename_shows_no_field_over_the_row() {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let (mut app, id) = app_with_a_layer(&ctx);
        app.renaming_layer = Some((id, "Ellipse".to_owned()));
        let _ = frame(&mut app, &ctx);
        let out = frame(&mut app, &ctx);
        assert_eq!(
            ctx.memory(|m| m.focused()),
            Some(rename_field_id(id)),
            "typing"
        );
        let field = color::field();
        let edge = color::accent_700();
        let grounds = out.shapes.iter().any(|c| match &c.shape {
            egui::Shape::Rect(r) => r.fill == field || r.stroke.color == edge,
            _ => false,
        });
        assert!(!grounds, "no field ground or edge");
    }

    /// The groundless rename stops short of what the row draws at its end, here a
    /// hovered row's lock, as the painted name does.
    /// flip: `rename_field_rect` running to the row's edge → fails at "short of the lock".
    #[test]
    fn a_rename_stops_short_of_the_rows_end_glyphs() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_a_layer(&ctx);
        let lock_at = |out: &egui::FullOutput| {
            out.shapes.iter().find_map(|c| match &c.shape {
                egui::Shape::Text(t) if t.galley.text() == icon::LOCK_SIMPLE_OPEN => {
                    Some(t.pos.x + t.galley.rect.left())
                }
                _ => None,
            })
        };
        let _ = frame(&mut app, &ctx);
        let rest = frame(&mut app, &ctx);
        let row_y = rest
            .shapes
            .iter()
            .find_map(|c| match &c.shape {
                egui::Shape::Text(t) if t.galley.text().starts_with("Rect") => {
                    Some(t.pos.y + t.galley.rect.center().y)
                }
                _ => None,
            })
            .expect("the fixture: the row's name");
        let hover = |app: &mut MastikApp| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::pos2(0.0, 0.0),
                    egui::vec2(300.0, 600.0),
                )),
                events: vec![egui::Event::PointerMoved(egui::pos2(100.0, row_y))],
                ..Default::default()
            };
            ctx.run_ui(input, |ui| app.layers_tree(ui))
        };
        let _ = hover(&mut app);
        let lock = lock_at(&hover(&mut app)).expect("the fixture: the hovered row's lock");
        app.renaming_layer = Some((id, "A long name typed past the row's end".to_owned()));
        let _ = hover(&mut app);
        let _ = hover(&mut app);
        let field = crate::ui::widget_rect(&ctx, rename_field_id(id))
            .expect("the field")
            .rect;
        assert!(
            field.right() < lock,
            "short of the lock: {field:?} vs {lock}"
        );
    }

    /// No frame ends with focus on a widget that frame did not draw (AccessKit
    /// panics on it); the order asserted is the context menu's, drawn after the panel.
    /// flip: request focus in `MastikApp::rename_selection` → fails at the first
    /// `in_the_tree`.
    #[test]
    fn a_rename_opened_after_the_panel_has_drawn_leaves_no_dangling_focus() {
        let ctx = crate::theme::test_context();
        ctx.enable_accesskit();
        let (mut app, id) = app_with_a_layer(&ctx);
        app.session.selection.set_one(id);

        let in_the_tree = |full: &egui::FullOutput, when: &str| {
            let update = full
                .platform_output
                .accesskit_update
                .as_ref()
                .expect("the fixture: AccessKit is on, or this test asserts nothing");
            assert!(
                update.nodes.iter().any(|(nid, _)| *nid == update.focus),
                "{when}: the focus is not among the {} nodes the frame registered, \
                 which is the panic",
                update.nodes.len()
            );
        };

        let opened = {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::pos2(0.0, 0.0),
                    egui::vec2(300.0, 600.0),
                )),
                ..Default::default()
            };
            ctx.run_ui(input, |ui| {
                app.layers_tree(ui);
                app.dispatch(ui.ctx(), Action::Rename);
            })
        };
        assert!(
            app.renaming_layer.is_some(),
            "the fixture: the rename did open"
        );
        in_the_tree(&opened, "the frame the rename opened in");

        let arrived = frame(&mut app, &ctx);
        in_the_tree(&arrived, "the frame the field arrived in");
        assert_eq!(
            ctx.memory(|m| m.focused()),
            Some(rename_field_id(id)),
            "and the caret still lands in it, one frame later"
        );
    }

    /// The rename field's text lands exactly on the name it replaces, the rect
    /// starting `INLINE_EDIT_PAD_X` left of it (measured against a real
    /// `Align2::LEFT_CENTER` galley).
    #[test]
    fn the_rename_field_sits_where_the_painted_name_sits() {
        let ctx = crate::theme::test_context();
        let _ = ctx.run_ui(Default::default(), |ui| {
            let row = egui::Rect::from_min_size(egui::pos2(0.0, 40.0), egui::vec2(240.0, ROW_H));
            let left = 60.0;
            let painted = ui.painter().text(
                egui::pos2(left, row.center().y),
                egui::Align2::LEFT_CENTER,
                "Ellipse",
                egui::FontId::proportional(crate::ui::CONTROL_PT),
                egui::Color32::WHITE,
            );
            let field = rename_field_rect(row, left, row.right() - 8.0);

            let text_left = field.left() + crate::ui::INLINE_EDIT_PAD_X;
            assert!(
                (text_left - painted.left()).abs() < 0.01,
                "the field's text starts at {text_left} but the name starts at {}",
                painted.left()
            );
            assert!(
                (field.center().y - painted.center().y).abs() < 0.01,
                "the field centres on {} but the name centres on {}",
                field.center().y,
                painted.center().y
            );
            assert!(
                (field.height() - ROW_H).abs() < 0.01,
                "the field is {} tall, not the row's {ROW_H}",
                field.height()
            );
        });
    }
}

#[cfg(test)]
mod missing_picture_tests {
    use super::picture_missing;
    use mastik_core::kurbo::{RoundedRectRadii, Size};
    use mastik_core::peniko::Color;
    use mastik_core::{
        Brush, Document, Fill, IdSource, ImageId, NodeId, NodeKind, Operation, Stroke, StrokeAlign,
        Transaction, image_brush,
    };

    /// One rect carrying `fills` and `strokes`.
    fn node_with(fills: Vec<Fill>, strokes: Vec<Stroke>) -> (Document, NodeId) {
        let mut ids = IdSource::new(3);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let rect = ids.mint();
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id: rect,
            parent: root,
            index: 0,
            kind: NodeKind::Rect {
                size: Size::new(10.0, 10.0),
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: None,
        }]))
        .expect("a rect");
        doc.apply(&Transaction(vec![
            Operation::SetFills {
                id: rect,
                fills: mastik_core::keyed_by_position(fills),
            },
            Operation::SetStrokes {
                id: rect,
                strokes: mastik_core::keyed_by_position(strokes),
            },
        ]))
        .expect("paint it");
        (doc, rect)
    }

    fn fill(brush: Brush, visible: bool) -> Fill {
        Fill {
            brush: brush.into(),
            visible,
        }
    }

    fn stroke(brush: Brush, visible: bool) -> Stroke {
        Stroke {
            brush: brush.into(),
            width: 1.0,
            width_var: None,
            join: mastik_core::kurbo::Join::Miter,
            cap: mastik_core::kurbo::Cap::Butt,
            dashes: Vec::new(),
            dash_offset: 0.0,
            sides: Default::default(),
            miter_limit: 4.0,
            dash_fit: false,
            align: StrokeAlign::Center,
            visible,
            ..Default::default()
        }
    }

    /// A visible fill or stroke whose picture is gone marks the row; a hidden paint
    /// or a layer with no picture never does.
    #[test]
    fn a_layer_is_marked_for_any_visible_paint_whose_picture_is_gone() {
        // An empty store: every reference is unresolvable (§15 D179).
        let store = mastik_render::ImageStore::new();
        let missing = || image_brush(ImageId("gone".into()));
        let solid = || Brush::Solid(Color::BLACK);

        let (doc, id) = node_with(vec![fill(missing(), true)], Vec::new());
        assert!(
            picture_missing(&store, doc.get(id).unwrap()),
            "a visible image fill with no pixels has to mark the row"
        );

        let (doc, id) = node_with(vec![fill(solid(), true)], vec![stroke(missing(), true)]);
        assert!(
            picture_missing(&store, doc.get(id).unwrap()),
            "a border painted with a missing picture is as broken as a middle"
        );

        let (doc, id) = node_with(vec![fill(missing(), false)], Vec::new());
        assert!(
            !picture_missing(&store, doc.get(id).unwrap()),
            "a hidden fill draws nothing, so there is nothing missing to say"
        );

        let (doc, id) = node_with(vec![fill(solid(), true)], vec![stroke(solid(), true)]);
        assert!(
            !picture_missing(&store, doc.get(id).unwrap()),
            "a layer with no picture on it must never wear the warning"
        );
    }
}

#[cfg(test)]
mod subtract_base_tests {
    use super::subtract_base;
    use mastik_core::kurbo::{RoundedRectRadii, Size};
    use mastik_core::{BoolOp, Document, IdSource, NodeId, NodeKind, build};

    /// Two rects under the root, then `build::boolean` over them with `op` and
    /// `key`; returns the operands in child order, bottom first.
    fn boolean_of_two(op: BoolOp, key: Option<usize>) -> (Document, Vec<NodeId>, Vec<NodeId>) {
        let mut ids = IdSource::new(23);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let mut made = Vec::new();
        for i in 0..2 {
            let id = ids.mint();
            doc.apply(&mastik_core::Transaction(vec![
                mastik_core::Operation::CreateNode {
                    id,
                    parent: root,
                    index: i,
                    kind: NodeKind::Rect {
                        size: Size::new(10.0, 10.0),
                        corner_radii: RoundedRectRadii::default(),
                        corner_smoothing: 0.0,
                    },
                    transform: None,
                    name: None,
                },
            ]))
            .expect("a rect");
            made.push(id);
        }
        let (tx, container) = build::boolean(
            &doc,
            &mastik_core::Resolved::rebuild(&doc),
            &mut ids,
            &made,
            op,
            key.map(|k| made[k]),
        )
        .expect("a boolean");
        doc.apply(&tx).expect("apply the boolean");
        let operands = doc
            .get(container)
            .expect("the container")
            .children()
            .to_vec();
        (doc, operands, made)
    }

    /// The bottom operand of a `Subtract` is the base, and only that one (§15 D113);
    /// the operand above it is the discriminating assertion.
    #[test]
    fn only_the_bottom_operand_of_a_subtract_is_the_base() {
        let (doc, operands, _) = boolean_of_two(BoolOp::Subtract, None);
        assert_eq!(operands.len(), 2, "the fixture built {operands:?}");
        assert!(
            subtract_base(&doc, doc.get(operands[0]).unwrap()),
            "the bottom operand is the shape being cut into"
        );
        assert!(
            !subtract_base(&doc, doc.get(operands[1]).unwrap()),
            "the operand above it is what cuts, not what is cut"
        );
    }

    /// The other three operations fold commutatively, so there is no base to name;
    /// Union stands in for all three.
    #[test]
    fn a_union_has_no_base_to_mark() {
        let (doc, operands, _) = boolean_of_two(BoolOp::Union, None);
        assert!(
            operands
                .iter()
                .all(|id| !subtract_base(&doc, doc.get(*id).unwrap())),
            "a union marked one of its operands"
        );
    }

    /// The key layer is the base, having been moved to the bottom, so the mark
    /// travels with the designation; asserted by identity, not position.
    #[test]
    fn designating_the_key_moves_the_mark_with_it() {
        let (_, plain_ops, plain_made) = boolean_of_two(BoolOp::Subtract, None);
        assert_eq!(
            plain_ops[0], plain_made[0],
            "with no key the bottom of the z-order is already the base"
        );
        let (doc, operands, made) = boolean_of_two(BoolOp::Subtract, Some(1));
        assert_eq!(
            operands[0], made[1],
            "the designated layer should have gone to the bottom"
        );
        assert!(subtract_base(&doc, doc.get(made[1]).unwrap()));
        assert!(
            !subtract_base(&doc, doc.get(made[0]).unwrap()),
            "the shape that was the base without a key must not still be one"
        );
    }

    /// A shape with no boolean over it is nobody's operand, and the root has no
    /// parent to ask at all.
    #[test]
    fn a_loose_shape_and_the_root_are_never_a_base() {
        let (mut doc, _, _) = boolean_of_two(BoolOp::Subtract, None);
        let root_id = doc.first_page();
        assert!(
            !subtract_base(&doc, doc.get(root_id).unwrap()),
            "the root has no parent"
        );
        // First child of a container, as a base is, and a base of nothing.
        let mut ids = IdSource::new(99);
        let loose = ids.mint();
        doc.apply(&mastik_core::Transaction(vec![
            mastik_core::Operation::CreateNode {
                id: loose,
                parent: root_id,
                index: 0,
                kind: NodeKind::Rect {
                    size: Size::new(10.0, 10.0),
                    corner_radii: RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            },
        ]))
        .expect("a loose rect");
        assert!(
            !subtract_base(&doc, doc.get(loose).unwrap()),
            "a first child of the root is not the base of anything"
        );
    }
}

#[cfg(test)]
mod badge_ink_tests {
    use super::*;

    /// The ink height of a laid-out string, in points, from the tight glyph bitmap
    /// (`uv_rect`) rather than the galley's line box.
    fn ink_height(ctx: &egui::Context, s: &str, font: egui::FontId) -> f32 {
        let galley = ctx.fonts_mut(|f| f.layout_no_wrap(s.to_string(), font, egui::Color32::WHITE));
        let mut lo = f32::INFINITY;
        let mut hi = f32::NEG_INFINITY;
        for row in &galley.rows {
            for g in &row.row.glyphs {
                if g.uv_rect.size.y <= 0.0 {
                    continue;
                }
                lo = lo.min(g.uv_rect.offset.y);
                hi = hi.max(g.uv_rect.offset.y + g.uv_rect.size.y);
            }
        }
        hi - lo
    }

    /// Every glyph badge, at its own size, inks as tall as the worded badge across
    /// four display scalings. A new badge belongs in the loop with a measured size.
    /// flip: `BADGE_BASE` at 10 → fails at 1.5×.
    #[test]
    fn the_base_badge_inks_as_tall_as_the_worded_one() {
        for ppp in [1.0_f32, 1.25, 1.5, 2.0] {
            let ctx = crate::theme::test_context();
            theme::install(&ctx);
            let mut input = egui::RawInput::default();
            let vp = input.viewport_id;
            input
                .viewports
                .get_mut(&vp)
                .unwrap()
                .native_pixels_per_point = Some(ppp);
            let _ = ctx.run_ui(input, |_| {});

            let word = ink_height(
                &ctx,
                "800 × 600",
                egui::FontId::proportional(crate::ui::CAPTION_PT),
            );
            // Half a point either way, or one device row for the mirror glyph,
            // which at 1.25× snaps to 8.0 or 9.6 about the word's 8.8.
            for (name, badge, size, tol) in [
                ("diamond", icon::DIAMOND, BADGE_BASE, 0.51),
                ("property-bound", icon::PROPERTY_BOUND, BADGE_BOUND, 0.51),
                ("mask", icon::MASK, BADGE_MASK, 0.51),
                ("flip-horizontal", icon::FLIP_HORIZONTAL, BADGE_MIRROR, 0.81),
                ("radial-symmetry", icon::RADIAL_SYMMETRY, BADGE_RADIAL, 0.81),
            ] {
                let glyph = ink_height(&ctx, badge, theme::icon_font(size));
                assert!(
                    (glyph - word).abs() <= tol,
                    "at {ppp}× the {name} glyph inks {glyph:.2} at {size} against \
                     the word's {word:.2}"
                );
            }
        }
    }
}

#[cfg(test)]
mod name_limit_tests {
    use super::*;

    fn limit(lock: Option<f32>, eye: Option<(f32, bool)>, badge: Option<f32>, mark: bool) -> f32 {
        name_limit(NameLimit {
            row_right: 290.0,
            mark,
            lock,
            eye,
            badge_left: badge,
        })
    }

    /// The name's room ends short of the leftmost thing on the row's right, and a
    /// point inside the row when nothing is there.
    #[test]
    fn the_name_stops_short_of_the_rows_right_hand_end() {
        assert_eq!(
            limit(None, None, None, false),
            289.0,
            "a point inside the row"
        );
        assert_eq!(limit(None, None, None, true), 290.0 - MARK_SLOT);
        assert_eq!(limit(None, None, Some(240.0), false), 240.0 - NAME_CLEAR);
        let eye = 253.0;
        assert_eq!(
            limit(Some(276.0), Some((eye, false)), None, false),
            eye - ICON_PT / 2.0 - NAME_CLEAR,
            "the eye, left of the lock"
        );
        assert_eq!(
            limit(None, Some((eye, true)), None, false),
            eye - BOUND_EYE.x / 2.0 - NAME_CLEAR,
            "the bound eye's capsule"
        );
    }

    /// A long name is clipped where its cover turns solid, so none of its ink
    /// reaches under the cover's rounded right corners at the panel's edge.
    ///
    /// flip: the name painted on the row's painter rather than the clipped one →
    /// fails at "clipped short of the size".
    #[test]
    fn a_long_name_is_clipped_where_its_cover_turns_solid() {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let mut app = MastikApp::headless(&ctx);
        app.view = crate::app::View::Editor;
        let frame = app.session.doc.get(app.session.page).unwrap().children()[0];
        let long = "Ko-padel — Home with a name far too long for the pane";
        assert!(app.session.commit(mastik_core::Transaction(vec![
            mastik_core::Operation::SetName {
                id: frame,
                name: long.into(),
            }
        ])));
        let mut kitten = eframe::Frame::_new_kittest();
        let mut out = None;
        for _ in 0..4 {
            out = Some(ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1320.0, 820.0),
                    )),
                    ..Default::default()
                },
                |ui| eframe::App::ui(&mut app, ui, &mut kitten),
            ));
        }
        let out = out.expect("drawn");
        let text = |f: &dyn Fn(&str) -> bool| {
            out.shapes.iter().find_map(|c| match &c.shape {
                egui::Shape::Text(t) if f(t.galley.text()) => Some((c.clip_rect, t)),
                _ => None,
            })
        };
        let (clip, name) = text(&|t| t == long).expect("the name is drawn");
        let (_, size) = text(&|t| t.contains(" × ")).expect("the frame's size is drawn");
        let size_left = size.visual_bounding_rect().left();
        assert!(
            name.visual_bounding_rect().right() > size_left,
            "the fixture: the name runs on under the size"
        );
        assert!(
            clip.right() < size_left,
            "clipped short of the size: the name's clip ends at {}, the size starts at \
             {size_left}",
            clip.right()
        );
    }

    /// A long frame name is drawn whole, running on under the frame's size, which
    /// sits on the row's own ground painted over the name; Shift+wheel scrolls the
    /// name sideways while the size stays at the panel's edge.
    /// flip: `layers_row` without its `cover_row_end` → fails at "covered";
    /// `ScrollArea::vertical` for the tree → fails at "scrolled sideways"; a floor of
    /// offset + view on the tree's width → fails at "no further than the longest name";
    /// the tint painted on the whole row → fails at "the tint stays". The band read
    /// off the content's clip rect does not bite: headless, the panel's clip caps
    /// egui's widening of it, so this frame shows no gap between the two.
    #[test]
    fn a_long_frame_name_is_whole_and_scrolls_under_its_size() {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let mut app = MastikApp::headless(&ctx);
        app.view = crate::app::View::Editor;
        let frame = app.session.doc.get(app.session.page).unwrap().children()[0];
        let long = "Ko-padel — Home with a name far too long for the pane";
        assert!(app.session.commit(mastik_core::Transaction(vec![
            mastik_core::Operation::SetName {
                id: frame,
                name: long.into(),
            }
        ])));
        let mut kitten = eframe::Frame::_new_kittest();
        let mut pass = |app: &mut MastikApp, events: Vec<egui::Event>| {
            let time = ctx.input(|i| i.time) + 0.1;
            let out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1320.0, 820.0),
                    )),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ui| eframe::App::ui(app, ui, &mut kitten),
            );
            out.shapes.into_iter().map(|c| c.shape).collect::<Vec<_>>()
        };
        let text_at = |shapes: &[egui::Shape], f: &dyn Fn(&str) -> bool| {
            shapes
                .iter()
                .position(|s| matches!(s, egui::Shape::Text(t) if f(t.galley.text())))
        };
        let rect_of = |s: &egui::Shape| match s {
            egui::Shape::Text(t) => t.visual_bounding_rect(),
            _ => unreachable!(),
        };
        let is_size =
            |t: &str| t.contains(" × ") && t.chars().next().is_some_and(|c| c.is_ascii_digit());
        let mut shapes = Vec::new();
        for _ in 0..4 {
            shapes = pass(&mut app, vec![]);
        }
        let n = text_at(&shapes, &|t| t == long).expect("the whole name is drawn");
        let s = text_at(&shapes, &is_size).expect("the frame's size is drawn");
        let (name, size) = (rect_of(&shapes[n]), rect_of(&shapes[s]));
        assert!(
            name.right() > size.left(),
            "the fixture: the name runs on under the size ({} past {})",
            name.right(),
            size.left()
        );
        assert!(
            shapes[n..s]
                .iter()
                .any(|sh| matches!(sh, egui::Shape::Rect(r)
                if r.fill == color::panel()
                    && r.rect.left() <= size.left() - NAME_CLEAR
                    && r.rect.right() >= size.right())),
            "covered: the row's ground lies between the name and its size"
        );

        // Hovered before any scroll: the tint and the eye to hold still against.
        let hover_tint = |shapes: &[egui::Shape]| {
            shapes.iter().find_map(|s| match s {
                egui::Shape::Rect(r)
                    if r.fill == color::hover() && r.rect.y_range().contains(name.center().y) =>
                {
                    Some(r.rect)
                }
                _ => None,
            })
        };
        pass(
            &mut app,
            vec![egui::Event::PointerMoved(name.left_center())],
        );
        for _ in 0..3 {
            shapes = pass(&mut app, vec![]);
        }
        let tint = hover_tint(&shapes).expect("hovered, the row is tinted");
        let eye = rect_of(&shapes[text_at(&shapes, &|t| t == icon::EYE).expect("the eye")]);

        let wheel = |dx: f32| egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, dx),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: egui::Modifiers::SHIFT,
        };
        pass(&mut app, vec![wheel(-60.0)]);
        // Off the row, or it shows its eye and lock in place of the size.
        pass(&mut app, vec![egui::Event::PointerGone]);
        for _ in 0..3 {
            shapes = pass(&mut app, vec![]);
        }
        let moved = rect_of(&shapes[text_at(&shapes, &|t| t == long).expect("still drawn")]);
        let stayed = rect_of(&shapes[text_at(&shapes, &is_size).expect("the size")]);
        assert!(
            moved.left() < name.left() - 10.0,
            "scrolled sideways: the name starts at {} after {}",
            moved.left(),
            name.left()
        );
        assert_eq!(
            stayed.left(),
            size.left(),
            "the size stays at the panel's edge"
        );

        // Hovered at the far end of the scroll, the tint and the eye are where they
        // were before it: pinned to the view, not to the row scrolling under them.
        pass(
            &mut app,
            vec![egui::Event::PointerMoved(name.left_center())],
        );
        pass(&mut app, vec![wheel(-2000.0)]);
        for _ in 0..3 {
            shapes = pass(&mut app, vec![]);
        }
        let far = rect_of(&shapes[text_at(&shapes, &|t| t == long).expect("still drawn")]);
        assert!(
            far.left() < moved.left(),
            "the fixture: scrolled on past {} to {}",
            moved.left(),
            far.left()
        );
        assert_eq!(hover_tint(&shapes), Some(tint), "the tint stays in view");
        let far_eye = rect_of(&shapes[text_at(&shapes, &|t| t == icon::EYE).expect("the eye")]);
        assert_eq!(far_eye, eye, "the eye stays at the panel's edge");
        pass(&mut app, vec![egui::Event::PointerGone]);

        // The scroll reaches no further than the longest name in view: shortened,
        // the name fits and the view comes back, rather than holding empty room.
        let short = "Ko-padel";
        assert!(app.session.commit(mastik_core::Transaction(vec![
            mastik_core::Operation::SetName {
                id: frame,
                name: short.into(),
            }
        ])));
        for _ in 0..3 {
            shapes = pass(&mut app, vec![]);
        }
        let back = rect_of(&shapes[text_at(&shapes, &|t| t == short).expect("the short name")]);
        assert_eq!(
            back.left(),
            name.left(),
            "no further than the longest name: the short one starts where the long one did"
        );
    }
}

#[cfg(test)]
mod row_target_tests {
    use super::{CONTROL_HIT, RowHit, RowTargets};

    /// A row with all three controls out, at plausible x's.
    fn full() -> RowTargets {
        RowTargets {
            caret: Some(11.0),
            eye: Some(163.0),
            lock: Some(186.0),
        }
    }

    /// A control the row is not drawing does not answer, for press or hover (§15 D246).
    #[test]
    fn a_control_the_row_is_not_drawing_is_not_a_target() {
        let bare = RowTargets {
            caret: None,
            eye: None,
            lock: Some(186.0),
        };
        assert_eq!(bare.at(11.0), None, "a childless row has no caret to press");
        assert_eq!(
            bare.at(163.0),
            None,
            "a row showing no eye has no eye to press"
        );
        assert_eq!(bare.at(186.0), Some(RowHit::Lock));
    }

    /// The band is `CONTROL_HIT` either side and nothing beyond it, asserted at the
    /// edge and a hair past it.
    #[test]
    fn the_band_reaches_control_hit_either_side_and_stops() {
        let t = full();
        for d in [-CONTROL_HIT, -CONTROL_HIT + 0.5, 0.0, CONTROL_HIT] {
            assert_eq!(t.at(163.0 + d), Some(RowHit::Eye), "at offset {d}");
        }
        for d in [-CONTROL_HIT - 0.1, CONTROL_HIT + 0.1] {
            assert_ne!(t.at(163.0 + d), Some(RowHit::Eye), "at offset {d}");
        }
    }

    /// Where two bands overlap, the caret wins, the same for hover and press.
    #[test]
    fn overlapping_bands_resolve_the_press_order() {
        let together = RowTargets {
            caret: Some(160.0),
            eye: Some(163.0),
            lock: Some(186.0),
        };
        assert_eq!(together.at(161.0), Some(RowHit::Caret));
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

#[cfg(test)]
mod autoscroll_ownership_tests {
    //! The tree has one drag-to-edge autoscroller, in `app::layers_panel`, not in
    //! `layers_tree` (§15 D576): two would add, since
    //! `scroll_with_delta_animation` accumulates.

    use super::*;
    use crate::app::MastikApp;
    use mastik_core::kurbo::Size;

    pub(super) const VIEW: egui::Rect = egui::Rect {
        min: egui::Pos2::ZERO,
        max: egui::Pos2::new(300.0, 120.0),
    };

    /// A headless app holding `n` rects at the root, enough to overflow the 120pt
    /// viewport.
    pub(super) fn app_with_rows(ctx: &egui::Context, n: usize) -> MastikApp {
        theme::install(ctx);
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(31);
        let root = ids.mint();
        let mut doc = mastik_core::Document::new(root);
        let mut ops = Vec::new();
        let mut made = Vec::new();
        for i in 0..n {
            let id = ids.mint();
            made.push(id);
            ops.push(Operation::CreateNode {
                id,
                parent: root,
                index: i,
                kind: NodeKind::Rect {
                    size: Size::new(10.0, 10.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            });
        }
        doc.apply(&Transaction(ops)).expect("the rows");
        app.session.adopt_document(doc, None);
        // A live drag, the precondition for an autoscroller.
        app.layer_drag = Some(LayerDrag {
            ids: vec![made[0]],
            target: None,
            grab: (20.0, 0),
            level: 0,
            lit: None,
            spring: None,
            refused: None,
        });
        app
    }

    /// One frame of `layers_tree` inside a scroll area, with the pointer parked at
    /// `at`; returns the scroll offset after the frame.
    fn frame(ctx: &egui::Context, app: &mut MastikApp, at: egui::Pos2) -> f32 {
        let mut offset = 0.0;
        let _ = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(VIEW),
                events: vec![egui::Event::PointerMoved(at)],
                ..Default::default()
            },
            |ui| {
                let out = egui::ScrollArea::vertical()
                    .id_salt("autoscroll-probe")
                    .show(ui, |ui| app.layers_tree(ui));
                offset = out.state.clamped_offset().y;
            },
        );
        offset
    }

    /// `layers_tree` scrolls nothing however hard the pointer is pushed into the
    /// edge; the fixture asserts the rows overflow, or it would be vacuous. Eight
    /// frames, since the offset lags by one.
    /// flip: restore `autoscroll_while_dragging` and its call → fails at "the tree
    /// scrolls itself on pass 1".
    #[test]
    fn the_tree_does_not_scroll_itself_when_a_drag_reaches_its_edge() {
        let ctx = crate::theme::test_context();
        let mut app = app_with_rows(&ctx, 40);

        let mut content = 0.0;
        let _ = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(VIEW),
                ..Default::default()
            },
            |ui| {
                let out = egui::ScrollArea::vertical()
                    .id_salt("autoscroll-probe")
                    .show(ui, |ui| app.layers_tree(ui));
                content = out.content_size.y;
            },
        );
        assert!(
            content > VIEW.height() * 2.0,
            "the fixture: 40 rows must overflow a 120pt viewport, got {content}"
        );

        // The bottom edge: at the top the area starts at offset 0, so egui clamps
        // the delta to nothing and the fixture could not reach the state.
        let at = egui::pos2(150.0, VIEW.bottom() + 4.0);
        for pass in 0..8 {
            let offset = frame(&ctx, &mut app, at);
            assert_eq!(
                offset, 0.0,
                "the tree scrolls itself on pass {pass}: offset {offset}"
            );
        }
    }
}

#[cfg(test)]
mod virtual_tree_tests {
    //! The tree lays out only the rows in view (`MastikApp::tree_rows`).

    use super::autoscroll_ownership_tests::{VIEW, app_with_rows};
    use super::*;

    /// Only the rows in view take a widget, while the column still spans every row
    /// and a dragged row scrolled out of view keeps its own.
    /// flip: register a widget for every row in `tree_rows` → fails at "a row far
    /// below the view".
    #[test]
    fn only_the_rows_in_view_take_a_widget() {
        let ctx = crate::theme::test_context();
        let n = 400;
        let mut app = app_with_rows(&ctx, n);
        // Read first: with no button held, the frame ends the drag (`drop_hint`).
        let dragged = app.layer_drag.as_ref().expect("the fixture's drag").ids[0];
        let mut content = 0.0;
        let _ = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(VIEW),
                ..Default::default()
            },
            |ui| {
                let out = egui::ScrollArea::vertical()
                    .id_salt("virtual-probe")
                    .show(ui, |ui| app.layers_tree(ui));
                content = out.content_size.y;
            },
        );
        let rows = app.layers_flat.rows.clone();
        assert_eq!(rows.len(), n, "the fixture: every layer is a row");
        assert!(
            content >= n as f32 * ROW_H,
            "the column spans every row: {content}"
        );
        let has_widget = |id: NodeId| crate::ui::widget_rect(&ctx, row_id(id)).is_some();
        assert!(has_widget(rows[0].id), "the top row, in view");
        assert!(!has_widget(rows[n / 2].id), "a row far below the view");
        assert_eq!(rows[n - 1].id, dragged, "the fixture drags the bottom row");
        assert!(has_widget(dragged), "the dragged row, out of view");
    }
}

#[cfg(test)]
mod drag_start_sync_tests {
    //! All three doors that change the selection from inside the row walk tell the
    //! panel (`layers_synced_selection`), or the recentre moves the tree under a
    //! held pointer; and the drag ends on the primary button (§15 D581).

    use super::*;
    use crate::app::MastikApp;
    use mastik_core::kurbo::Size;

    const VIEW: egui::Rect = egui::Rect {
        min: egui::Pos2::ZERO,
        max: egui::Pos2::new(300.0, 120.0),
    };

    /// A headless app holding `n` rects at the root, and their ids in model
    /// order — bottom of the stack first, which the panel draws last.
    fn app_with_rows(ctx: &egui::Context, n: usize) -> (MastikApp, Vec<NodeId>) {
        theme::install(ctx);
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(37);
        let root = ids.mint();
        let mut doc = mastik_core::Document::new(root);
        let mut ops = Vec::new();
        let mut made = Vec::new();
        for i in 0..n {
            let id = ids.mint();
            made.push(id);
            ops.push(Operation::CreateNode {
                id,
                parent: root,
                index: i,
                kind: NodeKind::Rect {
                    size: Size::new(10.0, 10.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            });
        }
        doc.apply(&Transaction(ops)).expect("the rows");
        app.session.adopt_document(doc, None);
        // `made` is in model order; the panel draws reversed, so `ids[0]` is the
        // last row.
        (app, made)
    }

    /// One frame of `layers_tree` inside a scroll area. Returns the offset the
    /// area reports after the frame and the shapes it produced.
    fn frame(
        ctx: &egui::Context,
        app: &mut MastikApp,
        events: Vec<egui::Event>,
    ) -> (f32, Vec<egui::epaint::ClippedShape>) {
        let mut offset = 0.0;
        let full = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(VIEW),
                events,
                ..Default::default()
            },
            |ui| {
                let out = egui::ScrollArea::vertical()
                    .id_salt("drag-sync-probe")
                    .show(ui, |ui| app.layers_tree(ui));
                offset = out.state.clamped_offset().y;
            },
        );
        (offset, full.shapes)
    }

    /// A primary press or release at `p`.
    fn press(p: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos: p,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        }
    }

    /// The row boxes of a fixture whose every row is selected, top to bottom
    /// (`row_rects`' technique); resets `layers_synced_selection` afterwards.
    /// Measured through a viewport tall enough for every row, since a row out of
    /// view paints no ground; the offset is 0 either way, so the boxes are `VIEW`'s.
    fn lit_rows(ctx: &egui::Context, app: &mut MastikApp, ids: &[NodeId]) -> Vec<egui::Rect> {
        app.session.selection.set(ids.to_vec());
        app.layers_synced_selection = ids.to_vec();
        let full = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    VIEW.min,
                    egui::vec2(VIEW.width(), 2000.0),
                )),
                ..Default::default()
            },
            |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("drag-sync-probe")
                    .show(ui, |ui| app.layers_tree(ui));
            },
        );
        app.session.selection.clear();
        app.layers_synced_selection = Vec::new();
        let mut rects: Vec<egui::Rect> = full
            .shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                egui::Shape::Rect(r) if r.fill == color::SELECT_ROW => Some(r.rect),
                _ => None,
            })
            .collect();
        rects.sort_by(|a, b| a.top().total_cmp(&b.top()));
        rects
    }

    /// The root's child list, which is what a drop rearranges.
    fn children_of(app: &MastikApp) -> Vec<NodeId> {
        app.session
            .doc
            .get(app.session.doc.first_page())
            .map(|n| n.children().to_vec())
            .unwrap_or_default()
    }

    /// Only the rows in view are painted, though every row keeps its place, and a
    /// selection made out of view is still scrolled to.
    /// flip: `tree_rows` painting every row → fails at "painted out of view";
    /// `tree_rows` without its scroll → fails at "scrolled to the last row".
    #[test]
    fn only_the_rows_in_view_are_painted() {
        let ctx = crate::theme::test_context();
        let (mut app, ids) = app_with_rows(&ctx, 40);
        app.session.selection.set(ids.clone());
        app.layers_synced_selection = ids.clone();
        let (_, shapes) = frame(&ctx, &mut app, Vec::new());
        let grounds: Vec<egui::Rect> = shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                egui::Shape::Rect(r) if r.fill == color::SELECT_ROW => Some(r.rect),
                _ => None,
            })
            .collect();
        assert!(!grounds.is_empty(), "the fixture: rows in view are lit");
        assert!(
            grounds.len() < 10 && grounds.iter().all(|r| r.intersects(VIEW)),
            "painted out of view: {} grounds",
            grounds.len()
        );

        // `ids[0]` is the bottom row, far below the viewport.
        app.session.selection.set_one(ids[0]);
        let mut offset = 0.0;
        for _ in 0..3 {
            (offset, _) = frame(&ctx, &mut app, Vec::new());
        }
        assert!(offset > VIEW.height(), "scrolled to the last row: {offset}");
    }

    /// Scrolled sideways past a long name, no row draws text in the gutter left of
    /// the rows' tint.
    /// flip: `layers_row` painting through `ui.painter()` unclipped → fails at the
    /// gutter assertion.
    #[test]
    fn a_row_scrolled_sideways_keeps_out_of_the_gutter() {
        let ctx = crate::theme::test_context();
        let (mut app, ids) = app_with_rows(&ctx, 3);
        let long = "A layer whose name runs well past the panel's right edge".to_string();
        assert!(app.session.commit(Transaction(vec![Operation::SetName {
            id: ids[1],
            name: long,
        }])));
        app.layers_view_x = Some(egui::Rangef::new(0.0, 300.0));
        let mut shapes = Vec::new();
        for _ in 0..3 {
            let out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(VIEW),
                    ..Default::default()
                },
                |ui| {
                    egui::ScrollArea::horizontal()
                        .id_salt("sideways")
                        .scroll_offset(egui::vec2(40.0, 0.0))
                        .show(ui, |ui| app.layers_tree(ui));
                },
            );
            shapes = out.shapes;
        }
        let gutter = f32::from(TREE_PAD_X);
        let texts: Vec<&egui::epaint::ClippedShape> = shapes
            .iter()
            .filter(|c| matches!(c.shape, egui::Shape::Text(_)))
            .collect();
        assert!(!texts.is_empty(), "the fixture: rows drew");
        assert!(
            texts.iter().all(|c| c.clip_rect.min.x >= gutter - 0.01),
            "text clipped into the gutter: {:?}",
            texts.iter().map(|c| c.clip_rect.min.x).collect::<Vec<_>>()
        );
    }

    /// A selection made outside the panel with nothing folded leaves the fold
    /// stamp alone, so the flattened tree is not rebuilt.
    /// flip: `Folds::remove` restamping unconditionally → fails at "unmoved".
    #[test]
    fn a_selection_change_with_nothing_folded_keeps_the_tree() {
        let ctx = crate::theme::test_context();
        let (mut app, ids) = app_with_rows(&ctx, 40);
        frame(&ctx, &mut app, Vec::new());
        let stamp = app.collapsed.stamp;
        app.session.selection.set_one(ids[5]);
        frame(&ctx, &mut app, Vec::new());
        assert_eq!(app.collapsed.stamp, stamp, "unmoved");
        app.collapsed.insert(ids[0]);
        assert_ne!(app.collapsed.stamp, stamp, "a real fold moves it");
    }

    /// A row being renamed keeps its field while it is out of view.
    /// flip: `layers_row`'s off-view test without the `renaming_layer` exception →
    /// fails at "the field is laid out".
    #[test]
    fn a_row_being_renamed_keeps_its_field_out_of_view() {
        let ctx = crate::theme::test_context();
        let (mut app, ids) = app_with_rows(&ctx, 40);
        // `ids[0]` is the bottom row, far below the viewport.
        app.renaming_layer = Some((ids[0], "Renamed".into()));
        let (offset, _) = frame(&ctx, &mut app, Vec::new());
        assert_eq!(offset, 0.0, "the fixture: the row stays out of view");
        assert!(
            crate::ui::widget_rect(&ctx, rename_field_id(ids[0])).is_some(),
            "the field is laid out"
        );
    }

    /// A point inside the visible half of the row straddling the viewport's bottom
    /// edge; the recentre is gated on the row not being wholly inside the clip rect.
    fn clipped_row(rects: &[egui::Rect]) -> egui::Pos2 {
        let r = rects
            .iter()
            .find(|r| r.top() < VIEW.bottom() && r.bottom() > VIEW.bottom())
            .expect("the fixture: some row must straddle the bottom edge");
        egui::pos2(150.0, (r.top() + VIEW.bottom()) * 0.5)
    }

    /// Picking up a partly-clipped row does not move the tree, and a click on the
    /// identical row is the control. `clipped_row`'s `expect` is the fixture
    /// assertion: a row wholly inside the viewport is never recentred.
    /// flip: remove the `layers_synced_selection` line in the `drag_started` arm →
    /// fails on the fourth offset while the click control stays 0.0.
    #[test]
    fn picking_up_a_partly_clipped_row_does_not_scroll_the_tree() {
        let ctx = crate::theme::test_context();
        let (mut app, ids) = app_with_rows(&ctx, 6);
        let rects = lit_rows(&ctx, &mut app, &ids);
        assert_eq!(rects.len(), ids.len(), "the fixture: one ground per row");
        let at = clipped_row(&rects);

        // The press, then a move past egui's drag threshold.
        let (o0, _) = frame(&ctx, &mut app, vec![press(at, true)]);
        let (o1, _) = frame(
            &ctx,
            &mut app,
            vec![egui::Event::PointerMoved(at + egui::vec2(0.0, -20.0))],
        );
        assert!(
            app.layer_drag.is_some(),
            "the fixture: the press and move must actually start a drag"
        );
        let picked_up = app.session.selection.ids().to_vec();
        assert_eq!(
            picked_up.len(),
            1,
            "the fixture: the drag arm selected the row it picked up"
        );
        // Two more frames: the sync and the scroll offset land on later passes.
        let (o2, _) = frame(&ctx, &mut app, Vec::new());
        let (o3, _) = frame(&ctx, &mut app, Vec::new());
        assert_eq!(
            (o0, o1, o2, o3),
            (0.0, 0.0, 0.0, 0.0),
            "the drag scrolled the tree"
        );

        // The control: the identical row, clicked rather than dragged.
        let (mut app, ids) = app_with_rows(&ctx, 6);
        let rects = lit_rows(&ctx, &mut app, &ids);
        let at = clipped_row(&rects);
        let (c0, _) = frame(&ctx, &mut app, vec![press(at, true)]);
        let (c1, _) = frame(&ctx, &mut app, vec![press(at, false)]);
        assert_eq!(
            app.session.selection.ids(),
            picked_up.as_slice(),
            "the control: the click must end with the identical selection, or the \
             selection is the difference between the two arms rather than the \
             bookkeeping"
        );
        let (c2, _) = frame(&ctx, &mut app, Vec::new());
        assert_eq!(
            (c0, c1, c2),
            (0.0, 0.0, 0.0),
            "the control moved, so the fixture is what is being measured"
        );
    }

    /// A selection made off the panel scrolls its row into view in one step (§15
    /// D1026), with no glide.
    /// flip: put back `ui.scroll_to_rect` → fails at "no glide".
    #[test]
    fn a_canvas_selection_jumps_the_tree_to_its_row() {
        let ctx = crate::theme::test_context();
        let (mut app, ids) = app_with_rows(&ctx, 30);
        let (start, _) = frame(&ctx, &mut app, Vec::new());
        assert_eq!(start, 0.0, "the fixture: the tree starts at its top");
        // Picked on the canvas, behind the panel's back; `ids[0]` is drawn last.
        app.session.selection.set_one(ids[0]);
        let offsets: Vec<f32> = (0..8)
            .map(|_| frame(&ctx, &mut app, Vec::new()).0)
            .collect();
        let first = offsets.iter().position(|o| *o > 0.0).unwrap_or_else(|| {
            panic!("the fixture: the row is off screen, so the tree scrolls: {offsets:?}")
        });
        assert!(
            offsets[first..].iter().all(|o| *o == offsets[first]),
            "no glide: {offsets:?}"
        );
    }

    /// Releasing the primary over the tree lands the drop (§15 D582): a press, a
    /// move and a release end to end. egui clears `down[Primary]` on the release
    /// frame, which `drop_hint` must still resolve.
    /// flip: narrow `!down && !released` back to `!down` → fails at "the release
    /// landed nothing" (undo_depth 0), and takes the middle-button test's control
    /// with it; `a_drag_with_no_button_behind_it_paints_nothing` stays green.
    #[test]
    fn releasing_the_primary_over_the_tree_lands_the_drop() {
        let ctx = crate::theme::test_context();
        let (mut app, ids) = app_with_rows(&ctx, 6);
        let rects = lit_rows(&ctx, &mut app, &ids);
        let before = children_of(&app);
        let (from, to) = (rects[2].center(), rects[0].center());

        let _ = frame(&ctx, &mut app, vec![press(from, true)]);
        for _ in 0..5 {
            let _ = frame(&ctx, &mut app, vec![egui::Event::PointerMoved(to)]);
        }
        // The fixture: a drag in flight with somewhere to go.
        assert!(
            app.layer_drag.as_ref().is_some_and(|d| d.target.is_some()),
            "the fixture: the drag must be in flight with a target"
        );

        let _ = frame(&ctx, &mut app, vec![press(to, false)]);
        assert!(app.layer_drag.is_none(), "the release ended the drag");
        assert_eq!(
            app.session.history.undo_depth(),
            1,
            "the release landed nothing"
        );
        assert_ne!(
            children_of(&app),
            before,
            "the release landed nothing: the child list is unchanged"
        );
        assert_eq!(app.session.status().text, "Reordered");
    }

    /// A middle-button release does not land a layer drag; the resolved target is
    /// the fixture assertion, and the primary release is the control.
    /// flip: `primary_released()` back to `any_released()` → fails at "the middle
    /// button landed the drag".
    #[test]
    fn a_middle_button_release_does_not_land_a_layer_drag() {
        let ctx = crate::theme::test_context();
        let (mut app, ids) = app_with_rows(&ctx, 6);
        let rects = lit_rows(&ctx, &mut app, &ids);
        // The third row up to the first: a real move, not a drop where it started.
        let from = rects[2].center();
        let to = rects[0].center();

        let _ = frame(&ctx, &mut app, vec![press(from, true)]);
        // Five passes, as `drop_indent_tests::pump`.
        for _ in 0..5 {
            let _ = frame(&ctx, &mut app, vec![egui::Event::PointerMoved(to)]);
        }
        assert!(
            app.layer_drag.as_ref().is_some_and(|d| d.target.is_some()),
            "the fixture: the drag must have resolved a target, or the release \
             predicate is not what decides anything"
        );
        let depth = app.session.history.undo_depth();
        let _ = frame(
            &ctx,
            &mut app,
            vec![egui::Event::PointerButton {
                pos: to,
                button: egui::PointerButton::Middle,
                pressed: false,
                modifiers: Default::default(),
            }],
        );
        assert!(
            app.layer_drag.is_some(),
            "the middle button landed the drag"
        );
        assert_eq!(
            app.session.history.undo_depth(),
            depth,
            "the middle button committed a move"
        );

        // The control: the primary release ends it.
        let _ = frame(&ctx, &mut app, vec![press(to, false)]);
        assert!(
            app.layer_drag.is_none(),
            "the control: the primary release must still land the drag"
        );
        assert_eq!(
            app.session.history.undo_depth(),
            depth + 1,
            "the control: the primary release must still commit the move"
        );
    }
}

#[cfg(test)]
mod collapse_all_tests {
    //! The collapse-all button's glyph and its action ask one question (§15 D674).

    use super::*;
    use crate::app::MastikApp;
    use mastik_core::kurbo::Size;

    /// A headless app over an `Artboard` holding a rect, a `Boolean` holding two,
    /// and a childless `Group`.
    fn app_with_containers(ctx: &egui::Context) -> (MastikApp, Vec<NodeId>) {
        theme::install(ctx);
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(41);
        let root = ids.mint();
        let mut doc = mastik_core::Document::new(root);
        let rect = |w: f64| NodeKind::Rect {
            size: Size::new(w, w),
            corner_radii: Default::default(),
            corner_smoothing: 0.0,
        };
        let (board, inside, boolean, a, b, empty) = (
            ids.mint(),
            ids.mint(),
            ids.mint(),
            ids.mint(),
            ids.mint(),
            ids.mint(),
        );
        let mut ops = vec![
            Operation::CreateNode {
                id: board,
                parent: root,
                index: 0,
                kind: NodeKind::Artboard {
                    size: Size::new(100.0, 100.0),
                    corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            },
            Operation::CreateNode {
                id: inside,
                parent: board,
                index: 0,
                kind: rect(10.0),
                transform: None,
                name: None,
            },
            Operation::CreateNode {
                id: boolean,
                parent: board,
                index: 1,
                kind: NodeKind::Boolean {
                    op: mastik_core::node::BoolOp::Union,
                },
                transform: None,
                name: None,
            },
        ];
        for (i, id) in [a, b].into_iter().enumerate() {
            ops.push(Operation::CreateNode {
                id,
                parent: boolean,
                index: i,
                kind: rect(20.0),
                transform: None,
                name: None,
            });
        }
        ops.push(Operation::CreateNode {
            id: empty,
            parent: root,
            index: 1,
            kind: NodeKind::Group,
            transform: None,
            name: None,
        });
        doc.apply(&Transaction(ops)).expect("the tree");
        app.session.adopt_document(doc, None);
        (app, vec![board, boolean, empty])
    }

    /// The arrow and the press agree in every state of the tree: drives the button
    /// and asserts the glyph says the opposite each time. The childless `Group` is
    /// the fixture's point (a fix that folded it is caught only here).
    /// flip: an inlined walk without the `id != root` clause → fails at the second
    /// assertion, the root being a container nothing can collapse.
    #[test]
    fn the_glyph_and_the_press_read_one_definition_of_container() {
        let ctx = crate::theme::test_context();
        let (mut app, containers) = app_with_containers(&ctx);

        assert!(
            !app.tree_is_all_collapsed(),
            "a fresh tree is open, so the button must offer to fold"
        );
        app.toggle_collapse_all();
        assert!(
            app.tree_is_all_collapsed(),
            "after folding, the button must offer to unfold: collapsed = {:?}",
            app.collapsed
        );
        // The set the press wrote is exactly the containers with children.
        let mut folded: Vec<NodeId> = app.collapsed.iter().copied().collect();
        folded.sort_by_key(|id| format!("{id:?}"));
        let mut want: Vec<NodeId> = containers[..2].to_vec();
        want.sort_by_key(|id| format!("{id:?}"));
        assert_eq!(folded, want, "the childless Group is not a container");

        app.toggle_collapse_all();
        assert!(
            !app.tree_is_all_collapsed(),
            "and back, on the same definition"
        );
    }
}

/// §15 D784 — a faded picture's row thumbnail is faded, and the row's own dimming
/// is a second multiplier rather than a competing one.
#[cfg(test)]
mod thumb_tint_tests {
    use super::*;

    /// An image brush at `alpha`; the `ImageId` need not name anything drawable, as
    /// the tint is computed before the thumbnail cache is asked.
    fn faded(alpha: f32) -> mastik_core::ImageBrush {
        let mastik_core::Brush::Image(mut img) =
            mastik_core::image_brush(mastik_core::ImageId("a".repeat(64)))
        else {
            unreachable!("image_brush builds an image brush")
        };
        img.sampler.alpha = alpha;
        img
    }

    /// A 30% picture fades its row thumbnail: "not opaque" is asserted before the
    /// exact value.
    #[test]
    fn a_faded_picture_fades_its_row_thumbnail() {
        let faint = thumb_tint(false, Some(&faded(0.3)));
        assert_ne!(
            faint,
            egui::Color32::WHITE,
            "a 30% picture drew an opaque thumbnail — the defect this test is for"
        );
        assert_eq!(faint, egui::Color32::WHITE.gamma_multiply(0.3));
        assert_eq!(
            thumb_tint(false, Some(&faded(1.0))),
            egui::Color32::WHITE,
            "and an opaque picture is still the identity multiplier, not a fade"
        );
        assert_eq!(
            thumb_tint(false, None),
            egui::Color32::WHITE,
            "a row with no picture at all is untinted"
        );
    }

    /// The two multipliers compose; a `match` answering dimming or alpha is wrong
    /// only where both are true.
    /// flip: ignore the picture → fails here at `102 vs 102` (and the test above);
    /// fold the alpha into the undimmed arm only → fails only here.
    #[test]
    fn dimming_and_a_faded_picture_compose_rather_than_one_winning() {
        let dim_only = thumb_tint(true, None);
        let faint_only = thumb_tint(false, Some(&faded(0.3)));
        let both = thumb_tint(true, Some(&faded(0.3)));
        assert!(
            both.a() < dim_only.a(),
            "a hidden layer's 30% picture must be fainter than dimming alone \
             ({} vs {})",
            both.a(),
            dim_only.a()
        );
        assert!(
            both.a() < faint_only.a(),
            "…and fainter than the fade alone ({} vs {})",
            both.a(),
            faint_only.a()
        );
    }

    /// `alpha` is not range-checked by the loader (`Brush::is_finite` asks
    /// only that it is finite), so an out-of-range one is clamped, not a wrap.
    /// Coverage finding: green if `thumb_tint` ignores the picture, as both sides
    /// collapse to `WHITE`; the tests above pin that decision.
    #[test]
    fn an_out_of_range_alpha_is_clamped_at_both_ends() {
        assert_eq!(
            thumb_tint(false, Some(&faded(-3.0))),
            thumb_tint(false, Some(&faded(0.0))),
            "a negative alpha reads as fully transparent, not as a wrap"
        );
        assert_eq!(
            thumb_tint(false, Some(&faded(1e30))),
            egui::Color32::WHITE,
            "and an enormous one is opaque rather than an overflowed tint"
        );
    }
}

/// The rows' component marks for what a row's **children** differ in — a removed
/// child, an order changed, a layer of the instance's own (§15 D981 (e), D1003
/// (9)).
#[cfg(test)]
mod row_mark_tests {
    use crate::app::MastikApp;
    use mastik_core::kurbo::Size;
    use mastik_core::{Document, IdSource, NodeId, NodeKind, Operation, Transaction};

    /// Main frame `m` holding rects `a` and `b`, and an instance `i` of it, made
    /// through the app's own *Create component* and *Duplicate*; and `i`'s two
    /// copies, in its child order.
    fn instance(ctx: &egui::Context) -> (MastikApp, NodeId, [NodeId; 2]) {
        let mut app = MastikApp::headless(ctx);
        let mut ids = IdSource::new(0xD4D);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let [m, a, b] = [(); 3].map(|_| ids.mint());
        let create = |id, parent, kind| Operation::CreateNode {
            id,
            parent,
            index: 0,
            kind,
            transform: None,
            name: None,
        };
        let rect = || NodeKind::Rect {
            size: Size::new(10.0, 10.0),
            corner_radii: Default::default(),
            corner_smoothing: 0.0,
        };
        doc.apply(&Transaction(vec![
            create(
                m,
                root,
                NodeKind::Artboard {
                    size: Size::new(100.0, 100.0),
                    corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
            ),
            create(a, m, rect()),
            create(b, m, rect()),
        ]))
        .expect("a frame holding two rects");
        app.session.adopt_document(doc, None);
        app.session.selection.set_one(m);
        app.create_component();
        app.duplicate_selection();
        let i = app.session.selection.single().expect("the instance");
        assert_eq!(app.session.doc.get(i).unwrap().link(), Some(m));
        let kids = app.session.doc.get(i).unwrap().children().to_vec();
        assert_eq!(kids.len(), 2, "the fixture: two copies");
        app.session.selection.clear();
        (app, i, [kids[0], kids[1]])
    }

    /// The panel's dots and `+`s over three passes: a dot is
    /// `ui::painted_override_dots`' 2pt muted circle, a `+` two 1.2pt strokes.
    fn marks(app: &mut MastikApp, ctx: &egui::Context) -> (usize, usize) {
        let mut out = None;
        for _ in 0..3 {
            out = Some(ctx.run_ui(Default::default(), |ui| app.layers_tree(ui)));
        }
        let out = out.expect("drawn");
        fn walk(s: &egui::Shape, strokes: &mut usize) {
            match s {
                egui::Shape::LineSegment { stroke, .. } if stroke.width == 1.2 => *strokes += 1,
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, strokes)),
                _ => {}
            }
        }
        let mut strokes = 0;
        for s in &out.shapes {
            walk(&s.shape, &mut strokes);
        }
        (crate::ui::painted_override_dots(&out).len(), strokes / 2)
    }

    /// A parent whose children differ carries the dot, expanded or collapsed, with
    /// a tooltip naming what (§15 D1003 (9)): a copy deleted, then two copies
    /// swapped. The tooltip is asserted on `child_drift_tip`, as its ink never
    /// arrives headless.
    /// flip: drop `children.any()` from the expanded arm of the row's mark → fails
    /// at "expanded: the parent of a removed child" with 0.
    #[test]
    fn a_parent_whose_children_differ_carries_the_dot_expanded_or_collapsed() {
        let ctx = crate::theme::test_context();

        let (mut app, i, [ca, _]) = instance(&ctx);
        assert_eq!(marks(&mut app, &ctx), (0, 0), "an untouched instance");
        assert!(
            app.session
                .commit(Transaction(vec![Operation::DeleteNode { id: ca }]))
        );
        assert_eq!(
            marks(&mut app, &ctx).0,
            1,
            "expanded: the parent of a removed child"
        );
        assert_eq!(
            super::child_drift_tip(app.child_drift_of(i)).as_deref(),
            Some("1 removed")
        );
        app.collapsed.insert(i);
        assert_eq!(marks(&mut app, &ctx).0, 1, "collapsed: the same dot");

        let (mut app, i, [ca, cb]) = instance(&ctx);
        assert!(app.session.commit(Transaction(vec![
            Operation::Reorder { id: ca, index: 1 },
            Operation::Reorder { id: cb, index: 0 },
        ])));
        assert_eq!(
            app.session.doc.get(i).unwrap().children(),
            &[cb, ca],
            "the fixture: swapped"
        );
        assert_eq!(
            marks(&mut app, &ctx).0,
            1,
            "expanded: the parent of reordered children"
        );
        assert_eq!(
            super::child_drift_tip(app.child_drift_of(i)).as_deref(),
            Some("order changed")
        );
        app.collapsed.insert(i);
        assert_eq!(marks(&mut app, &ctx).0, 1, "collapsed: the same dot");
    }

    /// A row's mark steps aside while the row is hovered, and is back once the
    /// pointer leaves.
    ///
    /// flip: the mark drawn whatever `hovered` says → fails at "hovered: no dot".
    #[test]
    fn a_rows_mark_steps_aside_while_the_row_is_hovered() {
        let ctx = crate::theme::test_context();
        let (mut app, _, [ca, _]) = instance(&ctx);
        assert!(
            app.session
                .commit(Transaction(vec![Operation::DeleteNode { id: ca }]))
        );
        let pass = |app: &mut MastikApp, events: Vec<egui::Event>| {
            ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| app.layers_tree(ui),
            )
        };
        let mut out = pass(&mut app, vec![]);
        for _ in 0..2 {
            out = pass(&mut app, vec![]);
        }
        let dots = crate::ui::painted_override_dots(&out);
        assert_eq!(dots.len(), 1, "the fixture: one dot");
        for _ in 0..3 {
            out = pass(&mut app, vec![egui::Event::PointerMoved(dots[0])]);
        }
        assert!(
            crate::ui::painted_override_dots(&out).is_empty(),
            "hovered: no dot"
        );
        for _ in 0..3 {
            out = pass(&mut app, vec![egui::Event::PointerGone]);
        }
        assert_eq!(
            crate::ui::painted_override_dots(&out).len(),
            1,
            "unhovered: the dot is back"
        );
    }

    /// Every mark has a tooltip: a local layer's, an override's count, a folded
    /// row's drift, and a parent's child drift first.
    /// flip: `mark_tip` answering only `child_drift_tip` → fails at "a local layer".
    #[test]
    fn every_row_mark_has_its_words() {
        let none = mastik_core::reset::ChildDrift::default();
        assert_eq!(
            super::mark_tip(Some(super::RowMark::Local), none, 0).as_deref(),
            Some("Local to this instance — not in the main"),
            "a local layer"
        );
        assert_eq!(
            super::mark_tip(Some(super::RowMark::Override), none, 2).as_deref(),
            Some("2 overrides of its main")
        );
        assert_eq!(
            super::mark_tip(Some(super::RowMark::Override), none, 0).as_deref(),
            Some("Something inside differs from its main")
        );
        assert_eq!(super::mark_tip(None, none, 0), None);
    }

    /// A main's or an instance's row wears the hexagon, never its picture's
    /// thumbnail (§15 D981), asked of `wears_thumbnail` as a headless app decodes
    /// no texture.
    /// flip: `wears_thumbnail` answering `true` → fails at "a main".
    #[test]
    fn a_component_row_wears_the_hexagon_not_its_thumbnail() {
        assert!(!super::wears_thumbnail(Some(true)), "a main");
        assert!(!super::wears_thumbnail(Some(false)), "an instance");
        assert!(super::wears_thumbnail(None), "a plain picture layer");
    }

    /// The tooltip names both a removal and a changed order.
    #[test]
    fn the_childrens_tooltip_names_both() {
        let d = mastik_core::reset::ChildDrift {
            removed: 1,
            order: true,
        };
        assert_eq!(
            super::child_drift_tip(d).as_deref(),
            Some("1 removed · order changed")
        );
        assert_eq!(super::child_drift_tip(Default::default()), None);
    }

    /// A collapsed instance's dot is for anything inside differing — a layer of its
    /// own or a removed child, not only a field override (§15 D981 (e)).
    /// flip: narrow the collapsed arm's condition to `d.fields > 0` → fails at
    /// "collapsed: a layer of the instance's own" with `(0, 0)`, and at the collapsed
    /// half of the test above.
    #[test]
    fn a_collapsed_instance_marks_a_local_layer_and_a_removed_child() {
        let ctx = crate::theme::test_context();

        let (mut app, i, _) = instance(&ctx);
        let extra = app.session.ids.mint();
        assert!(app.session.commit(Transaction(vec![Operation::CreateNode {
            id: extra,
            parent: i,
            index: 0,
            kind: NodeKind::Rect {
                size: Size::new(4.0, 4.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: None,
        }])));
        app.collapsed.insert(i);
        assert_eq!(
            marks(&mut app, &ctx),
            (1, 0),
            "collapsed: a layer of the instance's own"
        );

        let (mut app, i, [ca, _]) = instance(&ctx);
        assert!(
            app.session
                .commit(Transaction(vec![Operation::DeleteNode { id: ca }]))
        );
        app.collapsed.insert(i);
        assert_eq!(marks(&mut app, &ctx), (1, 0), "collapsed: a removed child");
    }
}

#[cfg(test)]
mod bound_eye_tests {
    //! A bound layer's eye in the capsule, and a worded badge clear of a resting
    //! eye (§15 D1060).
    use super::*;

    use crate::app::MastikApp;
    use mastik_core::kurbo::Size;
    use mastik_core::variable::{Cell, VarKind, Variable};

    /// One frame of the tree, 300 wide, with the pointer nowhere.
    fn frame(app: &mut MastikApp, ctx: &egui::Context) -> egui::FullOutput {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::pos2(0.0, 0.0),
                egui::vec2(300.0, 600.0),
            )),
            ..Default::default()
        };
        ctx.run_ui(input, |ui| app.layers_tree(ui))
    }

    /// Every filled rect and every text galley the frame painted.
    fn painted(out: &egui::FullOutput) -> (Vec<egui::Rect>, Vec<(String, egui::Rect)>) {
        fn walk(s: &egui::Shape, r: &mut Vec<egui::Rect>, t: &mut Vec<(String, egui::Rect)>) {
            match s {
                egui::Shape::Rect(x) if x.fill.a() > 0 => r.push(x.rect),
                egui::Shape::Text(x) => t.push((
                    x.galley.text().to_string(),
                    x.galley.rect.translate(x.pos.to_vec2()),
                )),
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, r, t)),
                _ => {}
            }
        }
        let (mut r, mut t) = (Vec::new(), Vec::new());
        for s in &out.shapes {
            walk(&s.shape, &mut r, &mut t);
        }
        (r, t)
    }

    /// A headless app holding one 40×40 frame at the root, hidden or not, and a
    /// true boolean variable `on`.
    fn app_with_a_frame(
        ctx: &egui::Context,
        hidden: bool,
    ) -> (MastikApp, NodeId, mastik_core::VarId) {
        theme::install(ctx);
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(0xBE);
        let root = ids.mint();
        let mut doc = mastik_core::Document::new(root);
        let f = ids.mint();
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id: f,
                parent: root,
                index: 0,
                kind: NodeKind::Artboard {
                    size: Size::new(40.0, 40.0),
                    corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            },
            Operation::SetVisible {
                id: f,
                visible: !hidden,
            },
        ]))
        .expect("a frame");
        app.session.adopt_document(doc, None);
        let mode = app.session.ids.mint_mode();
        let on = app.session.ids.mint_var();
        assert!(app.commit_edit(Transaction(vec![
            Operation::AddMode {
                collection: mastik_core::variable::CollectionId::FIRST,
                mode: mastik_core::variable::Mode {
                    id: mode,
                    name: "Light".into(),
                },
                index: 0,
                cells: vec![],
            },
            Operation::AddVariable {
                var: Variable {
                    id: on,
                    name: "state/on".into(),
                    kind: VarKind::Boolean,
                    cells: [(mode, Cell::Boolean(true))].into(),
                    scope: None,
                    origin: None,
                    forked: None,
                    description: String::new(),
                },
            },
        ])));
        (app, f, on)
    }

    /// The capsule's rect: 22×18 on the row.
    fn capsules(out: &egui::FullOutput) -> usize {
        painted(out)
            .0
            .iter()
            .filter(|r| r.size() == BOUND_EYE)
            .count()
    }

    /// A bound layer's eye stays drawn in the capsule; an unbound one at rest draws
    /// neither.
    /// flip: `show_eye` without `|| bound_eye` → fails at "bound: the capsule".
    #[test]
    fn a_bound_layers_eye_rests_in_the_capsule() {
        let ctx = crate::theme::test_context();
        let (mut app, f, on) = app_with_a_frame(&ctx, false);
        let _ = frame(&mut app, &ctx);
        assert_eq!(capsules(&frame(&mut app, &ctx)), 0, "unbound: no capsule");
        let ops = mastik_core::bind_visible_ops(&app.session.doc, f, on);
        assert!(app.commit_edit(Transaction(ops)));
        assert_eq!(app.session.doc.get(f).unwrap().visible_var(), Some(on));
        let _ = frame(&mut app, &ctx);
        assert_eq!(capsules(&frame(&mut app, &ctx)), 1, "bound: the capsule");
    }

    /// A frame's worded size ends before a resting eye (a hidden frame's eye is
    /// drawn at rest).
    /// flip: the badge's `right` back to `rect.right() - edge` → fails at "the size
    /// ends before the eye".
    #[test]
    fn a_worded_badge_ends_before_a_resting_eye() {
        let ctx = crate::theme::test_context();
        let (mut app, _, _) = app_with_a_frame(&ctx, true);
        let _ = frame(&mut app, &ctx);
        let (_, texts) = painted(&frame(&mut app, &ctx));
        let at = |s: &str| {
            texts
                .iter()
                .find(|(t, _)| t == s)
                .unwrap_or_else(|| panic!("{s:?} painted: {texts:?}"))
                .1
        };
        let size = at("40 × 40");
        let eye = at(icon::EYE_SLASH);
        assert!(
            size.right() <= eye.left(),
            "the size ends before the eye: {size:?} against {eye:?}"
        );
    }
}

#[cfg(test)]
mod keyboard_row_tests {
    //! A focused layer row answers the keys for its own controls, and `↑`/`↓`
    //! walk the tree past the rows in view.

    use super::autoscroll_ownership_tests::{VIEW, app_with_rows};
    use super::*;
    use crate::app::MastikApp;

    fn key(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    /// One frame of the tree in a scroll area; the offset after it. The input's
    /// modifiers are the first key's, as a held chord's are.
    fn frame(ctx: &egui::Context, app: &mut MastikApp, events: Vec<egui::Event>) -> f32 {
        let mut offset = 0.0;
        let modifiers = events
            .iter()
            .find_map(|e| match e {
                egui::Event::Key { modifiers, .. } => Some(*modifiers),
                _ => None,
            })
            .unwrap_or_default();
        let _ = ctx.run_ui(
            crate::input::with_modifiers(
                egui::RawInput {
                    screen_rect: Some(VIEW),
                    events,
                    ..Default::default()
                },
                modifiers,
            ),
            |ui| {
                let out = egui::ScrollArea::vertical()
                    .id_salt("keyboard-probe")
                    .show(ui, |ui| app.layers_tree(ui));
                offset = out.state.clamped_offset().y;
            },
        );
        offset
    }

    /// A tree of `n` rows with the top one focused; the rows top to bottom.
    fn focused_tree(ctx: &egui::Context, n: usize) -> (MastikApp, Vec<NodeId>) {
        let mut app = app_with_rows(ctx, n);
        app.layer_drag = None;
        frame(ctx, &mut app, Vec::new());
        let rows: Vec<NodeId> = app.layers_flat.rows.iter().map(|r| r.id).collect();
        ctx.memory_mut(|m| m.request_focus(row_id(rows[0])));
        for _ in 0..2 {
            frame(ctx, &mut app, Vec::new());
        }
        (app, rows)
    }

    /// `↓` walks the focus row by row past the last row in view, scrolling it in.
    /// flip: `tree_rows` stops drawing the focused row out of view → fails at "past
    /// the view". Registering the next row before focusing it is not covered: egui
    /// forgives one undrawn frame, and the AccessKit tree it keeps whole is off here.
    #[test]
    fn down_walks_the_focus_past_the_rows_in_view() {
        let ctx = crate::theme::test_context();
        let (mut app, rows) = focused_tree(&ctx, 40);
        assert_eq!(
            ctx.memory(|m| m.focused()),
            Some(row_id(rows[0])),
            "the fixture focuses the top row"
        );
        let mut offset = 0.0;
        for _ in 0..12 {
            frame(
                &ctx,
                &mut app,
                vec![key(egui::Key::ArrowDown, egui::Modifiers::NONE)],
            );
            offset = frame(&ctx, &mut app, Vec::new());
        }
        assert_eq!(
            ctx.memory(|m| m.focused()),
            Some(row_id(rows[12])),
            "past the view"
        );
        assert!(offset > 0.0, "the tree scrolled to the focused row");
        frame(
            &ctx,
            &mut app,
            vec![key(egui::Key::ArrowUp, egui::Modifiers::NONE)],
        );
        frame(&ctx, &mut app, Vec::new());
        assert_eq!(
            ctx.memory(|m| m.focused()),
            Some(row_id(rows[11])),
            "and ↑ back"
        );
    }

    /// The hide and lock chords act on the focused row, and `F2` renames it.
    #[test]
    fn the_focused_row_hides_locks_and_renames_from_the_keys() {
        let ctx = crate::theme::test_context();
        let (mut app, rows) = focused_tree(&ctx, 3);
        let chord = egui::Modifiers::COMMAND | egui::Modifiers::SHIFT;
        frame(&ctx, &mut app, vec![key(egui::Key::H, chord)]);
        assert!(!app.session.doc.shown(rows[0]), "Ctrl+Shift+H hid the row");
        frame(&ctx, &mut app, vec![key(egui::Key::L, chord)]);
        let locked = app.session.doc.get(rows[0]).is_some_and(|n| n.locked());
        assert!(locked, "Ctrl+Shift+L locked it");
        frame(
            &ctx,
            &mut app,
            vec![key(egui::Key::F2, egui::Modifiers::NONE)],
        );
        assert_eq!(
            app.renaming_layer.as_ref().map(|r| r.0),
            Some(rows[0]),
            "F2 renames it"
        );
    }

    /// `Delete` on a focused row deletes it (or the selection it is in) and hands the focus on.
    /// flip: `tree_rows` stops falling back the other way → fails at "the one above".
    #[test]
    fn delete_on_the_focused_row_deletes_and_keeps_the_focus_in_the_tree() {
        let ctx = crate::theme::test_context();
        let (mut app, rows) = focused_tree(&ctx, 4);
        app.session.selection.set_one(rows[3]);
        let delete = || vec![key(egui::Key::Delete, egui::Modifiers::NONE)];
        frame(&ctx, &mut app, delete());
        frame(&ctx, &mut app, Vec::new());
        assert!(
            app.session.doc.get(rows[0]).is_none(),
            "the focused row went"
        );
        assert!(
            app.session.doc.get(rows[3]).is_some(),
            "not the selection it was not in"
        );
        assert_eq!(
            ctx.memory(|m| m.focused()),
            Some(row_id(rows[1])),
            "the row below"
        );

        ctx.memory_mut(|m| m.request_focus(row_id(rows[3])));
        frame(&ctx, &mut app, Vec::new());
        frame(&ctx, &mut app, Vec::new());
        frame(&ctx, &mut app, delete());
        frame(&ctx, &mut app, Vec::new());
        assert!(app.session.doc.get(rows[3]).is_none(), "the last row went");
        assert_eq!(
            ctx.memory(|m| m.focused()),
            Some(row_id(rows[2])),
            "the one above"
        );

        app.session.selection.set(vec![rows[1], rows[2]]);
        frame(&ctx, &mut app, delete());
        assert!(
            app.session.doc.get(rows[1]).is_none() && app.session.doc.get(rows[2]).is_none(),
            "a selected row's Delete takes the selection"
        );
    }
}
